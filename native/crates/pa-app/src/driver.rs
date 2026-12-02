//! The headless main loop: the same scheduler the window uses, with a condition variable where the
//! window has `ControlFlow::WaitUntil`. `--smoke` and `--perf-probe` run on it, which is what makes
//! the resource oracle a measurement of the real loop and not of a copy.

use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use pa_scene::SceneIntent;

use crate::egui_layer::{EguiLayer, headless_input};
use crate::engine::Engine;
use crate::events::{Mailbox, Waker};
use crate::sched::{Backpressure, Coalescer, Gate, earliest, gate};
use crate::session::AppEvent;

/// Blocks the main thread until woken or a deadline passes.
#[derive(Clone, Default)]
pub struct Waiter {
    inner: Arc<(Mutex<bool>, Condvar)>,
}

impl Waiter {
    /// A waiter.
    pub fn new() -> Waiter {
        Waiter::default()
    }

    /// The closure that wakes it (given to the mailbox).
    pub fn waker(&self) -> Waker {
        let inner = self.inner.clone();
        Arc::new(move || {
            let (m, cv) = &*inner;
            *m.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = true;
            cv.notify_one();
        })
    }

    /// Waits until woken or `deadline` (`None` = until woken). Returns whether it was woken.
    pub fn wait_until(&self, deadline: Option<Instant>) -> bool {
        let (m, cv) = &*self.inner;
        let mut g = m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if *g {
                *g = false;
                return true;
            }
            match deadline {
                None => {
                    g = cv
                        .wait(g)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                }
                Some(d) => {
                    let now = Instant::now();
                    if now >= d {
                        return false;
                    }
                    g = cv
                        .wait_timeout(g, d - now)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0;
                }
            }
        }
    }
}

/// What the loop did, for the oracle.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LoopStats {
    /// Times the loop woke.
    pub wakes: u64,
    /// Events applied.
    pub events: u64,
}

/// The headless loop.
pub struct Driver {
    /// The engine.
    pub engine: Engine,
    /// egui, over the same device.
    pub layer: EguiLayer,
    mailbox: Mailbox<AppEvent>,
    waiter: Waiter,
    /// Loop counters.
    pub stats: LoopStats,
    /// The window counts as hidden (D10): events are applied at 4 Hz, nothing is drawn and no
    /// animation deadline is armed.
    pub hidden: bool,
    coalescer: Coalescer,
    bp: Backpressure,
    /// UI-79: a panic in a frame skips the frame, not the process.
    pub guard: crate::guard::FrameGuard,
}

impl Driver {
    /// A driver.
    pub fn new(
        engine: Engine,
        layer: EguiLayer,
        mailbox: Mailbox<AppEvent>,
        waiter: Waiter,
    ) -> Driver {
        Driver {
            engine,
            layer,
            mailbox,
            waiter,
            stats: LoopStats::default(),
            hidden: false,
            coalescer: Coalescer::new(),
            bp: Backpressure::new(),
            guard: crate::guard::FrameGuard::new(),
        }
    }

    /// Hides or shows the window. Hiding sleeps the virtual clock at once (no grace); showing wakes
    /// it with one immediate step.
    pub fn set_hidden(&mut self, hidden: bool) {
        if hidden == self.hidden {
            return;
        }
        self.hidden = hidden;
        self.bp.set_occluded(hidden);
        if hidden {
            self.engine.world.lp.hide();
        } else {
            self.engine.world.lp.show();
            self.engine.world.mark_dirty();
        }
    }

    /// Applies what the workers posted; returns the intents it raised.
    pub fn pump(&mut self, now: Instant) -> Vec<SceneIntent> {
        let mut intents = Vec::new();
        for ev in self.mailbox.drain() {
            self.stats.events += 1;
            intents.extend(self.engine.handle(ev, now));
        }
        intents
    }

    /// The headless executor of intents: it sends what the scene sends and ignores what needs a
    /// window (a dialog, a restart into another zone: a smoke run stays in the zone it joined).
    pub fn execute(&mut self, intents: Vec<SceneIntent>) {
        for i in intents {
            if let SceneIntent::Send(m) = i {
                self.engine.send(m);
            }
        }
    }

