//! The renderer: statics layer (sorted once, culled by RENDER-26, projected once per camera),
//! the per-frame dynamic sort and merge, one instanced pipeline, the CSS-px offscreen target and
//! its NEAREST blit, PNG readback, the frame guard (RENDER-47) and the geometry capture.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};

use crate::atlas::AtlasPages;
use crate::cull::Culler;
use crate::gpu::Gpu;
use crate::project::{ViewMatrix, project_sprite, quad_bounds};
use crate::sort::sprite_cmp;
use crate::types::{
    Camera, CapturedQuad, DisplayList, FrameStats, Sampling, Sprite, Target, TexRef,
};
use crate::{CLEAR_RGBA, RenderError};

/// The offscreen world target's format. Linear (no sRGB): Phaser does no gamma.
pub const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const SHADER: &str = include_str!("sprite.wgsl");
const INITIAL_CAPACITY: usize = 1024;
/// The frame guard logs the first failure loudly and a repeat at most this often.
const GUARD_LOG_INTERVAL: Duration = Duration::from_secs(1);

/// One quad as the GPU reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Inst {
    /// Screen px corners TL, TR, BR, BL.
    corners: [f32; 8],
    /// u0, v0, u1, v1 (flips applied).
    uv: [f32; 4],
    /// Tint rgb and alpha, 8 bits each.
    color: [u8; 4],
    /// Bit 0: LINEAR.
    flags: u32,
}

const INST_ATTRS: [wgpu::VertexAttribute; 7] = [
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x2,
        offset: 0,
        shader_location: 0,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x2,
        offset: 8,
        shader_location: 1,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x2,
        offset: 16,
        shader_location: 2,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x2,
        offset: 24,
        shader_location: 3,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 32,
        shader_location: 4,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Unorm8x4,
        offset: 48,
        shader_location: 5,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Uint32,
        offset: 52,
        shader_location: 6,
    },
];

/// A maximal run of consecutive instances sharing a texture and a blend mode: one draw call.
#[derive(Clone, Copy)]
struct Run {
    tex: TexRef,
    additive: bool,
    start: u32,
    end: u32,
}

/// The persistent layer: sorted once per generation, culled by RENDER-26, projected once per
/// (camera, culling, art) state.
#[derive(Default)]
struct StaticLayer {
    generation: u64,
    built: bool,
    sprites: Vec<Sprite>,
    boxes: Vec<[f32; 4]>,
    culler: Culler,
    /// Projected visible statics, in draw order, and the sprite index each came from.
    inst: Vec<Inst>,
    src_index: Vec<u32>,
    cache: Option<CacheKey>,
    drawn_culled: u32,
    missing: u32,
}

#[derive(Clone, Copy, PartialEq)]
struct CacheKey {
    view: [u32; 6],
    size: (u32, u32),
    cull_enabled: bool,
    cull_epoch: u64,
    art_version: u64,
}

/// The renderer.
pub struct Renderer {
    width: u32,
    height: u32,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    blit_bind: wgpu::BindGroup,
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    pipeline_layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    pipe_normal: wgpu::RenderPipeline,
    pipe_additive: wgpu::RenderPipeline,
    blit: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    inst_buf: wgpu::Buffer,
    inst_cap: usize,
    cull_enabled: bool,
    cull_epoch: u64,
    layer: StaticLayer,
    dyn_order: Vec<u32>,
    merged: Vec<Inst>,
    runs: Vec<Run>,
    capture_on: bool,
    captured: Vec<CapturedQuad>,
    inject_panic: bool,
    guard_failures: u64,
    guard_last_log: Option<Instant>,
}

