//! The two seams to the outside world that the draw list needs and does not own.
//!
//! * [`TextureHost`]: a few pictures cannot live in the shared atlas pages — a placed image (up to
//!   2000 px wide), a television picture (LINEAR, replaced by whoever walks up), the rain and beam
//!   sheets (`GL_REPEAT` needs a whole texture) and the short-lived text of chat bubbles. pa-render
//!   creates those on the GPU ([`pa_render::AtlasPages::create_texture`]); pa-drawlist has no GPU,
//!   so the application hands it something that does.
//! * [`TvSource`]: the television pictures pa-assets fetches and decodes
//!   ([`pa_assets::TvLayer`] in the application, a plain [`pa_assets::TvPictures`] in tests).

use std::collections::BTreeMap;
use std::sync::Mutex;

use pa_assets::{TexUpload, TvLayer, TvPictureInfo, TvPictures};
use pa_render::{Sampling, TextureId};
use pa_wire::TvScreenSync;

/// Creates and removes standalone GPU textures on behalf of the draw list.
///
/// The draw list calls it only from [`crate::DrawBuilder::build`] (the main thread, which also owns
/// the GPU). Ids must never be reused, as [`pa_render::AtlasPages`] guarantees.
pub trait TextureHost {
    /// Creates a `w` by `h` texture from straight RGBA8 (`w * h * 4` bytes); `None` when it cannot
    /// (zero size, over the device limit): the picture then draws nothing.
    fn create(&mut self, w: u32, h: u32, rgba: &[u8], sampling: Sampling) -> Option<TextureId>;
    /// Removes a texture the draw list no longer wants.
    fn remove(&mut self, id: TextureId);
}

/// The television pictures, with their lifetime ([`TvPictures::reconcile_targets`]).
pub trait TvSource {
    /// Diffs the synced screens against what is held: returns pictures that arrived since the last
    /// call (create textures for them) and sources nobody wants any more (remove theirs). Starts
    /// the fetches it needs.
    fn reconcile(
        &self,
        screens: &BTreeMap<String, TvScreenSync>,
        is_target: &dyn Fn(&str) -> bool,
    ) -> (Vec<TexUpload>, Vec<String>);
    /// The frame to show `elapsed_ms` into the television's playback: index and source rect
    /// `(x, y, w, h)` in the picture's grid. `None` until the picture has loaded.
    fn frame(&self, show: &TvScreenSync, elapsed_ms: f64) -> Option<(usize, (u32, u32, u32, u32))>;
    /// What a loaded picture is made of.
    fn picture(&self, src: &str) -> Option<TvPictureInfo>;
}

impl TvSource for TvLayer {
    fn reconcile(
        &self,
        screens: &BTreeMap<String, TvScreenSync>,
        is_target: &dyn Fn(&str) -> bool,
    ) -> (Vec<TexUpload>, Vec<String>) {
        TvLayer::reconcile(self, screens, |k| is_target(k))
    }
    fn frame(&self, show: &TvScreenSync, elapsed_ms: f64) -> Option<(usize, (u32, u32, u32, u32))> {
        TvLayer::frame(self, show, elapsed_ms)
    }
    fn picture(&self, src: &str) -> Option<TvPictureInfo> {
        TvLayer::picture(self, src)
    }
}

/// A [`TvPictures`] behind a mutex, for hosts and tests that deliver pictures themselves.
impl TvSource for Mutex<TvPictures> {
    fn reconcile(
        &self,
        screens: &BTreeMap<String, TvScreenSync>,
        is_target: &dyn Fn(&str) -> bool,
    ) -> (Vec<TexUpload>, Vec<String>) {
        let d = self
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .reconcile_targets(screens, |k| is_target(k));
        (d.uploads, d.free)
    }
    fn frame(&self, show: &TvScreenSync, elapsed_ms: f64) -> Option<(usize, (u32, u32, u32, u32))> {
        self.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .frame(show, elapsed_ms)
    }
    fn picture(&self, src: &str) -> Option<TvPictureInfo> {
        self.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .picture(src)
    }
}

/// A shared source (the application keeps a clone to deliver pictures through).
impl<T: TvSource + ?Sized> TvSource for std::sync::Arc<T> {
    fn reconcile(
        &self,
        screens: &BTreeMap<String, TvScreenSync>,
        is_target: &dyn Fn(&str) -> bool,
    ) -> (Vec<TexUpload>, Vec<String>) {
        (**self).reconcile(screens, is_target)
    }
    fn frame(&self, show: &TvScreenSync, elapsed_ms: f64) -> Option<(usize, (u32, u32, u32, u32))> {
        (**self).frame(show, elapsed_ms)
    }
    fn picture(&self, src: &str) -> Option<TvPictureInfo> {
        (**self).picture(src)
    }
}
