//! The GPU side of the runtime atlas, plus standalone textures.
//!
//! Packing decisions are made CPU-side by pa-assets; here a page is one 1024² RGBA texture and an
//! upload is a sub-rect write. **No CPU copy of any pixel is kept.** Pixels arrive as straight
//! RGBA8 and are stored premultiplied (`round(c * a / 255)`), which is what the browser stored
//! for every image Phaser uploaded (a 2D canvas is premultiplied at 8 bits), so a semi-transparent
//! edge pixel quantises the same way.

use crate::gpu::Gpu;
use crate::types::{PageId, Rect, Sampling, TexRef, TextureId};

/// Atlas page edge in px.
pub const ATLAS_PAGE_SIZE: u32 = 1024;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

struct Entry {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    width: u32,
    height: u32,
    sampling: Sampling,
}

/// Pages and standalone textures. Standalone texture ids are never reused.
pub struct AtlasPages {
    pages: Vec<Entry>,
    textures: Vec<Option<Entry>>,
    version: u64,
}

impl AtlasPages {
    /// No pages yet.
    pub fn new() -> Self {
        Self {
            pages: Vec::new(),
            textures: Vec::new(),
            version: 0,
        }
    }

    /// Allocates a new 1024² RGBA page, sampled NEAREST.
    pub fn alloc_page(&mut self, gpu: &Gpu) -> PageId {
        let e = make_entry(
            gpu,
            ATLAS_PAGE_SIZE,
            ATLAS_PAGE_SIZE,
            Sampling::Nearest,
            "atlas page",
        );
        self.pages.push(e);
        self.version += 1;
        PageId((self.pages.len() - 1) as u32)
    }

    /// Bumped whenever a page or texture appears or disappears, i.e. whenever a sprite that drew
    /// nothing for want of art may start to (the renderer's static cache keys on it).
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Number of pages.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Sub-rect upload of straight RGBA8; no CPU copy is kept. A rect outside the page or a buffer
    /// of the wrong length is logged and ignored (art arrives from a server: never a panic).
    pub fn upload(&mut self, gpu: &Gpu, page: PageId, rect: Rect, rgba: &[u8]) {
        let Some(e) = self.pages.get(page.0 as usize) else {
            tracing::warn!(target: "pa_render", "upload to unknown page {}", page.0);
            return;
        };
        write_rect(gpu, e, rect, rgba);
    }

    /// Creates a standalone texture from straight RGBA8 (`w * h * 4` bytes). `None` when the size
    /// is zero, over the device limit, or the buffer length is wrong.
    pub fn create_texture(
        &mut self,
        gpu: &Gpu,
        w: u32,
        h: u32,
        sampling: Sampling,
        rgba: &[u8],
    ) -> Option<TextureId> {
        let max = gpu.device.limits().max_texture_dimension_2d;
        if w == 0 || h == 0 || w > max || h > max || rgba.len() != (w as usize) * (h as usize) * 4 {
            tracing::warn!(target: "pa_render", "refused standalone texture {w}x{h} ({} bytes)", rgba.len());
            return None;
        }
        let e = make_entry(gpu, w, h, sampling, "standalone texture");
        write_rect(gpu, &e, Rect { x: 0, y: 0, w, h }, rgba);
        self.textures.push(Some(e));
        self.version += 1;
        Some(TextureId((self.textures.len() - 1) as u32))
    }

    /// Replaces the whole picture of a texture (same size) — a TV's next frame grid, say.
    pub fn update_texture(&mut self, gpu: &Gpu, id: TextureId, rgba: &[u8]) {
        let Some(Some(e)) = self.textures.get(id.0 as usize) else {
            return;
        };
        write_rect(
            gpu,
            e,
            Rect {
                x: 0,
                y: 0,
                w: e.width,
                h: e.height,
            },
            rgba,
        );
    }

