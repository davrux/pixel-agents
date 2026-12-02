//! The world text rasterisers against committed reference images, and the geometry rules of
//! `client/src/render/markerIcons.ts` that do not depend on a glyph's pixels.
#![allow(clippy::chunks_exact_to_as_chunks, clippy::print_stderr)]

mod common;

use pa_text::*;

fn marker(
    sys: &mut TextSystem,
    text: &str,
    size_world: f32,
    res: f32,
    color: [u8; 4],
) -> LabelImage {
    rasterize_marker(
        sys,
        text,
        &MarkerStyle {
            size_px: size_world * res,
            color,
        },
    )
}

#[test]
fn marker_box_follows_the_typescript_formula() {
    let mut sys = common::system();
    for (text, size, res) in [
        ("☕", 7.5, 1.0),
        ("☕", 7.5, 2.0),
        ("💧", 7.5, 3.0),
        ("💤 afk", 6.0, 2.0),
        ("🏆", 6.5, 4.0),
    ] {
        let img = marker(&mut sys, text, size, res, MARKER_COLOR);
        let px = size * res;
        let pad = (px * 0.16).ceil() as u32;
        assert_eq!(
            img.height,
            px.ceil() as u32 + 2 * pad,
            "{text} at {res}: height"
        );
        assert!(img.width > 2 * pad, "{text}: width {}", img.width);
        assert_eq!(img.pixels.len(), (img.width * img.height * 4) as usize);
        // Something was drawn.
        assert!(img.pixels.chunks_exact(4).any(|p| p[3] > 200));
    }
}