    /// One wake: apply events, run a frame, execute intents. Returns when to wake next.
    pub fn step(&mut self, now: Instant) -> Option<Instant> {
        self.stats.wakes += 1;
        // The same gate the windowed loop runs first (sched::gate).
        match gate(&mut self.bp, &mut self.coalescer, now) {
            Gate::Defer(at) => return Some(at),
            Gate::Run { hidden: true } => {
                // Patches still apply (a chime must fire), no more often than 4 Hz; nothing draws.
                let intents = self.pump(now);
                self.execute(intents);
                return None;
            }
            Gate::Run { hidden: false } => {}
        }
        let mut intents = self.pump(now);
        let mut frame_intents = Vec::new();
        let world = &mut self.engine.world;
        let _ = self
            .guard
            .run("frame", || world.frame(now, &mut frame_intents));
        intents.extend(frame_intents);
        self.execute(intents);
        self.engine.world.next_deadline(now, false, None)
    }

    /// Runs the loop until `end` or until `stop` says so.
    pub fn run_until(&mut self, end: Instant, stop: impl Fn(&Driver) -> bool) {
        loop {
            let now = Instant::now();
            if now >= end || stop(self) {
                return;
            }
            let deadline = self.step(now);
            // Loading has no deadline of its own: events wake it. A hard bound keeps a wedged
            // loop from sleeping past the end.
            self.waiter.wait_until(earliest(deadline, Some(end)));
        }
    }

    /// Draws the last frame, checks it against an independent reference build, composes the chrome
    /// over it through egui offscreen and writes the PNG. Returns the fraction of world pixels that
    /// equal the reference.
    pub fn final_picture(&mut self, png: &Path) -> Result<f64, String> {
        let now = Instant::now();
        let wall = self.engine.world.wall_ms(now);
        let (w, h) = self.engine.world.size();
        let live = {
            let stats = self.engine.world.draw_now(wall);
            if stats.skipped {
                return Err("the final frame was skipped by the frame guard".to_owned());
            }
            self.engine
                .world
                .gpu
                .read_back()
                .map_err(|e| e.to_string())?
        };
        // The reference below is a second build of the same code, so a defect shared by both
        // (a blank frame, a lost sheet) would match itself at 100 %. This check does not depend on
        // it: the live frame must LOOK like a world.
        picture_sanity(&live)?;
        let reference = reference_frame(&mut self.engine.world, wall)?;
        let same = live
            .as_chunks::<4>()
            .0
            .iter()
            .zip(reference.as_chunks::<4>().0.iter())
            .filter(|(a, b)| a == b)
            .count();
        let matched = same as f64 / (live.len() / 4).max(1) as f64;

        // The chrome over the world: blit the world into an RGBA target, then paint egui on it.
        let gpu = self.engine.world.gpu.gpu.clone();
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("pa-app smoke composite"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let mut hud = pa_ui_hud::HudState::default();
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("pa-app smoke"),
            });
        self.engine
            .world
            .gpu
            .renderer
            .blit(&gpu, &mut encoder, &view);
        let raw = headless_input([w, h], 1.0, 1.0);
        let scene_view = self.engine.world.scene.view();
        drop(raw);
        self.layer.run_settled(&gpu, [w, h], 1.0, 1.0, 4, |ctx| {
            let _ = pa_ui_hud::Hud::show(ctx, scene_view, &mut hud);
        });
        self.layer.paint(&gpu, &mut encoder, &view, true);
        gpu.queue.submit(Some(encoder.finish()));
        let rgba = read_texture(&gpu, &tex, w, h)?;
        let bytes = pa_render::encode_png(w, h, &rgba).map_err(|e| e.to_string())?;
        std::fs::write(png, bytes).map_err(|e| format!("{}: {e}", png.display()))?;
        Ok(matched)
    }
}

/// The smallest number of distinct colours a drawn world has (ground, furniture and people are
/// dozens; a blank clear or one flat fill is one).
pub const MIN_DISTINCT_COLOURS: usize = 16;
/// The most one colour may cover before the frame counts as empty.
pub const MAX_SINGLE_COLOUR_SHARE: f64 = 0.95;

