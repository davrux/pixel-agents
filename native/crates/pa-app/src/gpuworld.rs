//! The GPU side of the world: the device, the atlas pages, the sprite renderer, and the texture
//! host the draw list creates its standalone textures through. One instance serves the window and
//! the headless modes alike (D11: the world is drawn at CSS-pixel size into an offscreen texture
//! whichever of the two it is).

use std::cell::RefCell;
use std::rc::Rc;

use pa_assets::{ArtStore, PageUpload};
use pa_drawlist::TextureHost;
use pa_render::{
    AtlasPages, BackendChoice, Camera, DisplayList, FrameStats, Gpu, PageId, Rect, RenderError,
    Renderer, Sampling, Target, TextureId,
};

/// Device, pages and renderer. Not `Send`: it lives on the main thread, which owns the GPU.
pub struct GpuWorld {
    /// The device.
    pub gpu: Rc<Gpu>,
    /// The atlas pages and standalone textures.
    pub pages: Rc<RefCell<AtlasPages>>,
    /// The sprite renderer and its CSS-pixel offscreen target.
    pub renderer: Renderer,
}

struct Host {
    gpu: Rc<Gpu>,
    pages: Rc<RefCell<AtlasPages>>,
}

impl TextureHost for Host {
    fn create(&mut self, w: u32, h: u32, rgba: &[u8], sampling: Sampling) -> Option<TextureId> {
        self.pages
            .borrow_mut()
            .create_texture(&self.gpu, w, h, sampling, rgba)
    }
    fn remove(&mut self, id: TextureId) {
        self.pages.borrow_mut().remove_texture(id);
    }
}

impl GpuWorld {
    /// A headless device and a `w`x`h` offscreen target. Fails with [`RenderError::NoAdapter`]
    /// where there is no adapter: a headless run must say so, never pretend.
    pub fn headless(w: u32, h: u32, gl: bool) -> Result<GpuWorld, RenderError> {
        let backend = if gl {
            BackendChoice::Gl
        } else {
            BackendChoice::Primary
        };
        let gpu = Gpu::headless(backend)?;
        Ok(GpuWorld::from_gpu(gpu, w, h, None))
    }

    /// Wraps an existing device (the window path, which made it against its surface).
    pub fn from_gpu(
        gpu: Gpu,
        w: u32,
        h: u32,
        surface_format: Option<wgpu::TextureFormat>,
    ) -> GpuWorld {
        let renderer = Renderer::new(&gpu, w, h, surface_format);
        GpuWorld {
            gpu: Rc::new(gpu),
            pages: Rc::new(RefCell::new(AtlasPages::new())),
            renderer,
        }
    }

    /// A texture host for the draw list over this device.
    pub fn host(&self) -> Box<dyn TextureHost> {
        Box::new(Host {
            gpu: self.gpu.clone(),
            pages: self.pages.clone(),
        })
    }

    /// Drops every page and standalone texture (RENDER-52: a new zone visit starts from page 0, as
    /// the packer does). The renderer keeps its pipeline.
    pub fn reset_pages(&mut self) {
        *self.pages.borrow_mut() = AtlasPages::new();
    }

    /// Writes what the packer produced since the last call to the pages. Must run before the frame
    /// that draws it.
    pub fn upload(&self, art: &ArtStore) -> usize {
        self.apply_uploads(art.take_uploads())
    }

    /// Writes a batch of uploads; returns how many rectangles went to the GPU.
    pub fn apply_uploads(&self, ups: Vec<PageUpload>) -> usize {
        let n = ups.len();
        let mut pages = self.pages.borrow_mut();
        for u in ups {
            while pages.page_count() <= u.page as usize {
                pages.alloc_page(&self.gpu);
            }
            pages.upload(
                &self.gpu,
                PageId(u.page),
                Rect {
                    x: u.rect.x,
                    y: u.rect.y,
                    w: u.rect.w,
                    h: u.rect.h,
                },
                &u.rgba,
            );
        }
        n
    }

    /// Draws the world into the offscreen target (no presentation).
    pub fn render_offscreen(&mut self, list: &DisplayList, cam: &Camera) -> FrameStats {
        self.renderer.render(
            &self.gpu,
            &self.pages.borrow(),
            list,
            cam,
            Target::Offscreen,
        )
    }

    /// Reads the offscreen target back as straight RGBA8.
    pub fn read_back(&self) -> Result<Vec<u8>, RenderError> {
        self.renderer.read_back_rgba(&self.gpu)
    }

    /// wgpu errors that reached the device's uncaptured-error handler.
    pub fn errors(&self) -> u64 {
        self.gpu.error_count()
    }
}