#[test]
fn marker_halo_is_darker_than_the_fill_and_text_is_centred() {
    let mut sys = common::system();
    let img = marker(&mut sys, "💤 afk", 6.0, 4.0, [0xff, 0xd9, 0x8a, 255]);
    let (w, h) = (img.width as usize, img.height as usize);
    // Fill colour present, and dark halo pixels (translucent black) around it.
    let fill = img
        .pixels
        .chunks_exact(4)
        .filter(|p| p[3] > 250 && p[0] > 200 && p[1] > 170 && p[2] < 160)
        .count();
    let halo = img
        .pixels
        .chunks_exact(4)
        .filter(|p| p[3] > 30 && p[3] < 255 && p[0] < 20 && p[1] < 20 && p[2] < 20)
        .count();
    assert!(fill > 20, "fill pixels {fill}");
    assert!(halo > 20, "halo pixels {halo}");
    // Ink bounding box is centred within a couple of pixels.
    let (mut x0, mut x1, mut y0, mut y1) = (w, 0usize, h, 0usize);
    for y in 0..h {
        for x in 0..w {
            if img.pixels[(y * w + x) * 4 + 3] > 128 {
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
    }
    let (cx, cy) = ((x0 + x1) as f32 / 2.0, (y0 + y1) as f32 / 2.0);
    assert!((cx - w as f32 / 2.0).abs() <= 3.0, "centre x {cx} of {w}");
    assert!(
        (cy - h as f32 / 2.0).abs() <= (h as f32 * 0.2),
        "centre y {cy} of {h}"
    );
}

#[test]
fn marker_reference_images() {
    let mut sys = common::system();
    // The five glyphs of render.md 3.11 at the zoom bucket 3 (res = ceil(zoom)).
    let cases: [(&str, &str, f32, [u8; 4]); 5] = [
        ("marker-coffee", "☕", 7.5, MARKER_COLOR),
        ("marker-drink", "💧", 7.5, MARKER_COLOR),
        ("marker-afk", "💤 afk", 6.0, [0xff, 0xd9, 0x8a, 255]),
        ("marker-win", "🏆", 6.5, MARKER_COLOR),
        ("marker-lose", "💫", 6.5, MARKER_COLOR),
    ];
    for (name, text, size, color) in cases {
        let img = marker(&mut sys, text, size, 3.0, color);
        common::assert_ref(name, &img);
    }
}

#[test]
fn map_label_reference_images() {
    let mut sys = common::system();
    let img = rasterize_label(
        &mut sys,
        "Meeting room",
        LabelStyle {
            size: 16.0,
            color: [0xf1, 0xef, 0xec, 255],
            stroke: Some([0, 0, 0, 255]),
            max_width: None,
            family: LabelFamily::Pixel,
        },
    );
    common::assert_ref("label-stroke", &img);
    let wrapped = rasterize_label(
        &mut sys,
        "Conference\nשלום עולם ☕",
        LabelStyle {
            size: 12.0,
            color: [0xe7, 0xda, 0x00, 255],
            stroke: Some([0, 0, 0, 255]),
            max_width: Some(70.0),
            family: LabelFamily::Pixel,
        },
    );
    common::assert_ref("label-wrapped-rtl-emoji", &wrapped);
    let plain = rasterize_label(
        &mut sys,
        "plain",
        LabelStyle {
            size: 16.0,
            color: [0, 0, 0, 255],
            stroke: None,
            max_width: None,
            family: LabelFamily::Pixel,
        },
    );
    common::assert_ref("label-plain", &plain);
}

#[test]
fn label_stroke_pads_the_image_and_surrounds_the_glyph() {
    let mut sys = common::system();
    let style = |stroke| LabelStyle {
        size: 16.0,
        color: [255, 255, 255, 255],
        stroke,
        max_width: None,
        family: LabelFamily::Pixel,
    };
    let plain = rasterize_label(&mut sys, "Hi", style(None));
    let ringed = rasterize_label(&mut sys, "Hi", style(Some([0, 0, 0, 255])));
    assert_eq!(
        (ringed.width, ringed.height),
        (plain.width + 2, plain.height + 2)
    );
    // The ring adds opaque dark pixels the plain label does not have.
    let dark = |i: &LabelImage| {
        i.pixels
            .chunks_exact(4)
            .filter(|p| p[3] > 100 && p[0] < 40)
            .count()
    };
    assert_eq!(dark(&plain), 0);
    assert!(dark(&ringed) > 10);
    // Wrapping at max_width gives more, narrower lines.
    let long = LabelStyle {
        max_width: Some(40.0),
        ..style(None)
    };
    let wrapped = rasterize_label(&mut sys, "Hello wonderful world", long);
    let flat = rasterize_label(&mut sys, "Hello wonderful world", style(None));
    assert!(wrapped.height > flat.height && wrapped.width < flat.width);
}

fn family_label(sys: &mut TextSystem, text: &str, family: LabelFamily) -> LabelImage {
    rasterize_label(
        sys,
        text,
        LabelStyle {
            size: 16.0,
            color: [255, 255, 255, 255],
            stroke: None,
            max_width: None,
            family,
        },
    )
}

#[test]
fn label_family_is_the_closed_set_of_text_label_font_choices() {
    // The four values of TEXT_LABEL_FONT_CHOICES (shared/src/protocol.ts), spelled as the server
    // stores them.
    for (css, want) in [
        ("'FS Pixel Sans', monospace", LabelFamily::Pixel),
        ("monospace", LabelFamily::Monospace),
        ("sans-serif", LabelFamily::SansSerif),
        ("serif", LabelFamily::Serif),
    ] {
        assert_eq!(LabelFamily::from_css(css), want, "{css}");
        assert_eq!(want.css(), css, "{css} round trip");
    }
    // Anything outside the set is the default, as the server's sanitiser makes of it.
    for other in [
        "",
        "Comic Sans MS",
        "cursive",
        "fantasy",
        "monospace, serif",
        "url(x)",
    ] {
        assert_eq!(
            LabelFamily::from_css(other),
            LabelFamily::Pixel,
            "{other:?}"
        );
    }
    assert_eq!(LabelFamily::from_css("  Serif "), LabelFamily::Serif);
    assert_eq!(
        LabelFamily::from_css("\"FS Pixel Sans\", monospace"),
        LabelFamily::Pixel
    );
    assert_eq!(LabelFamily::default(), LabelFamily::Pixel);
    assert_eq!(LabelFamily::ALL.len(), 4);
}

#[test]
fn a_monospace_label_uses_the_monospace_font() {
    let mut sys = common::system();
    let pixel = family_label(&mut sys, "Hello iiii WWWW", LabelFamily::Pixel);
    let mono = family_label(&mut sys, "Hello iiii WWWW", LabelFamily::Monospace);
    assert_ne!(pixel.pixels, mono.pixels, "same picture in two families");
    // Equal advance for every glyph: four narrow and four wide letters take the same width.
    let narrow = family_label(&mut sys, "iiiiiiii", LabelFamily::Monospace);
    let wide = family_label(&mut sys, "WWWWWWWW", LabelFamily::Monospace);
    assert!(
        narrow.width.abs_diff(wide.width) <= 1,
        "monospace: {} vs {}",
        narrow.width,
        wide.width
    );
    let p_narrow = family_label(&mut sys, "iiiiiiii", LabelFamily::Pixel);
    let p_wide = family_label(&mut sys, "WWWWWWWW", LabelFamily::Pixel);
    assert!(
        p_narrow.width + 8 < p_wide.width,
        "the pixel font is proportional: {} vs {}",
        p_narrow.width,
        p_wide.width
    );
}

#[test]
fn generic_families_without_system_fonts_fall_back_to_the_bundle() {
    // Nothing bundled is a sans-serif or a serif face, and no system font is allowed: those
    // labels are drawn in the bundled text font rather than not at all.
    let mut sys = common::system();
    let pixel = family_label(&mut sys, "Hello", LabelFamily::Pixel);
    for f in [LabelFamily::SansSerif, LabelFamily::Serif] {
        let img = family_label(&mut sys, "Hello", f);
        assert_eq!(img, pixel, "{f:?}");
    }
}

#[test]
fn generic_families_resolve_through_the_system_collection_when_allowed() {
    let mut sys = TextSystem::new(FontSet {
        bundled: vec![common::font("FSPixelSansUnicode-Regular.ttf")],
        system_fallback: true,
        ..Default::default()
    });
    if !sys.has_system_fonts() {
        eprintln!("no system fonts on this machine: generic families fall back to the bundle");
        return;
    }
    let pixel = family_label(&mut sys, "Hello world", LabelFamily::Pixel);
    for f in [
        LabelFamily::Monospace,
        LabelFamily::SansSerif,
        LabelFamily::Serif,
    ] {
        let img = family_label(&mut sys, "Hello world", f);
        assert!(
            img.pixels.chunks_exact(4).any(|p| p[3] > 200),
            "{f:?}: drawn"
        );
        assert_ne!(img.pixels, pixel.pixels, "{f:?} is not the pixel font");
    }
}
