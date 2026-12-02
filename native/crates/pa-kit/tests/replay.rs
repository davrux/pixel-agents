//! Gate S2: egui replay with egui-wgpu 0.37 (V3). The last `ClippedPrimitive`s and the buffers
//! `update_buffers` filled are drawn again with `Renderer::render` alone, without `Context::run`,
//! and a world-only frame (chrome replayed, nothing re-laid-out) costs at most 0.4 ms of CPU at
//! 2560x1440 offscreen.

#![allow(clippy::print_stderr)]

use std::cell::Cell;
use std::time::{Duration, Instant};

use egui::{Pos2, RawInput, Rect, vec2};
use pa_kit::testing::context;
use pa_kit::{ButtonKind, Dock, KitIntent, RichText, UserTextOpts, btn, panel, user_text_ext};

const W: u32 = 2560;
const H: u32 = 1440;

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    target: wgpu::Texture,
    view: wgpu::TextureView,
}

fn gpu() -> Gpu {
    let desc = wgpu::InstanceDescriptor::new_without_display_handle();
    let instance = wgpu::Instance::new(desc);
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        force_fallback_adapter: false,
        compatible_surface: None,
        apply_limit_buckets: false,
    }))
    .expect("a headless test must never skip: no adapter");
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("pa-kit replay"),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .expect("device");
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("target"),
        size: wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    Gpu {
        device,
        queue,
        target,
        view,
    }
}

fn read_back(g: &Gpu) -> Vec<u8> {
    let bpr = W * 4;
    assert_eq!(bpr % 256, 0);
    let buf = g.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(bpr * H),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = g
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    enc.copy_texture_to_buffer(
        g.target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bpr),
                rows_per_image: Some(H),
            },
        },
        wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
    );
    g.queue.submit([enc.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        tx.send(r).unwrap();
    });
    g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    rx.recv().unwrap().unwrap();
    let data = buf.slice(..).get_mapped_range().expect("mapped").to_vec();
    buf.unmap();
    data
}

/// A realistic chrome: the Matrix dock with a long chat in it, a settings panel and buttons.
fn chrome(ctx: &egui::Context, runs: &Cell<usize>) {
    runs.set(runs.get() + 1);
    let mut dock = Dock {
        left: Some(520.0),
        right: Some(480.0),
        dragging: false,
    };
    let mut out: Vec<KitIntent> = Vec::new();
    dock.show(
        ctx,
        |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                for i in 0..70 {
                    user_text_ext(
                        ui,
                        &RichText::plain(format!(
                            "12:{:02} someone: message number {i} with a little bit of text to wrap around the line, שלום עולם, and an emoji 🎲",
                            i % 60
                        )),
                        &UserTextOpts::default(),
                        &mut out,
                    );
                }
            });
        },
        |ui| {
            panel(ui, "Mumble", true, |ui| {
                for i in 0..12 {
                    btn(ui, &format!("Channel {i}"), ButtonKind::Normal, true);
                }
            });
        },
    );
}

#[test]
fn s2_replay_draws_cached_primitives_without_running_egui() {
    let ctx = context();
    let runs = Cell::new(0usize);
    let input = || RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(W as f32, H as f32))),
        ..RawInput::default()
    };
    let g = gpu();
    let mut renderer = egui_wgpu::Renderer::new(
        &g.device,
        wgpu::TextureFormat::Rgba8Unorm,
        egui_wgpu::RendererOptions::default(),
    );

    // Two real egui passes: the first settles layout (areas size themselves in pass one).
    let mut out = ctx.run_ui(input(), |ui| chrome(ui.ctx(), &runs));
    let mut deltas = std::mem::take(&mut out.textures_delta);
    let out2 = ctx.run_ui(input(), |ui| chrome(ui.ctx(), &runs));
    deltas.append(out2.textures_delta);
    assert_eq!(runs.get(), 2);
    let jobs = ctx.tessellate(out2.shapes, out2.pixels_per_point);
    let verts: usize = jobs
        .iter()
        .filter_map(|j| match &j.primitive {
            egui::epaint::Primitive::Mesh(m) => Some(m.vertices.len()),
            egui::epaint::Primitive::Callback(_) => None,
        })
        .sum();
    assert!(verts > 4_000, "the chrome should be real: {verts} vertices");
    for (id, ds) in &deltas.set {
        for d in ds {
            renderer.update_texture(&g.device, &g.queue, *id, d);
        }
    }
    // egui 0.37 panics on a TexturesDelta dropped with deltas still in it: the renderer applied
    // them, so say so.
    deltas.clear();
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [W, H],
        pixels_per_point: 1.0,
    };
    let mut enc = g
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let extra = renderer.update_buffers(&g.device, &g.queue, &mut enc, &jobs, &screen);

    let draw = |renderer: &egui_wgpu::Renderer, first: Option<wgpu::CommandEncoder>| {
        let mut enc = first.unwrap_or_else(|| {
            g.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default())
        });
        {
            let pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("replay"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &g.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.5,
                            b: 0.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let mut pass = pass.forget_lifetime();
            renderer.render(&mut pass, &jobs, &screen);
        }
        g.queue.submit([enc.finish()]);
    };

    // Frame one: uploads the buffers.
    {
        let mut all: Vec<wgpu::CommandBuffer> = extra;
        let mut e2 = g
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        std::mem::swap(&mut enc, &mut e2);
        all.push(e2.finish());
        g.queue.submit(all);
    }
    draw(&renderer, None);
    g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let first = read_back(&g);
    let painted = first
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| !(p[0] == 0 && p[1] == 128 && p[2] == 0))
        .count();
    assert!(painted > 200_000, "the chrome painted {painted} pixels");

    // Replays: no egui, no `update_buffers`, one `render` each.
    let mut times: Vec<Duration> = Vec::new();
    for _ in 0..120 {
        let t = Instant::now();
        draw(&renderer, None);
        times.push(t.elapsed());
        g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    }
    assert_eq!(runs.get(), 2, "egui must not run during a replay");
    let again = read_back(&g);
    assert!(first == again, "a replay must produce the same pixels");
    times.sort();
    let median = times[times.len() / 2];
    let best = times[0];
    eprintln!(
        "S2 replay at {W}x{H}: median {median:?}, best {best:?}, {verts} vertices, {} paint jobs",
        jobs.len()
    );
    assert!(
        median <= Duration::from_micros(400),
        "a world-only frame costs {median:?} of CPU (budget 0.4 ms)"
    );
}
