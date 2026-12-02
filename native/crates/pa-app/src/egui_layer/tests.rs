use super::*;
use crate::driver::read_texture;
use pa_render::{BackendChoice, Gpu};

fn target(gpu: &Gpu, w: u32, h: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test target"),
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
    (tex, view)
}

fn clear(gpu: &Gpu, view: &wgpu::TextureView) {
    let mut e = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    drop(e.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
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
    }));
    gpu.queue.submit(Some(e.finish()));
}

#[test]
fn run_needed_is_the_d8_rule() {
    assert!(
        run_needed(true, false, false, false),
        "any UI input runs egui"
    );
    assert!(
        run_needed(false, true, false, false),
        "so does a UI state change"
    );
    assert!(
        run_needed(false, false, true, false),
        "and a repaint egui asked for"
    );
    assert!(
        run_needed(false, false, false, true),
        "the first frame has nothing to replay"
    );
    assert!(
        !run_needed(false, false, false, false),
        "a world-only frame replays"
    );
}

/// D8, the counter asserted: a world-only frame does not call egui's run, a frame with UI input
/// does, and the replayed pixels are the ones the run painted.
#[test]
fn a_world_only_frame_replays_and_a_ui_frame_runs() {
    let gpu = Gpu::headless(BackendChoice::Primary)
        .unwrap_or_else(|e| panic!("no usable GPU adapter ({e}); this test FAILS without one"));
    let (w, h) = (320u32, 200u32);
    let mut layer = EguiLayer::new(&gpu, wgpu::TextureFormat::Rgba8Unorm, text_system(false));
    let (tex, view) = target(&gpu, w, h);
    let ui = |ctx: &egui::Context| {
        egui::Area::new(egui::Id::unique("probe"))
            .fixed_pos(egui::pos2(10.0, 10.0))
            .show(ctx, |ui| {
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(120.0, 60.0)),
                    0.0,
                    egui::Color32::from_rgb(200, 30, 40),
                );
            });
    };

    // Frame 1: nothing cached, egui runs.
    assert!(run_needed(false, false, false, !layer.has_run()));
    clear(&gpu, &view);
    layer.run_settled(&gpu, [w, h], 1.0, 0.0, 4, ui);
    let mut e = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    layer.paint(&gpu, &mut e, &view, true);
    gpu.queue.submit(Some(e.finish()));
    let first = read_texture(&gpu, &tex, w, h).unwrap();
    let runs_after_first = layer.runs();
    assert!((1..=4).contains(&runs_after_first) && layer.replays() == 0);
    let at = |img: &[u8], x: u32, y: u32| -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    // An Area fades in over its first frames, so the red is not yet full strength: it is red.
    let p = at(&first, 60, 40);
    assert!(
        p[0] > 60 && u32::from(p[0]) > 3 * u32::from(p[1]),
        "the rectangle is painted: {p:?}"
    );
    assert_eq!(at(&first, 250, 150)[..3], [0, 0, 0]);

    // Frames 2-6: world-only. egui is NOT run; the layer is painted from the cache each time.
    for _ in 0..5 {
        assert!(!run_needed(false, false, false, !layer.has_run()));
        clear(&gpu, &view);
        let mut e = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        layer.paint(&gpu, &mut e, &view, false);
        gpu.queue.submit(Some(e.finish()));
    }
    assert_eq!(
        (layer.runs(), layer.replays()),
        (runs_after_first, 5),
        "five world-only frames, zero egui runs"
    );
    let replayed = read_texture(&gpu, &tex, w, h).unwrap();
    assert_eq!(
        first, replayed,
        "a replay paints exactly what the run painted"
    );

    // A frame with UI input runs egui again.
    assert!(run_needed(true, false, false, !layer.has_run()));
    let mut raw = headless_input([w, h], 1.0, 0.1);
    raw.events
        .push(egui::Event::PointerMoved(egui::pos2(50.0, 50.0)));
    layer.run(&gpu, raw, [w, h], 1.0, ui);
    assert_eq!(layer.runs(), runs_after_first + 1);
}

/// The chrome of the real application paints something visible through the same path (pa-ui-hud's
/// strip): the smoke PNG's HUD is this.
#[test]
fn the_hud_strip_paints_pixels() {
    let gpu = Gpu::headless(BackendChoice::Primary).expect("a GPU adapter");
    let (w, h) = (1400u32, 813u32);
    let mut layer = EguiLayer::new(&gpu, wgpu::TextureFormat::Rgba8Unorm, text_system(false));
    let (tex, view) = target(&gpu, w, h);
    clear(&gpu, &view);
    let scene = pa_scene::Scene::new("uponu");
    let mut hud = pa_ui_hud::HudState::default();
    layer.run_settled(&gpu, [w, h], 1.0, 0.0, 4, |ctx| {
        let _ = pa_ui_hud::Hud::show(ctx, scene.view(), &mut hud);
    });
    let mut e = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    layer.paint(&gpu, &mut e, &view, true);
    gpu.queue.submit(Some(e.finish()));
    let img = read_texture(&gpu, &tex, w, h).unwrap();
    let lit = img
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[..3] != [0, 0, 0])
        .count();
    assert!(lit > 500, "the HUD strip painted {lit} pixels");
}
