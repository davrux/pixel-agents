//! egui on the world's device: the chrome layer (D3, D8).
//!
//! One `egui::Context` is run on the main thread, through `egui-winit` in the window and with a
//! hand-built `RawInput` headless, and painted by `egui-wgpu` into the same pass as the world's
//! blit. The cost that matters is on a **world-only frame**: a walker in view must not re-run the
//! Matrix timeline sixty times a second. So the tessellated primitives of the last run are kept, and
//! a frame that has no UI input, no UI state change and no repaint egui asked for is painted by
//! **replaying** them (`Renderer::render` again, no `Context::run`). [`EguiLayer::runs`] and
//! [`EguiLayer::replays`] are the counters the acceptance test asserts on.
//!
//! The replay is sound because `egui-wgpu` keeps its vertex and index buffers between calls and
//! `render` only reads them: nothing about a new swapchain image invalidates them.

use std::time::Duration;

use egui::epaint::ClippedPrimitive;
use pa_kit::TextHost;
use pa_render::Gpu;
use pa_text::{FontSet, TextSystem};

/// The text system of the application: FS Pixel Sans first, the bundled symbol fonts, the full
/// colour-emoji font, and the system fonts only as a fallback for scripts the bundle lacks (D4).
pub fn text_system(system_fallback: bool) -> TextSystem {
    TextSystem::new(FontSet {
        bundled_static: crate::bundled_fonts::bundled(),
        system_fallback,
        ..Default::default()
    })
}

/// Whether this frame must run egui or may replay (D8): any UI input, any UI state change, or an
/// egui-requested repaint that is due. A frame with none of them is world-only.
pub fn run_needed(ui_input: bool, ui_dirty: bool, repaint_due: bool, never_run: bool) -> bool {
    never_run || ui_input || ui_dirty || repaint_due
}

struct Cached {
    jobs: Vec<ClippedPrimitive>,
    size_px: [u32; 2],
    ppp: f32,
}

/// What one [`EguiLayer::run`] produced besides the primitives.
#[derive(Clone, Default)]
pub struct RunOutput {
    /// How long until egui wants another frame; `None` = never (until input).
    pub repaint_delay: Option<Duration>,
    /// What egui asks of the platform (cursor, clipboard, IME, links).
    pub platform: egui::PlatformOutput,
}

/// egui and its renderer.
pub struct EguiLayer {
    /// The context.
    pub ctx: egui::Context,
    /// The shared text system behind `user_text`; the world borrows it too.
    pub text: TextHost,
    renderer: egui_wgpu::Renderer,
    cached: Option<Cached>,
    runs: u64,
    replays: u64,
    last_repaint: Option<Duration>,
}

impl EguiLayer {
    /// Creates the layer for a render target of `format` (the swapchain's, or RGBA8 offscreen).
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, text: TextSystem) -> EguiLayer {
        let ctx = egui::Context::default();
        pa_ui_boot::install_chrome(&ctx);
        let text = TextHost::install(&ctx, text);
        // The swapchain is not sRGB-aware for egui: it expects gamma-space output (egui-wgpu docs).
        let renderer = egui_wgpu::Renderer::new(
            &gpu.device,
            format.remove_srgb_suffix(),
            egui_wgpu::RendererOptions::default(),
        );
        EguiLayer {
            ctx,
            text,
            renderer,
            cached: None,
            runs: 0,
            replays: 0,
            last_repaint: None,
        }
    }

    /// How many times `Context::run` was called.
    pub fn runs(&self) -> u64 {
        self.runs
    }

    /// How many frames were painted from the cached primitives without running.
    pub fn replays(&self) -> u64 {
        self.replays
    }

    /// Whether anything has been run yet (before that there is nothing to replay).
    pub fn has_run(&self) -> bool {
        self.cached.is_some()
    }

    /// The repaint delay of the last run.
    pub fn repaint_delay(&self) -> Option<Duration> {
        self.last_repaint
    }

    /// Runs egui for one frame and keeps its primitives. `size_px` is the target in physical pixels.
    pub fn run(
        &mut self,
        gpu: &Gpu,
        raw: egui::RawInput,
        size_px: [u32; 2],
        ppp: f32,
        ui: impl FnMut(&egui::Context),
    ) -> RunOutput {
        self.runs += 1;
        let mut full = self.ctx.run_pass(raw, ui);
        let deltas = std::mem::take(&mut full.textures_delta);
        let mut deltas = deltas;
        for (id, set) in deltas.set.drain() {
            for delta in &set {
                self.renderer
                    .update_texture(&gpu.device, &gpu.queue, id, delta);
            }
        }
        for id in deltas.free.drain() {
            self.renderer.free_texture(&id);
        }
        let jobs = self.ctx.tessellate(full.shapes, full.pixels_per_point);
        let repaint_delay = full
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .filter(|d| *d != Duration::MAX);
        self.last_repaint = repaint_delay;
        self.cached = Some(Cached { jobs, size_px, ppp });
        RunOutput {
            repaint_delay,
            platform: full.platform_output,
        }
    }

    /// Runs egui until it stops asking for an immediate repaint (a new `Area` or `Window` is
    /// invisible on its first pass while egui measures it and asks for another at once, which in the
    /// window is a deadline of zero; headless there is no loop to honour it). At most `max` runs.
    pub fn run_settled(
        &mut self,
        gpu: &Gpu,
        size_px: [u32; 2],
        ppp: f32,
        t: f64,
        max: u32,
        mut ui: impl FnMut(&egui::Context),
    ) -> RunOutput {
        let mut out = self.run(gpu, headless_input(size_px, ppp, t), size_px, ppp, &mut ui);
        for i in 1..max {
            if out.repaint_delay != Some(Duration::ZERO) {
                break;
            }
            out = self.run(
                gpu,
                headless_input(size_px, ppp, t + f64::from(i) * 0.016),
                size_px,
                ppp,
                &mut ui,
            );
        }
        out
    }

    /// Paints the layer onto `view` (loading what is there). `fresh` says the primitives are from a
    /// run of this very frame, so their buffers must be uploaded first; a replay skips that.
    pub fn paint(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        fresh: bool,
    ) {
        let Some(c) = &self.cached else { return };
        if c.jobs.is_empty() {
            return;
        }
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: c.size_px,
            pixels_per_point: c.ppp,
        };
        if fresh {
            let extra =
                self.renderer
                    .update_buffers(&gpu.device, &gpu.queue, encoder, &c.jobs, &screen);
            if !extra.is_empty() {
                gpu.queue.submit(extra);
            }
        } else {
            self.replays += 1;
        }
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("pa-app egui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let mut pass = pass.forget_lifetime();
        self.renderer.render(&mut pass, &c.jobs, &screen);
    }
}

/// A `RawInput` for a headless frame of `size_px` at `ppp`, time `t` seconds.
pub fn headless_input(size_px: [u32; 2], ppp: f32, t: f64) -> egui::RawInput {
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size_px[0] as f32 / ppp, size_px[1] as f32 / ppp),
        )),
        time: Some(t),
        focused: true,
        ..Default::default()
    };
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(ppp);
    raw
}

#[cfg(test)]
mod tests;