/// Whether `rgba` looks like a drawn world and not like a blank or flat frame. Independent of the
/// reference build, so it catches what both builds would draw wrongly in the same way.
pub fn picture_sanity(rgba: &[u8]) -> Result<(), String> {
    let mut counts: std::collections::HashMap<[u8; 4], usize> = std::collections::HashMap::new();
    let (px, _) = rgba.as_chunks::<4>();
    for p in px {
        *counts.entry(*p).or_default() += 1;
    }
    let total = px.len().max(1);
    let top = counts.values().copied().max().unwrap_or(0);
    if counts.len() < MIN_DISTINCT_COLOURS {
        return Err(format!(
            "the world frame has {} distinct colours (at least {MIN_DISTINCT_COLOURS} expected): it is blank or flat",
            counts.len()
        ));
    }
    if top as f64 / total as f64 > MAX_SINGLE_COLOUR_SHARE {
        return Err(format!(
            "one colour covers {:.1} % of the world frame: nothing was drawn",
            top as f64 / total as f64 * 100.0
        ));
    }
    Ok(())
}

/// Draws the world's current state a second time with a builder and a renderer that have never
/// seen it, and reads it back.
fn reference_frame(world: &mut crate::world::World, wall_ms: f64) -> Result<Vec<u8>, String> {
    let (w, h) = world.size();
    let mut renderer = pa_render::Renderer::new(&world.gpu.gpu, w, h, None);
    let mut draw = world
        .text
        .with_system(|t| pa_drawlist::DrawBuilder::new(&world.art, t));
    draw.set_texture_host(world.gpu.host());
    if let Some(tv) = &world.tv {
        draw.set_tv_source(Box::new(tv.clone()));
    }
    let cam = world.render_camera();
    let clocks = pa_drawlist::Clocks {
        wall_ms,
        game_ms: world.lp.clock.now_ms,
    };
    let mut list = pa_render::DisplayList::default();
    let (art, view) = (&world.art, world.scene.view());
    world
        .text
        .with_system(|t| draw.build_into(view, art, t, &cam, &clocks, &mut list));
    // A builder that has never seen the world asks for every piece at once. After the art store
    // released its decoded pixels (`release_decoded`) the large images answer "pending" and decode
    // in the background, so this first build is missing them: wait, then build again.
    if world.art.wait_decoded(std::time::Duration::from_secs(10)) && world.art.decoded_again() > 0 {
        list = pa_render::DisplayList::default();
        draw.invalidate();
        world
            .text
            .with_system(|t| draw.build_into(view, art, t, &cam, &clocks, &mut list));
    }
    world.gpu.upload(&world.art);
    let stats = renderer.render(
        &world.gpu.gpu,
        &world.gpu.pages.borrow(),
        &list,
        &cam,
        pa_render::Target::Offscreen,
    );
    if stats.skipped {
        return Err("the reference frame was skipped".to_owned());
    }
    renderer
        .read_back_rgba(&world.gpu.gpu)
        .map_err(|e| e.to_string())
}

/// Reads an RGBA8 texture back as tightly packed bytes.
pub fn read_texture(
    gpu: &pa_render::Gpu,
    tex: &wgpu::Texture,
    w: u32,
    h: u32,
) -> Result<Vec<u8>, String> {
    let row = w * 4;
    let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pa-app readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("pa-app readback"),
        });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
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
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| format!("poll: {e}"))?;
    rx.recv()
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("map: {e}"))?;
    let mut out = Vec::with_capacity((row * h) as usize);
    {
        let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
        for y in 0..h as usize {
            let s = y * padded as usize;
            out.extend_from_slice(&data[s..s + row as usize]);
        }
    }
    buffer.unmap();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_or_flat_frame_is_refused_even_though_it_would_match_its_own_reference() {
        let blank = vec![0u8; 400 * 300 * 4];
        assert!(picture_sanity(&blank).is_err());
        // Nearly all one colour with a few specks: still nothing drawn.
        let mut flat = vec![30u8; 400 * 300 * 4];
        for i in 0..40 {
            flat[i * 4] = i as u8;
        }
        assert!(picture_sanity(&flat).is_err());
        // Something world-like: many colours, none dominant.
        let busy: Vec<u8> = (0..400 * 300u32)
            .flat_map(|i| {
                [
                    (i % 37) as u8 * 6,
                    (i % 11) as u8 * 20,
                    (i / 400 % 29) as u8 * 8,
                    255,
                ]
            })
            .collect();
        assert!(picture_sanity(&busy).is_ok());
    }
}
