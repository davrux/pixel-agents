//! Test support used by EVERY UI crate's tests (A10): an egui context with FS Pixel Sans, the
//! house style and a pa-text system installed, so no test depends on egui's default fonts (there
//! are none in 0.37 and an `egui_kittest` harness panics without one) or on the host's fonts.

use std::sync::Arc;

use egui::{Context, Ui, Vec2};
use egui_kittest::{Harness, HarnessBuilder};
use pa_text::{FontSet, TextSystem};

use crate::host::TextHost;
use crate::{FS_PIXEL_SANS, TEST_EMOJI_SUBSET, install_fonts, install_style};

/// A pa-text system on the bundled fonts only (no system fonts, so output is the same everywhere).
pub fn text_system() -> TextSystem {
    TextSystem::new(FontSet::bundled_only([
        Arc::<[u8]>::from(FS_PIXEL_SANS.to_vec().into_boxed_slice()),
        Arc::<[u8]>::from(TEST_EMOJI_SUBSET.to_vec().into_boxed_slice()),
    ]))
}

/// [`text_system`] with more bundled fonts (Hebrew, Arabic, ...) for tests of other scripts.
pub fn text_system_with(extra: impl IntoIterator<Item = Arc<[u8]>>) -> TextSystem {
    let mut fonts = vec![
        Arc::<[u8]>::from(FS_PIXEL_SANS.to_vec().into_boxed_slice()),
        Arc::<[u8]>::from(TEST_EMOJI_SUBSET.to_vec().into_boxed_slice()),
    ];
    fonts.extend(extra);
    TextSystem::new(FontSet::bundled_only(fonts))
}

/// Installs the fonts, style and text host into `ctx`.
pub fn setup(ctx: &Context) {
    install_fonts(ctx, FS_PIXEL_SANS);
    install_style(ctx);
    TextHost::install(ctx, text_system());
}

/// A context with the house fonts and style installed.
pub fn context() -> Context {
    let ctx = Context::default();
    setup(&ctx);
    ctx
}

/// A harness builder with the house setup and a size.
pub fn builder<S>(size: impl Into<Vec2>) -> HarnessBuilder<S> {
    HarnessBuilder::default()
        .with_size(size)
        .with_pixels_per_point(1.0)
        .with_context_setup(setup)
}

/// A headless harness (AccessKit queries, no GPU) running `add_contents` in a central panel.
pub fn harness<'a>(add_contents: impl FnMut(&mut Ui) + 'a) -> Harness<'a> {
    builder::<()>(Vec2::new(520.0, 360.0)).build_ui(add_contents)
}

/// A harness with state and a whole-context app (modals, docks).
pub fn harness_state<'a, S>(
    size: impl Into<Vec2>,
    state: S,
    app: impl FnMut(&mut Ui, &mut S) + 'a,
) -> Harness<'a, S> {
    builder(size).build_ui_state(app, state)
}

/// A harness whose frames are rendered with wgpu so `snapshot` can compare pixels (offscreen;
/// needs a GPU adapter).
pub fn snapshot_harness<'a>(
    size: impl Into<Vec2>,
    add_contents: impl FnMut(&mut Ui) + 'a,
) -> Harness<'a> {
    builder::<()>(size).wgpu().build_ui(add_contents)
}

// ---------------------------------------------------------------------------------- ui-compare
//
// Pictures of the native chrome for `native/scripts/ui-compare.sh`, which sets them beside
// pictures of the same surfaces in the original client. Each UI crate has an example `ui_shots`
// that draws its surfaces through [`picture`]; nothing here opens a window.

/// The window the reference pictures are taken in.
pub const PICTURE_WINDOW: (f32, f32) = (1600.0, 900.0);

/// Which part of the window a picture keeps.
#[derive(Debug, Clone, Copy)]
pub enum Cut {
    /// The whole window.
    Window,
    /// This rectangle.
    Rect(egui::Rect),
    /// A rectangle the size of the reference picture (`<out>/../electron/<name>.png`), its
    /// top-left corner at this point: a left popover hangs at (15, 74), the bar at (15, 12).
    LikeReferenceAt(f32, f32),
    /// The same, placed by its RIGHT edge: a right popover ends 15 px before the window's edge
    /// (pass 1585.0), a right docked window ends at it (1600.0).
    LikeReferenceRightAt(f32, f32),
}

