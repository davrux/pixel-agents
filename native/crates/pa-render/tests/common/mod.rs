//! Shared helpers of the headless render tests: a GPU (a missing adapter FAILS the test), a
//! synthetic atlas page whose every texel is known, and golden-PNG comparison.
#![allow(dead_code)]

use pa_render::{
    AtlasPages, BackendChoice, Camera, DisplayList, Gpu, PageId, Rect, Renderer, Sprite,
    SpriteFlags, SpriteKind, Target, TexRef, decode_png, encode_png,
};

/// A device, or a loud failure: a headless test must never skip for want of an adapter.
pub fn gpu() -> Gpu {
    match Gpu::headless(BackendChoice::Primary) {
        Ok(g) => {
            eprintln!(
                "adapter: {:?} / {} / {:?}",
                g.adapter_info.backend, g.adapter_info.name, g.adapter_info.device_type
            );
            g
        }
        Err(e) => panic!(
            "no usable GPU adapter ({e}); pa-render's tests FAIL without one (set PA_RENDER_ADAPTER to select, lavapipe in CI)"
        ),
    }
}

/// The colour of texel (x, y) of the synthetic art, straight RGBA. Opaque except where noted.
/// Tile A: x 0..16, y 0..16.   Tile B: x 16..32, y 0..16.   Figure C: x 32..48, y 0..32 (holes).
/// Glass D: x 48..64, y 0..16, alpha 128.
pub fn texel(x: u32, y: u32) -> [u8; 4] {
    let h = |a: u32, b: u32, k: u32| {
        ((a.wrapping_mul(73) ^ b.wrapping_mul(151) ^ k.wrapping_mul(37)).wrapping_add(a * b)) as u8
    };
    match (x, y) {
        (0..=15, 0..=15) => {
            // Checker of four distinct colours with a diagonal.
            let c = ((x / 4) + (y / 4)) % 2;
            if x == y {
                [255, 255, 255, 255]
            } else if c == 0 {
                [200, 40 + (x as u8) * 8, 30, 255]
            } else {
                [20, 90, 160 + (y as u8) * 4, 255]
            }
        }
        (16..=31, 0..=15) => [h(x, y, 1), h(x, y, 2), h(x, y, 3), 255],
        (32..=47, 0..=31) => {
            let (lx, ly) = (x - 32, y);
            if (lx + ly) % 5 == 0 {
                [0, 0, 0, 0]
            } else {
                [220, 180 - ly as u8 * 4, 60 + lx as u8 * 8, 255]
            }
        }
        (48..=63, 0..=15) => [240, 240, 40, 128],
        _ => [0, 0, 0, 0],
    }
}

/// A page holding the synthetic art at the top-left (everything else transparent).
pub fn atlas(gpu: &Gpu) -> (AtlasPages, PageId) {
    let mut pages = AtlasPages::new();
    let page = pages.alloc_page(gpu);
    let (w, h) = (64u32, 32u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(&texel(x, y));
        }
    }
    pages.upload(gpu, page, Rect { x: 0, y: 0, w, h }, &rgba);
    (pages, page)
}

pub const TILE_A: [f32; 4] = [0.0, 0.0, 16.0, 16.0];
pub const TILE_B: [f32; 4] = [16.0, 0.0, 16.0, 16.0];
pub const FIGURE_C: [f32; 4] = [32.0, 0.0, 16.0, 32.0];
pub const GLASS_D: [f32; 4] = [48.0, 0.0, 16.0, 16.0];

/// An axis-aligned sprite whose quad is exactly its source size at (x, y).
pub fn sprite(
    page: PageId,
    src: [f32; 4],
    x: f32,
    y: f32,
    depth: f64,
    kind: SpriteKind,
    id: u64,
) -> Sprite {
    Sprite {
        tex: TexRef::Page(page),
        src,
        quad: [
            [x, y],
            [x + src[2], y],
            [x + src[2], y + src[3]],
            [x, y + src[3]],
        ],
        depth,
        kind,
        id,
        tint: [1.0; 3],
        alpha: 1.0,
        flags: SpriteFlags::default(),
    }
}

/// A map of `cols`×`rows` ground tiles (alternating A/B) as statics, plus a few walls.
pub fn ground(page: PageId, cols: u32, rows: u32) -> Vec<Sprite> {
    let mut v = Vec::new();
    let mut id = 0;
    for r in 0..rows {
        for c in 0..cols {
            let src = if (c + r) % 3 == 0 { TILE_B } else { TILE_A };
            v.push(sprite(
                page,
                src,
                (c * 16) as f32,
                (r * 16) as f32,
                -100000.0,
                SpriteKind::Ground,
                id,
            ));
            id += 1;
        }
    }
    v
}

pub fn cam(zoom: f64, sx: f64, sy: f64, w: u32, h: u32) -> Camera {
    Camera {
        scroll_x: sx,
        scroll_y: sy,
        zoom,
        width: w,
        height: h,
    }
}

/// Renders and reads the offscreen target back as straight RGBA8.
pub fn frame(
    gpu: &Gpu,
    r: &mut Renderer,
    pages: &AtlasPages,
    list: &DisplayList,
    c: &Camera,
) -> Vec<u8> {
    let stats = r.render(gpu, pages, list, c, Target::Offscreen);
    assert!(!stats.skipped, "frame skipped");
    let out = r.read_back_rgba(gpu).expect("readback");
    assert_eq!(
        gpu.error_count(),
        0,
        "a wgpu error was raised: {:?}",
        gpu.error_messages()
    );
    out
}