    /// Destroys a standalone texture (GPU memory is not collected for you). Its id stays retired.
    pub fn remove_texture(&mut self, id: TextureId) {
        if let Some(slot) = self.textures.get_mut(id.0 as usize)
            && let Some(e) = slot.take()
        {
            e.texture.destroy();
            self.version += 1;
        }
    }

    /// Live standalone textures.
    pub fn texture_count(&self) -> usize {
        self.textures.iter().flatten().count()
    }

    /// Pixel size of a page or texture; `None` when it does not exist (art still in flight).
    pub fn dims(&self, t: TexRef) -> Option<(u32, u32)> {
        self.entry(t).map(|e| (e.width, e.height))
    }

    /// The sampling a texture was created with.
    pub fn sampling(&self, t: TexRef) -> Option<Sampling> {
        self.entry(t).map(|e| e.sampling)
    }

    pub(crate) fn bind_group(&self, t: TexRef) -> Option<&wgpu::BindGroup> {
        self.entry(t).map(|e| &e.bind_group)
    }

    fn entry(&self, t: TexRef) -> Option<&Entry> {
        match t {
            TexRef::Page(p) => self.pages.get(p.0 as usize),
            TexRef::Texture(id) => self.textures.get(id.0 as usize).and_then(|s| s.as_ref()),
        }
    }
}

impl Default for AtlasPages {
    fn default() -> Self {
        Self::new()
    }
}

fn make_entry(gpu: &Gpu, width: u32, height: u32, sampling: Sampling, label: &str) -> Entry {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let s = &gpu.samplers;
    let (nearest, linear) = match sampling {
        Sampling::Repeat => (&s.nearest_repeat, &s.linear_repeat),
        _ => (&s.nearest_clamp, &s.linear_clamp),
    };
    let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout: &gpu.tex_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(nearest),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(linear),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&view),
            },
        ],
    });
    Entry {
        texture,
        bind_group,
        width,
        height,
        sampling,
    }
}

/// `round(c * a / 255)` in integers (the fraction is never exactly one half, 255 being odd).
#[inline]
pub fn premultiply_channel(c: u8, a: u8) -> u8 {
    ((u32::from(c) * u32::from(a) + 127) / 255) as u8
}

/// Straight RGBA8 to premultiplied RGBA8.
pub fn premultiply(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for px in rgba.as_chunks::<4>().0 {
        let a = px[3];
        out.extend_from_slice(&[
            premultiply_channel(px[0], a),
            premultiply_channel(px[1], a),
            premultiply_channel(px[2], a),
            a,
        ]);
    }
    out
}

fn write_rect(gpu: &Gpu, e: &Entry, r: Rect, rgba: &[u8]) {
    let fits = r.w > 0
        && r.h > 0
        && r.x.checked_add(r.w).is_some_and(|x| x <= e.width)
        && r.y.checked_add(r.h).is_some_and(|y| y <= e.height)
        && rgba.len() == (r.w as usize) * (r.h as usize) * 4;
    if !fits {
        tracing::warn!(target: "pa_render", "refused upload {r:?} ({} bytes) into {}x{}", rgba.len(), e.width, e.height);
        return;
    }
    let data = premultiply(rgba);
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &e.texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: r.x,
                y: r.y,
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        &data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(r.w * 4),
            rows_per_image: Some(r.h),
        },
        wgpu::Extent3d {
            width: r.w,
            height: r.h,
            depth_or_array_layers: 1,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiply_rounds_to_nearest() {
        assert_eq!(premultiply_channel(255, 255), 255);
        assert_eq!(premultiply_channel(255, 0), 0);
        assert_eq!(premultiply_channel(255, 128), 128);
        assert_eq!(premultiply_channel(100, 1), 0);
        assert_eq!(premultiply_channel(200, 1), 1); // 200/255 = 0.78
        for c in 0..=255u32 {
            for a in 0..=255u32 {
                let want = ((c * a) as f64 / 255.0).round() as u8;
                assert_eq!(premultiply_channel(c as u8, a as u8), want, "{c} {a}");
            }
        }
    }
}