/// The application's text system, for pictures: FS Pixel Sans, then the symbol and colour-emoji
/// fonts pa-app bundles (read from its source directory, so this is a development tool only), and
/// no system fonts, so a picture does not depend on the machine it is taken on.
pub fn picture_text_system() -> TextSystem {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../pa-app/assets/fonts");
    let mut fonts = vec![Arc::<[u8]>::from(FS_PIXEL_SANS.to_vec().into_boxed_slice())];
    for f in [
        "NotoSansSymbols-Text.ttf",
        "NotoSansSymbols2-Text.ttf",
        "NotoSansMath-Regular.ttf",
        "NotoColorEmoji.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(dir.join(f)) {
            fonts.push(Arc::from(bytes.into_boxed_slice()));
        }
    }
    TextSystem::new(FontSet::bundled_only(fonts))
}

/// Draws `ui` into an offscreen 1600x900 window at one pixel per point and writes
/// `<out>/<name>.png`, cut as `cut` says. `ui` runs a few times so that layouts which depend on
/// the previous frame settle.
pub fn picture(
    out: &std::path::Path,
    name: &str,
    cut: Cut,
    mut ui: impl FnMut(&Context),
) -> Result<(), String> {
    let mut h = HarnessBuilder::<()>::default()
        .with_size(PICTURE_WINDOW)
        .with_pixels_per_point(1.0)
        .with_context_setup(|ctx| {
            install_fonts(ctx, FS_PIXEL_SANS);
            install_style(ctx);
            TextHost::install(ctx, picture_text_system());
        })
        .wgpu()
        .build_ui(|u| ui(&u.ctx().clone()));
    for _ in 0..4 {
        h.run();
    }
    let img = h.render()?;
    let reference = || -> Result<(u32, u32), String> {
        let p = out.join("../electron").join(format!("{name}.png"));
        image::image_dimensions(&p)
            .map_err(|e| format!("no reference picture {}: {e}", p.display()))
    };
    let rect = match cut {
        Cut::Window => None,
        Cut::Rect(r) => Some((r.left(), r.top(), r.width(), r.height())),
        Cut::LikeReferenceAt(x, y) => {
            let (w, h) = reference()?;
            Some((x, y, w as f32, h as f32))
        }
        Cut::LikeReferenceRightAt(right, y) => {
            let (w, h) = reference()?;
            Some((right - w as f32, y, w as f32, h as f32))
        }
    };
    let img = match rect {
        None => img,
        Some((x, y, w, h)) => {
            let x = x.max(0.0) as u32;
            let y = y.max(0.0) as u32;
            let w = (w as u32).min(img.width().saturating_sub(x));
            let h = (h as u32).min(img.height().saturating_sub(y));
            image::imageops::crop_imm(&img, x, y, w, h).to_image()
        }
    };
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    img.save(out.join(format!("{name}.png")))
        .map_err(|e| e.to_string())
}

/// One shot of a `ui_shots` example: draws into the directory it is given, under the name it is
/// given.
pub type PictureFn<'a> = dyn FnMut(&std::path::Path, &str) -> Result<(), String> + 'a;

/// The command line every `ui_shots` example shares: `<out-dir> [shot ...]`. Runs each named shot
/// (all of them without names), prints `ok`/`FAIL` per shot, and exits non-zero if one failed.
#[allow(clippy::print_stdout, clippy::print_stderr)]
pub fn run_pictures(shots: &mut [(&str, &mut PictureFn<'_>)]) {
    let mut args = std::env::args().skip(1);
    let Some(out) = args.next() else {
        eprintln!("usage: ui_shots <out-dir> [shot ...]");
        std::process::exit(2);
    };
    let only: Vec<String> = args.collect();
    let out = std::path::PathBuf::from(out);
    let mut failed = false;
    for (name, f) in shots.iter_mut() {
        if !only.is_empty() && !only.iter().any(|o| o == name) {
            continue;
        }
        match f(&out, name) {
            Ok(()) => println!("ok   {name}"),
            Err(e) => {
                failed = true;
                eprintln!("FAIL {name}: {e}");
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}