pub fn px(buf: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

fn golden_path(name: &str) -> String {
    format!("{}/tests/golden/{name}.png", env!("CARGO_MANIFEST_DIR"))
}

/// Compares against a committed PNG. `UPDATE_GOLDEN=1` (re)writes it. Returns (max channel diff, differing pixels).
pub fn check_golden(name: &str, w: u32, h: u32, rgba: &[u8]) -> (u32, usize) {
    let path = golden_path(name);
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::write(&path, encode_png(w, h, rgba).unwrap()).unwrap();
        eprintln!("golden written: {path}");
    }
    let bytes = std::fs::read(&path).unwrap_or_else(|e| {
        panic!("golden {path} missing ({e}); run with UPDATE_GOLDEN=1 once on a reference adapter")
    });
    let (gw, gh, want) = decode_png(&bytes).unwrap();
    assert_eq!((gw, gh), (w, h), "golden size");
    let mut max = 0u32;
    let mut differing = 0usize;
    for (a, b) in rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(want.as_chunks::<4>().0.iter())
    {
        let d = a
            .iter()
            .zip(b)
            .map(|(x, y)| u32::from(x.abs_diff(*y)))
            .max()
            .unwrap();
        if d > 0 {
            differing += 1;
        }
        max = max.max(d);
    }
    (max, differing)
}

/// The scroll that puts world point (wx, wy) at the viewport's top-left for zoom `z`
/// (Phaser: view top-left = scroll + W/2 - W/(2z)).
pub fn cam_at(z: f64, wx: f64, wy: f64, w: u32, h: u32) -> Camera {
    let (fw, fh) = (f64::from(w), f64::from(h));
    Camera {
        scroll_x: wx - fw / 2.0 + fw / (2.0 * z),
        scroll_y: wy - fh / 2.0 + fh / (2.0 * z),
        zoom: z,
        width: w,
        height: h,
    }
}

/// A 640×480 map with walls and furniture whose depths interleave, and some that tie.
pub fn world_scene(page: PageId) -> DisplayList {
    use pa_render::SpriteKind::*;
    let mut statics = ground(page, 40, 30);
    // Wall pieces at x.5 depths, standing decals at integer depths; creation order = id.
    let mut id = 10_000;
    for c in 0..40u32 {
        statics.push(sprite(page, TILE_A, (c * 16) as f32, 0.0, 7.5, Wall, id));
        id += 1;
    }
    for r in 2..12u32 {
        statics.push(sprite(
            page,
            FIGURE_C,
            160.0,
            (r * 16) as f32,
            f64::from(r * 16 + 32),
            Decal,
            id,
        ));
        id += 1;
    }
    // A picture that must never be culled, far outside any view.
    let mut far = sprite(page, TILE_B, 2000.0, 2000.0, -99999.0, Image, id);
    far.flags.no_cull = true;
    statics.push(far);
    let mut sorted = Vec::new();
    for (fid, (x, y)) in (1u64..).zip([
        (40.0, 40.0),
        (56.0, 44.0),
        (72.0, 40.0),
        (120.0, 90.0),
        (130.0, 96.0),
        (300.0, 200.0),
    ]) {
        sorted.push(sprite(
            page,
            FIGURE_C,
            x,
            y,
            f64::from(y as u32 + 32),
            Furniture,
            fid,
        ));
    }
    // Two characters tying in depth and kind (id decides), a pet tying with them (kind decides).
    sorted.push(sprite(page, FIGURE_C, 100.0, 60.0, 100.5, Character, 2));
    sorted.push(sprite(page, FIGURE_C, 106.0, 62.0, 100.5, Character, 1));
    sorted.push(sprite(page, TILE_B, 110.0, 70.0, 100.5, Pet, 1_000_000));
    // Mirrored in both axes, and a glass pane.
    let mut m = sprite(page, FIGURE_C, 20.0, 60.0, 92.0, Furniture, 50);
    m.flags.flip_x = true;
    sorted.push(m);
    let mut m = sprite(page, FIGURE_C, 36.0, 60.0, 92.0, Furniture, 51);
    m.flags.flip_y = true;
    sorted.push(m);
    sorted.push(sprite(page, GLASS_D, 60.0, 56.0, 93.0, Effect, 52));
    DisplayList {
        statics,
        statics_generation: 1,
        sorted,
    }
}

/// Reads an arbitrary RGBA8-ish texture back (the tests' stand-in swapchain).
pub fn read_texture(gpu: &Gpu, tex: &wgpu::Texture, w: u32, h: u32) -> Vec<u8> {
    let row = w * 4;
    let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    enc.copy_texture_to_buffer(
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
    gpu.queue.submit(Some(enc.finish()));
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mut out = Vec::new();
    {
        let data = buffer.slice(..).get_mapped_range().unwrap();
        for y in 0..h as usize {
            out.extend_from_slice(&data[y * padded as usize..y * padded as usize + row as usize]);
        }
    }
    buffer.unmap();
    out
}
