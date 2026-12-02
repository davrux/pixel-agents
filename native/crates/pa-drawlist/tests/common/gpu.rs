//! A real GPU behind the draw list: pages and textures in pa-render, and a headless readback.
#![allow(dead_code, missing_docs, clippy::print_stderr)]

use std::cell::RefCell;
use std::rc::Rc;

use pa_assets::ArtStore;
use pa_drawlist::TextureHost;
use pa_render::{
    AtlasPages, BackendChoice, Camera, DisplayList, Gpu, PageId, Rect, Renderer, Sampling, Target,
    TextureId,
};

pub struct GpuWorld {
    pub gpu: Rc<Gpu>,
    pub pages: Rc<RefCell<AtlasPages>>,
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
    pub fn new(w: u32, h: u32) -> GpuWorld {
        let gpu = Gpu::headless(BackendChoice::Primary)
            .unwrap_or_else(|e| panic!("no usable GPU adapter ({e}); this test FAILS without one"));
        eprintln!(
            "adapter: {:?} / {}",
            gpu.adapter_info.backend, gpu.adapter_info.name
        );
        GpuWorld {
            renderer: Renderer::new(&gpu, w, h, None),
            gpu: Rc::new(gpu),
            pages: Rc::new(RefCell::new(AtlasPages::new())),
        }
    }

    /// A texture host for the draw list over this GPU.
    pub fn host(&self) -> Box<dyn TextureHost> {
        Box::new(Host {
            gpu: self.gpu.clone(),
            pages: self.pages.clone(),
        })
    }

    /// Uploads whatever the art store packed since the last call.
    pub fn upload(&self, art: &ArtStore) {
        let mut pages = self.pages.borrow_mut();
        for u in art.take_uploads() {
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
    }

    /// Renders and reads the offscreen target back as straight RGBA8.
    pub fn render(&mut self, list: &DisplayList, cam: &Camera) -> Vec<u8> {
        let stats = self.renderer.render(
            &self.gpu,
            &self.pages.borrow(),
            list,
            cam,
            Target::Offscreen,
        );
        assert!(!stats.skipped, "frame skipped");
        let out = self.renderer.read_back_rgba(&self.gpu).expect("readback");
        assert_eq!(
            self.gpu.error_count(),
            0,
            "wgpu errors: {:?}",
            self.gpu.error_messages()
        );
        out
    }
}

impl GpuWorld {
    /// Uploads a batch of page uploads taken from the art store.
    pub fn apply_uploads(&self, ups: Vec<pa_assets::PageUpload>) {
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
    }
}