impl Renderer {
    /// Creates the pipeline and the offscreen target at `width`×`height` CSS px.
    /// `surface_format` pre-builds the blit pipeline for the swapchain; any other format a
    /// [`Target::Surface`] view turns out to have gets its pipeline on first use.
    pub fn new(
        gpu: &Gpu,
        width: u32,
        height: u32,
        surface_format: Option<wgpu::TextureFormat>,
    ) -> Renderer {
        let device = &gpu.device;
        let (width, height) = clamp_size(gpu, width, height);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pa-render sprite"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pa-render globals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pa-render layout"),
            bind_group_layouts: &[Some(&globals_layout), Some(&gpu.tex_layout)],
            immediate_size: 0,
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pa-render globals"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pa-render globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });
        let pipe_normal = sprite_pipeline(device, &pipeline_layout, &module, false);
        let pipe_additive = sprite_pipeline(device, &pipeline_layout, &module, true);
        let (target, target_view, blit_bind) = make_target(gpu, width, height);
        let inst_buf = make_inst_buffer(device, INITIAL_CAPACITY);
        let mut r = Renderer {
            width,
            height,
            target,
            target_view,
            blit_bind,
            globals,
            globals_bind,
            pipeline_layout,
            module,
            pipe_normal,
            pipe_additive,
            blit: Vec::new(),
            inst_buf,
            inst_cap: INITIAL_CAPACITY,
            cull_enabled: true,
            cull_epoch: 0,
            layer: StaticLayer::default(),
            dyn_order: Vec::new(),
            merged: Vec::new(),
            runs: Vec::new(),
            capture_on: false,
            captured: Vec::new(),
            inject_panic: false,
            guard_failures: 0,
            guard_last_log: None,
        };
        r.write_globals(gpu);
        if let Some(f) = surface_format {
            r.ensure_blit(gpu, f);
        }
        r
    }

    /// The offscreen target's size in CSS px.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Resizes the offscreen target. Its contents are lost; the next frame redraws.
    pub fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        let (width, height) = clamp_size(gpu, width, height);
        if (width, height) == (self.width, self.height) {
            return;
        }
        self.target.destroy();
        let (t, v, b) = make_target(gpu, width, height);
        self.target = t;
        self.target_view = v;
        self.blit_bind = b;
        self.width = width;
        self.height = height;
        self.write_globals(gpu);
    }

    /// RENDER-26 on or off. Off is the oracle's scene o: every static is submitted, and the picture
    /// must not change (a culled sprite is one that draws no pixel anyway).
    pub fn set_cull_enabled(&mut self, on: bool) {
        self.cull_enabled = on;
    }

    /// Whether the cull is on.
    pub fn cull_enabled(&self) -> bool {
        self.cull_enabled
    }

    /// Statics currently visible according to the last RENDER-26 recompute (the perf overlay's
    /// `cull drawn`) and how many there are.
    pub fn cull_counts(&self) -> (u32, u32) {
        (self.layer.culler.drawn(), self.layer.sprites.len() as u32)
    }

    /// Switches the geometry capture on: every frame then records its quads for
    /// [`Renderer::capture_geometry`]. Off by default (it allocates per frame).
    pub fn set_capture(&mut self, on: bool) {
        self.capture_on = on;
        if !on {
            self.captured.clear();
        }
    }

    /// The last frame's quads, sorted and snapped, for the oracle (empty unless
    /// [`Renderer::set_capture`] is on).
    pub fn capture_geometry(&self) -> Vec<CapturedQuad> {
        self.captured.clone()
    }

    /// Test hook for RENDER-47: the next frame panics while it is being built. The frame guard
    /// must skip exactly that frame.
    #[doc(hidden)]
    pub fn inject_panic_next_frame(&mut self) {
        self.inject_panic = true;
    }

    /// How many frames the guard has skipped so far.
    pub fn guard_failures(&self) -> u64 {
        self.guard_failures
    }

    /// Draws one frame and submits it; a panic while building is caught and the frame skipped
    /// (RENDER-47): the offscreen target keeps the previous picture, the loop carries on.
    pub fn render(
        &mut self,
        gpu: &Gpu,
        pages: &AtlasPages,
        list: &DisplayList,
        cam: &Camera,
        target: Target<'_>,
    ) -> FrameStats {
        let t0 = Instant::now();
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("pa-render frame"),
            });
        let mut stats = self.draw_world(gpu, pages, list, cam, &mut encoder);
        if stats.skipped {
            // The encoder may hold a half-recorded pass; it is dropped, never submitted.
            stats.cpu_ms = t0.elapsed().as_secs_f64() * 1e3;
            return stats;
        }
        if let Target::Surface(view) = target {
            self.blit(gpu, &mut encoder, view);
        }
        gpu.queue.submit(Some(encoder.finish()));
        stats.cpu_ms = t0.elapsed().as_secs_f64() * 1e3;
        stats
    }

    /// Records the world pass into the offscreen target on `encoder` (the frame guard wraps it).
    /// For callers that put the blit and their own passes (egui) into one encoder.
    pub fn draw_world(
        &mut self,
        gpu: &Gpu,
        pages: &AtlasPages,
        list: &DisplayList,
        cam: &Camera,
        encoder: &mut wgpu::CommandEncoder,
    ) -> FrameStats {
        let t0 = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            self.draw_world_inner(gpu, pages, list, cam, encoder)
        }));
        match result {
            Ok(mut stats) => {
                stats.cpu_ms = t0.elapsed().as_secs_f64() * 1e3;
                stats
            }
            Err(payload) => {
                let msg = payload
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "non-string panic".to_string());
                self.on_guard_failure(&msg);
                FrameStats {
                    skipped: true,
                    cpu_ms: t0.elapsed().as_secs_f64() * 1e3,
                    ..FrameStats::default()
                }
            }
        }
    }

    /// NEAREST blit of the offscreen target into a swapchain view. Covers the whole attachment, so
    /// at a fractional DPR every CSS pixel is alternately one and two device pixels wide, exactly
    /// as the browser's `image-rendering: pixelated` canvas upscale does (RENDER-53).
    pub fn blit(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
    ) {
        self.blit_to(gpu, encoder, view, None);
    }

    /// [`Renderer::blit`] into a rectangle `(x, y, width, height)` of the attachment, in its pixels
    /// (the world between two docked side windows). The rest of the attachment is cleared to black.
    pub fn blit_to(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        rect: Option<(u32, u32, u32, u32)>,
    ) {
        let format = view.texture().format();
        self.ensure_blit(gpu, format);
        let Some((_, pipe)) = self.blit.iter().find(|(f, _)| *f == format) else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("pa-render blit"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &self.globals_bind, &[]);
        pass.set_bind_group(1, &self.blit_bind, &[]);
        if let Some((x, y, w, h)) = rect {
            let (tw, th) = (view.texture().width(), view.texture().height());
            // A viewport outside the attachment is a validation error: clamp, and draw nothing for
            // an empty one.
            let (x, y) = (x.min(tw), y.min(th));
            let (w, h) = (w.min(tw - x), h.min(th - y));
            if w == 0 || h == 0 {
                return;
            }
            pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
            pass.set_scissor_rect(x, y, w, h);
        }
        pass.draw(0..3, 0..1);
    }

    /// Reads the offscreen target back as tightly packed straight RGBA8 (`w * h * 4` bytes).
    pub fn read_back_rgba(&self, gpu: &Gpu) -> Result<Vec<u8>, RenderError> {
        let (w, h) = (self.width, self.height);
        let row = w * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pa-render readback"),
            size: u64::from(padded) * u64::from(h),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("pa-render readback"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit(Some(encoder.finish()));
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        rx.recv()
            .map_err(|e| RenderError::Readback(e.to_string()))?
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        let mut out = Vec::with_capacity((row * h) as usize);
        {
            let data = buffer
                .slice(..)
                .get_mapped_range()
                .map_err(|e| RenderError::Readback(e.to_string()))?;
            for y in 0..h as usize {
                let start = y * padded as usize;
                out.extend_from_slice(&data[start..start + row as usize]);
            }
        }
        buffer.unmap();
        buffer.destroy();
        Ok(out)
    }

    /// Reads the offscreen target back as PNG bytes.
    pub fn read_back_png(&self, gpu: &Gpu) -> Result<Vec<u8>, RenderError> {
        let rgba = self.read_back_rgba(gpu)?;
        encode_png(self.width, self.height, &rgba)
    }

    // ---- internals ---------------------------------------------------------------------------

    fn write_globals(&self, gpu: &Gpu) {
        let g: [f32; 4] = [self.width as f32, self.height as f32, 0.0, 0.0];
        gpu.queue
            .write_buffer(&self.globals, 0, bytemuck::cast_slice(&g));
    }

    fn ensure_blit(&mut self, gpu: &Gpu, format: wgpu::TextureFormat) {
        if self.blit.iter().any(|(f, _)| *f == format) {
            return;
        }
        let entry = if format.is_srgb() {
            "fs_blit_srgb"
        } else {
            "fs_blit"
        };
        let pipe = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("pa-render blit"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.module,
                    entry_point: Some("vs_blit"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.module,
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        self.blit.push((format, pipe));
    }

    fn on_guard_failure(&mut self, msg: &str) {
        self.guard_failures += 1;
        // Whatever the panic interrupted, nothing built so far is trusted again.
        self.layer.built = false;
        self.layer.cache = None;
        self.merged.clear();
        self.runs.clear();
        self.captured.clear();
        let now = Instant::now();
        let due = self
            .guard_last_log
            .is_none_or(|t| now.duration_since(t) >= GUARD_LOG_INTERVAL);
        if due {
            self.guard_last_log = Some(now);
            tracing::error!(
                target: "pa_render",
                "frame skipped by the frame guard (failure #{}): {msg}",
                self.guard_failures
            );
        }
    }

    fn ensure_capacity(&mut self, gpu: &Gpu, n: usize) {
        if n > self.inst_cap {
            let cap = n.next_power_of_two().max(INITIAL_CAPACITY);
            self.inst_buf.destroy();
            self.inst_buf = make_inst_buffer(&gpu.device, cap);
            self.inst_cap = cap;
        }
    }

    fn draw_world_inner(
        &mut self,
        gpu: &Gpu,
        pages: &AtlasPages,
        list: &DisplayList,
        cam: &Camera,
        encoder: &mut wgpu::CommandEncoder,
    ) -> FrameStats {
        if self.inject_panic {
            self.inject_panic = false;
            panic!("pa-render: injected panic (RENDER-47 test)");
        }
        if (cam.width, cam.height) != (self.width, self.height) {
            self.resize(gpu, cam.width, cam.height);
        }
        let view = cam.view_matrix();
        let world_view = cam.world_view();
        let mut stats = FrameStats::default();

        // ---- statics: sort once, cull on a quantum change, project once per camera state --------
        if !self.layer.built
            || self.layer.generation != list.statics_generation
            || self.layer.sprites.len() != list.statics.len()
        {
            self.rebuild_statics(list);
        }
        let recomputed = self.layer.culler.update(&world_view, &self.layer.boxes);
        if recomputed {
            self.cull_epoch += 1;
        }
        let key = CacheKey {
            view: view.0.map(f32::to_bits),
            size: (self.width, self.height),
            cull_enabled: self.cull_enabled,
            cull_epoch: self.cull_epoch,
            art_version: pages.version(),
        };
        if self.layer.cache != Some(key) {
            self.project_statics(pages, &view);
            self.layer.cache = Some(key);
        }
        stats.culled = self.layer.drawn_culled;
        stats.missing_art += self.layer.missing;

        // ---- dynamic: stable sort of an index permutation kept from the previous frame ----------
        let n = list.sorted.len();
        if self.dyn_order.len() != n {
            self.dyn_order.clear();
            self.dyn_order.extend(0..n as u32);
        }
        {
            let sorted = &list.sorted;
            // The index tie-break makes the order independent of the permutation we started from
            // (deterministic), while a near-sorted start keeps the sort close to linear.
            self.dyn_order.sort_by(|&a, &b| {
                sprite_cmp(&sorted[a as usize], &sorted[b as usize]).then(a.cmp(&b))
            });
        }

        // ---- merge into one draw-ordered instance stream, grouped into runs -----------------------
        self.merged.clear();
        self.runs.clear();
        self.captured.clear();
        self.merged.reserve(self.layer.inst.len() + n);
        let (mut si, mut di) = (0usize, 0usize);
        let ns = self.layer.inst.len();
        loop {
            let take_static = match (si < ns, di < n) {
                (false, false) => break,
                (true, false) => true,
                (false, true) => false,
                (true, true) => {
                    let s = &self.layer.sprites[self.layer.src_index[si] as usize];
                    let d = &list.sorted[self.dyn_order[di] as usize];
                    // Statics win a full tie: they were created first (first-load order, 3.6).
                    sprite_cmp(s, d) != std::cmp::Ordering::Greater
                }
            };
            if take_static {
                let sprite = &self.layer.sprites[self.layer.src_index[si] as usize];
                let inst = self.layer.inst[si];
                si += 1;
                Self::push(
                    &mut self.merged,
                    &mut self.runs,
                    &mut self.captured,
                    self.capture_on,
                    inst,
                    sprite,
                );
            } else {
                let sprite = &list.sorted[self.dyn_order[di] as usize];
                di += 1;
                match make_inst(sprite, &view, pages) {
                    Some(inst) => Self::push(
                        &mut self.merged,
                        &mut self.runs,
                        &mut self.captured,
                        self.capture_on,
                        inst,
                        sprite,
                    ),
                    None => stats.missing_art += 1,
                }
            }
        }
        stats.drawn = self.merged.len() as u32;

        // ---- upload and draw -----------------------------------------------------------------------
        self.ensure_capacity(gpu, self.merged.len());
        if !self.merged.is_empty() {
            gpu.queue
                .write_buffer(&self.inst_buf, 0, bytemuck::cast_slice(&self.merged));
        }
        let [r, g, b, a] = CLEAR_RGBA;
        let clear = wgpu::Color {
            r: f64::from(r) / 255.0,
            g: f64::from(g) / 255.0,
            b: f64::from(b) / 255.0,
            a: f64::from(a) / 255.0,
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("pa-render world"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if !self.runs.is_empty() {
            pass.set_bind_group(0, &self.globals_bind, &[]);
            let bytes = (self.merged.len() * std::mem::size_of::<Inst>()) as u64;
            pass.set_vertex_buffer(0, self.inst_buf.slice(..bytes));
            let mut cur_additive: Option<bool> = None;
            let mut cur_tex: Option<TexRef> = None;
            for run in &self.runs {
                if cur_additive != Some(run.additive) {
                    pass.set_pipeline(if run.additive {
                        &self.pipe_additive
                    } else {
                        &self.pipe_normal
                    });
                    cur_additive = Some(run.additive);
                }
                if cur_tex != Some(run.tex) {
                    if let Some(bg) = pages.bind_group(run.tex) {
                        pass.set_bind_group(1, bg, &[]);
                    }
                    cur_tex = Some(run.tex);
                }
                pass.draw(0..6, run.start..run.end);
            }
        }
        drop(pass);
        stats
    }

    /// Appends an instance to the merged stream, extending the current run or starting a new one.
    fn push(
        merged: &mut Vec<Inst>,
        runs: &mut Vec<Run>,
        captured: &mut Vec<CapturedQuad>,
        capture_on: bool,
        inst: Inst,
        sprite: &Sprite,
    ) {
        let idx = merged.len() as u32;
        merged.push(inst);
        let additive = sprite.flags.additive;
        match runs.last_mut() {
            Some(r) if r.tex == sprite.tex && r.additive == additive => r.end = idx + 1,
            _ => runs.push(Run {
                tex: sprite.tex,
                additive,
                start: idx,
                end: idx + 1,
            }),
        }
        if capture_on {
            let c = &inst.corners;
            captured.push(CapturedQuad {
                depth: sprite.depth,
                src: sprite.src,
                quad: [[c[0], c[1]], [c[2], c[3]], [c[4], c[5]], [c[6], c[7]]],
                alpha: sprite.alpha,
                tint: sprite.tint,
                flags: sprite.flags,
                tex: sprite.tex,
                kind: sprite.kind,
                id: sprite.id,
            });
        }
    }

    fn rebuild_statics(&mut self, list: &DisplayList) {
        let l = &mut self.layer;
        l.sprites.clear();
        l.sprites.extend_from_slice(&list.statics);
        l.sprites.sort_by(sprite_cmp);
        l.boxes.clear();
        l.boxes.extend(l.sprites.iter().map(|s| {
            if s.flags.no_cull {
                [
                    f32::NEG_INFINITY,
                    f32::NEG_INFINITY,
                    f32::INFINITY,
                    f32::INFINITY,
                ]
            } else {
                quad_bounds(s)
            }
        }));
        l.culler.reset(l.sprites.len());
        l.generation = list.statics_generation;
        l.built = true;
        l.cache = None;
        self.cull_epoch += 1;
    }

    fn project_statics(&mut self, pages: &AtlasPages, view: &ViewMatrix) {
        let cull_on = self.cull_enabled;
        let l = &mut self.layer;
        l.inst.clear();
        l.src_index.clear();
        l.missing = 0;
        let mut culled = 0;
        for (i, s) in l.sprites.iter().enumerate() {
            if cull_on && !l.culler.is_visible(i) {
                culled += 1;
                continue;
            }
            match make_inst(s, view, pages) {
                Some(inst) => {
                    l.inst.push(inst);
                    l.src_index.push(i as u32);
                }
                None => l.missing += 1,
            }
        }
        l.drawn_culled = culled;
    }
}

/// Builds a GPU instance from a sprite: projection and snapping (RENDER-07), UVs with flips, the
/// 8-bit tint and alpha. `None` when the texture does not exist (art in flight draws nothing).
fn make_inst(s: &Sprite, view: &ViewMatrix, pages: &AtlasPages) -> Option<Inst> {
    let (tw, th) = pages.dims(s.tex)?;
    let corners = project_sprite(s, view);
    let (tw, th) = (tw as f32, th as f32);
    let mut u0 = s.src[0] / tw;
    let mut v0 = s.src[1] / th;
    let mut u1 = (s.src[0] + s.src[2]) / tw;
    let mut v1 = (s.src[1] + s.src[3]) / th;
    if s.flags.flip_x {
        std::mem::swap(&mut u0, &mut u1);
    }
    if s.flags.flip_y {
        std::mem::swap(&mut v0, &mut v1);
    }
    let linear = s.flags.linear || pages.sampling(s.tex) == Some(Sampling::Linear);
    Some(Inst {
        corners: [
            corners[0][0],
            corners[0][1],
            corners[1][0],
            corners[1][1],
            corners[2][0],
            corners[2][1],
            corners[3][0],
            corners[3][1],
        ],
        uv: [u0, v0, u1, v1],
        color: [
            quant_tint(s.tint[0]),
            quant_tint(s.tint[1]),
            quant_tint(s.tint[2]),
            quant_alpha(s.alpha),
        ],
        flags: u32::from(linear),
    })
}

/// A tint channel as the 8 bits of Phaser's packed tint.
fn quant_tint(v: f32) -> u8 {
    if v.is_nan() {
        255
    } else {
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    }
}

/// Alpha as `getTintAppendFloatAlpha` packs it: `(a * 255) | 0`, truncated, after clamping to [0, 1].
fn quant_alpha(a: f32) -> u8 {
    if a.is_nan() {
        0
    } else {
        (a.clamp(0.0, 1.0) * 255.0) as u8
    }
}

fn clamp_size(gpu: &Gpu, w: u32, h: u32) -> (u32, u32) {
    let max = gpu.device.limits().max_texture_dimension_2d;
    (w.clamp(1, max), h.clamp(1, max))
}

fn make_target(gpu: &Gpu, w: u32, h: u32) -> (wgpu::Texture, wgpu::TextureView, wgpu::BindGroup) {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("pa-render world target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TARGET_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let s = &gpu.samplers;
    let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("pa-render blit source"),
        layout: &gpu.tex_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&s.nearest_clamp),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&s.nearest_clamp),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&view),
            },
        ],
    });
    (texture, view, bind)
}

fn make_inst_buffer(device: &wgpu::Device, cap: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pa-render instances"),
        size: (cap * std::mem::size_of::<Inst>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn sprite_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    additive: bool,
) -> wgpu::RenderPipeline {
    // Normal: ONE, ONE_MINUS_SRC_ALPHA (premultiplied). Additive is Phaser's ADD: ONE, DST_ALPHA.
    let component = if additive {
        wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::DstAlpha,
            operation: wgpu::BlendOperation::Add,
        }
    } else {
        wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        }
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if additive {
            "pa-render sprite (additive)"
        } else {
            "pa-render sprite"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Inst>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &INST_ATTRS,
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: TARGET_FORMAT,
                blend: Some(wgpu::BlendState {
                    color: component,
                    alpha: component,
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Encodes straight RGBA8 as a PNG. Deterministic for equal input (fixed encoder settings).
pub fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, RenderError> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc
            .write_header()
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| RenderError::Readback(e.to_string()))?;
    }
    Ok(out)
}

/// Decodes an RGBA8 PNG (test and tooling helper): `(width, height, rgba)`.
pub fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), RenderError> {
    let dec = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = dec
        .read_info()
        .map_err(|e| RenderError::Readback(e.to_string()))?;
    let mut buf = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or_else(|| RenderError::Readback("png too large".into()))?
    ];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| RenderError::Readback(e.to_string()))?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err(RenderError::Readback("not an 8-bit RGBA png".into()));
    }
    buf.truncate(info.buffer_size());
    Ok((info.width, info.height, buf))
}
