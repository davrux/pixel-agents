//! Hit testing, colour glyphs, spans, atlas and selection.
#![allow(clippy::chunks_exact_to_as_chunks, clippy::print_stderr)]

mod common;

use pa_text::*;

fn params(size: f32) -> TextParams {
    TextParams {
        size,
        line_height: 0.0,
        color: [240, 239, 236, 255],
    }
}

fn lay(sys: &mut TextSystem, s: &str, width: Option<f32>) -> Layout {
    sys.layout(&RichText::plain(s), params(16.0), width, Align::Start)
}

/// Every caret position: put the point at the middle of the caret rectangle, hit-test it, and the
/// same byte offset must come back.
fn assert_round_trip(l: &Layout, what: &str) {
    for &b in &l.boundaries() {
        for trailing in [false, true] {
            let c = Cursor { byte: b, trailing };
            let r = l.caret_rect(c, 1.0);
            let (x, y) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
            let h = l.hit(x, y);
            // At a soft wrap or a change of direction two carets share a place on screen; the one
            // that comes back must be at the same spot.
            let hr = l.caret_rect(h, 1.0);
            assert!(
                (hr[0] - r[0]).abs() < 0.51 && (hr[1] - r[1]).abs() < 0.51,
                "{what}: caret {b}/{trailing} at {r:?} hit {h:?} at {hr:?}"
            );
        }
    }
}

#[test]
fn hit_testing_round_trips_at_every_boundary() {
    let mut sys = common::system();
    for (what, s, w) in [
        ("ltr", "Hello world", None),
        ("rtl", "שלום עולם", None),
        ("arabic", "مرحبا بالعالم", None),
        ("mixed", "abc שלום def 123 مرحبا", None),
        (
            "wrapped",
            "The quick brown fox jumps over the lazy dog",
            Some(90.0),
        ),
        (
            "wrapped rtl",
            "זהו משפט ארוך בעברית שצריך להישבר לכמה שורות",
            Some(90.0),
        ),
        ("emoji", "a ☕ b 👨‍👩‍👧 🇩🇪", None),
        ("newlines", "ab\nשלום\n\ncd", Some(100.0)),
    ] {
        let l = lay(&mut sys, s, w);
        assert_round_trip(&l, what);
    }
}

#[test]
fn hit_testing_is_exact_in_single_direction_text() {
    let mut sys = common::system();
    for s in ["Hello world", "שלום עולם", "مرحبا بالعالم"] {
        let l = lay(&mut sys, s, None);
        for &b in &l.boundaries() {
            let c = l.cursor_at(b);
            let r = l.caret_rect(c, 1.0);
            let h = l.hit((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
            assert_eq!(h.byte, b, "{s:?}: boundary {b}");
        }
    }
}

#[test]
fn hit_testing_follows_the_scale() {
    let mut sys = common::system();
    let rt = RichText::plain("Hello world");
    let l2 = sys.layout_scaled(&rt, params(16.0), None, Align::Start, 2.0);
    let l1 = sys.layout(&rt, params(16.0), None, Align::Start);
    // Logical geometry agrees (to the rounding of physical glyph advances).
    assert!(
        (l1.size().0 - l2.size().0).abs() <= 1.0,
        "{:?} vs {:?}",
        l1.size(),
        l2.size()
    );
    let b = l2.boundaries();
    for &i in &b {
        let r = l2.caret_rect(l2.cursor_at(i), 1.0);
        assert_eq!(l2.hit((r[0] + r[2]) / 2.0, r[1] + 1.0).byte, i);
    }
}

#[test]
fn colour_emoji_are_colour_bitmaps() {
    let mut sys = common::system();
    let l = lay(&mut sys, "💧", None);
    assert_eq!(l.quads().len(), 1);
    let q = l.quads()[0];
    assert!(q.is_color);
    assert_eq!(q.color, [255; 4], "a colour glyph is not tinted");
    // The pixels really are colour: some pixel whose channels differ a lot.
    let size = sys.atlas().page_size();
    let px = sys.atlas().page_pixels(q.page).unwrap();
    let mut colourful = 0;
    for y in q.uv[1] as u32..q.uv[3] as u32 {
        for x in q.uv[0] as u32..q.uv[2] as u32 {
            let i = ((y * size + x) * 4) as usize;
            let (r, g, b, a) = (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32, px[i + 3]);
            assert!(
                r <= a as i32 && g <= a as i32 && b <= a as i32,
                "premultiplied"
            );
            if a > 200 && (b - r) > 60 {
                colourful += 1;
            }
        }
    }
    assert!(colourful > 20, "only {colourful} coloured pixels");
}

#[test]
fn zwj_sequences_and_flags_are_one_glyph() {
    let mut sys = common::system();
    for (what, s) in [
        ("family", "👨‍👩‍👧"),
        ("flag", "🇩🇪"),
        ("skin tone", "👍🏽"),
        ("keycap", "1️⃣"),
        ("pirate flag", "🏴‍☠️"),
    ] {
        let l = lay(&mut sys, s, None);
        assert_eq!(l.quads().len(), 1, "{what}: one glyph, got {:?}", l.quads());
        assert!(l.quads()[0].is_color, "{what}");
        // One caret stop for the whole sequence: boundaries are the start and the end.
        assert_eq!(l.boundaries(), vec![0, s.len()], "{what}: one cluster");
    }
    // Two separate emoji are two glyphs.
    assert_eq!(lay(&mut sys, "☕💧", None).quads().len(), 2);
}

#[test]
fn spans_style_decorations_and_links() {
    let mut sys = common::system();
    let mut rt = RichText::default();
    rt.push("plain ", SpanStyle::default());
    rt.push(
        "bold",
        SpanStyle {
            bold: true,
            ..Default::default()
        },
    );
    rt.push(" ", SpanStyle::default());
    rt.push(
        "gone",
        SpanStyle {
            strike: true,
            ..Default::default()
        },
    );
    rt.push(" ", SpanStyle::default());
    rt.push(
        "here",
        SpanStyle {
            link: Some("https://example.com/a".into()),
            ..Default::default()
        },
    );
    rt.push(" ", SpanStyle::default());
    rt.push(
        "@eric",
        SpanStyle {
            mention: Some("@eric:uponu.com".into()),
            ..Default::default()
        },
    );
    rt.push(" ", SpanStyle::default());
    rt.push(
        "red",
        SpanStyle {
            color: Some([255, 0, 0, 255]),
            ..Default::default()
        },
    );
    rt.push(" ", SpanStyle::default());
    rt.push(
        "x()",
        SpanStyle {
            code: true,
            ..Default::default()
        },
    );
    let l = sys.layout(&rt, params(16.0), None, Align::Start);
    assert_eq!(l.text(), rt.text());

    let kinds = |k: DecorationKind| l.decorations().iter().filter(|d| d.kind == k).count();
    assert_eq!(kinds(DecorationKind::Strike), 1);
    assert_eq!(kinds(DecorationKind::Underline), 1);
    assert_eq!(kinds(DecorationKind::Background), 2, "code and mention");
    assert_eq!(
        l.decorations()[0].kind,
        DecorationKind::Background,
        "backgrounds come first"
    );

    let links = l.links();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].target, "https://example.com/a");
    let r = links[0].rects[0];
    assert_eq!(
        l.link_at((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0),
        Some("https://example.com/a")
    );
    assert_eq!(l.link_at(1.0, 1.0), None);
    assert_eq!(l.mentions()[0].target, "@eric:uponu.com");

    // The colour reaches the quads: link default, explicit red, and the plain default.
    let colours: Vec<[u8; 4]> = l.quads().iter().map(|q| q.color).collect();
    assert!(colours.contains(&LINK_COLOR));
    assert!(colours.contains(&[255, 0, 0, 255]));
    assert!(colours.contains(&[240, 239, 236, 255]));

    // Bold is synthesised from the one regular face: wider ink than the same word plain.
    let mut ink = |s: &str, bold: bool| {
        let mut r = RichText::default();
        r.push(
            s,
            SpanStyle {
                bold,
                ..Default::default()
            },
        );
        let l = sys.layout(&r, params(16.0), None, Align::Start);
        l.quads()
            .iter()
            .map(|q| (q.uv[2] - q.uv[0]) as u32)
            .sum::<u32>()
    };
    assert!(ink("Hamburg", true) > ink("Hamburg", false));
    // Code uses the monospace face: every letter takes the same advance.
    let mut r = RichText::default();
    r.push(
        "iiiiWWWW",
        SpanStyle {
            code: true,
            ..Default::default()
        },
    );
    let c = sys.layout(&r, params(16.0), None, Align::Start);
    let adv = c.caret_rect(c.cursor_at(1), 1.0)[0] - c.caret_rect(c.cursor_at(0), 1.0)[0];
    let adv2 = c.caret_rect(c.cursor_at(8), 1.0)[0] - c.caret_rect(c.cursor_at(7), 1.0)[0];
    assert!(
        (adv - adv2).abs() < 0.01 && adv > 5.0,
        "monospace: {adv} vs {adv2}"
    );
}

#[test]
fn alignment_and_line_height() {
    let mut sys = common::system();
    let rt = RichText::plain("Hello");
    let start = sys.layout(&rt, params(16.0), Some(200.0), Align::Start);
    let centre = sys.layout(&rt, params(16.0), Some(200.0), Align::Center);
    let end = sys.layout(&rt, params(16.0), Some(200.0), Align::End);
    let x0 = |l: &Layout| l.selection_rects(0..5)[0][0];
    assert_eq!(x0(&start), 0.0);
    assert!((x0(&centre) - (200.0 - start.size().0) / 2.0).abs() <= 1.0);
    assert!((x0(&end) - (200.0 - start.size().0)).abs() <= 1.0);
    // In a right-to-left paragraph "start" is the right edge.
    let he = sys.layout(
        &RichText::plain("שלום"),
        params(16.0),
        Some(200.0),
        Align::Start,
    );
    assert!(he.selection_rects(0..8)[0][2] > 199.0);
    // An explicit line height is honoured.
    let tall = sys.layout(
        &RichText::plain("a\nb"),
        TextParams {
            size: 16.0,
            line_height: 30.0,
            color: [255; 4],
        },
        None,
        Align::Start,
    );
    assert_eq!(tall.size().1, 60.0);
}

#[test]
fn selection_across_three_blocks_copies_logical_text() {
    let mut sys = common::system();
    let blocks = ["hello world", "שלום עולם", "last line here"];
    let layouts: Vec<Layout> = blocks
        .iter()
        .map(|b| lay(&mut sys, b, Some(70.0)))
        .collect();
    // Drag from inside block 0 to inside block 2, by points.
    let start = layouts[0].hit(30.0, 4.0);
    let end = layouts[2].hit(20.0, 4.0);
    let mut sel = BlockSelection::default();
    sel.begin(0, start.byte);
    sel.extend(2, end.byte);
    let copied = sel.copy_text(&blocks);
    let lines: Vec<&str> = copied.split('\n').collect();
    assert_eq!(lines.len(), 3);
    assert!(blocks[0].ends_with(lines[0]), "{copied:?}");
    assert_eq!(lines[1], "שלום עולם");
    assert!(blocks[2].starts_with(lines[2]), "{copied:?}");
    // Rects exist for every selected block, none outside.
    for (i, l) in layouts.iter().enumerate() {
        let r = sel.range_in(i, blocks[i].len());
        assert!(r.is_some());
        assert!(!l.selection_rects(r.unwrap()).is_empty());
    }
    // Backwards gives the same text.
    let mut back = BlockSelection::default();
    back.begin(2, end.byte);
    back.extend(0, start.byte);
    assert_eq!(back.copy_text(&blocks), copied);
}

#[test]
fn dirty_rects_cover_every_quad_and_are_taken_once() {
    let mut sys = common::system();
    let l = lay(&mut sys, "Hello שלום ☕", None);
    let dirty = sys.atlas().take_dirty();
    assert!(!dirty.is_empty());
    for q in l.quads() {
        let d = dirty
            .iter()
            .find(|d| d.page == q.page)
            .expect("page uploaded");
        let [x, y, w, h] = d.rect;
        assert!(
            q.uv[0] as u32 >= x && q.uv[2] as u32 <= x + w,
            "quad inside the dirty rect"
        );
        assert!(q.uv[1] as u32 >= y && q.uv[3] as u32 <= y + h);
        assert_eq!(d.rgba.len(), (w * h * 4) as usize);
    }
    assert!(sys.atlas().take_dirty().is_empty());
    // Laying out the same text again reuses the cache: nothing new to upload.
    let _ = lay(&mut sys, "Hello שלום ☕", None);
    assert!(sys.atlas().take_dirty().is_empty());
}

#[test]
fn a_full_atlas_is_cleared_and_stale_layouts_refresh() {
    let mut sys = common::system();
    let first = lay(&mut sys, "Hello", None);
    assert!(!sys.is_stale(&first));
    // Large distinct glyphs until the four pages overflow.
    let mut text = String::new();
    let mut n = 0;
    let big = TextParams {
        size: 220.0,
        line_height: 0.0,
        color: [255; 4],
    };
    let mut kept: Option<Layout> = None;
    for cp in 0x21u32..0x2000 {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        text.push(c);
        n += 1;
        if n == 8 {
            kept = Some(sys.layout(&RichText::plain(text.clone()), big, None, Align::Start));
            text.clear();
            n = 0;
            if sys.atlas().generation() > 0 {
                break;
            }
        }
    }
    assert!(sys.atlas().generation() > 0, "never filled the atlas");
    assert!(sys.atlas().page_count() <= MAX_PAGES);
    assert!(sys.atlas().bytes() <= MAX_PAGES * (PAGE_SIZE * PAGE_SIZE * 4) as usize);
    // The layout made after the clear is current; the first one is not.
    assert!(!sys.is_stale(kept.as_ref().unwrap()));
    assert!(sys.is_stale(&first));
    let mut first = first;
    sys.refresh(&mut first);
    assert!(!sys.is_stale(&first));
    assert_eq!(first.quads().len(), 5);
    // Its pixels are really there again: a pixel of the 'H' is covered.
    let q = first.quads()[0];
    let size = sys.atlas().page_size();
    let px = sys.atlas().page_pixels(q.page).unwrap();
    let any = (q.uv[1] as u32..q.uv[3] as u32).any(|y| {
        (q.uv[0] as u32..q.uv[2] as u32).any(|x| px[((y * size + x) * 4 + 3) as usize] > 0)
    });
    assert!(any);
}

#[test]
fn a_system_with_no_fonts_does_not_fail() {
    let mut sys = TextSystem::new(FontSet::default());
    let l = lay(&mut sys, "Hello שלום ☕", Some(50.0));
    // Nothing to draw with, but the paragraph still has a direction, text and a size.
    assert_eq!(l.text(), "Hello שלום ☕");
    assert!(l.quads().is_empty());
    let img = rasterize_label(
        &mut sys,
        "Hi",
        LabelStyle {
            size: 12.0,
            color: [255; 4],
            stroke: Some([0, 0, 0, 255]),
            max_width: None,
            family: LabelFamily::Pixel,
        },
    );
    assert!(img.width >= 1 && img.pixels.len() == (img.width * img.height * 4) as usize);
}

#[test]
fn bundled_fonts_alone_leave_unknown_scripts_empty_and_system_fallback_fills_them() {
    let mut off = common::system();
    // Thai is not in any bundled font here; with system fonts off there is nothing to draw it with.
    let l = lay(&mut off, "สวัสดี", None);
    let drawn_off = l.quads().len();
    let cjk = std::path::Path::new("/usr/share/fonts/noto-cjk").exists();
    let thai = std::fs::read_dir("/usr/share/fonts/noto")
        .map(|d| {
            d.flatten()
                .any(|e| e.file_name().to_string_lossy().contains("NotoSansThai"))
        })
        .unwrap_or(false);
    if !(cjk || thai) {
        eprintln!("no system CJK or Thai font on this machine: the fallback half is skipped");
        return;
    }
    let mut on = TextSystem::new(FontSet {
        bundled: vec![common::font("FSPixelSansUnicode-Regular.ttf")],
        system_fallback: true,
        ..Default::default()
    });
    let drawn_on = lay(&mut on, "สวัสดี 你好", None).quads().len();
    assert!(
        drawn_on > drawn_off,
        "system fallback drew {drawn_on}, bundled only {drawn_off}"
    );
}

/// A system font never replaces a bundled one for a script the bundle covers: with the same
/// bundled fonts, turning system fallback on changes nothing drawn for text they all cover (the
/// shipped set is FS Pixel Sans plus the emoji font; this one adds Hebrew, Arabic and a monospace
/// so the other scripts are covered too).
#[test]
fn bundled_fonts_win_over_system_fonts() {
    let bundle = || {
        vec![
            common::font("FSPixelSansUnicode-Regular.ttf"),
            common::font("NotoSansHebrew-Regular.ttf"),
            common::font("NotoSansArabic-Regular.ttf"),
            common::font("NotoSansMono-Regular.ttf"),
            common::font("NotoColorEmoji.ttf"),
        ]
    };
    let mut off = TextSystem::new(FontSet {
        bundled: bundle(),
        system_fallback: false,
        ..Default::default()
    });
    let mut on = TextSystem::new(FontSet {
        bundled: bundle(),
        system_fallback: true,
        ..Default::default()
    });
    if !on.has_system_fonts() {
        eprintln!("no system fonts on this machine: the precedence half is vacuous here");
    }
    let mut code = RichText::default();
    code.push("run ", SpanStyle::default());
    code.push(
        "fn main() { 42 }",
        SpanStyle {
            code: true,
            ..Default::default()
        },
    );
    let mut cases: Vec<(&str, RichText)> = vec![
        (
            "latin",
            RichText::plain("The quick brown fox, 0123456789 (café)"),
        ),
        ("hebrew", RichText::plain("שלום עולם")),
        ("arabic", RichText::plain("مرحبا بالعالم")),
        ("mixed", RichText::plain("abc שלום 123 مرحبا def")),
        ("emoji", RichText::plain("☕ 💧 👨‍👩‍👧 🇩🇪")),
        ("punctuation", RichText::plain("a—b…c “quoted” «x» 5×3 ≠ 7")),
    ];
    cases.push(("code span", code));
    for (what, rt) in cases {
        let a = off.layout(&rt, params(16.0), Some(300.0), Align::Start);
        let b = on.layout(&rt, params(16.0), Some(300.0), Align::Start);
        assert_eq!(a.size(), b.size(), "{what}: size");
        assert_eq!(a.quads().len(), b.quads().len(), "{what}: glyph count");
        let img_a = common::paint(&mut off, &a, 320, 60, [0, 0, 0, 255], 1.0);
        let img_b = common::paint(&mut on, &b, 320, 60, [0, 0, 0, 255], 1.0);
        assert_eq!(
            img_a, img_b,
            "{what}: a system font changed what a bundled one draws"
        );
    }
}

/// The shipped set has no Hebrew: with system fonts allowed a Hebrew string is drawn from the
/// system and without them it is not drawn at all (and is never a crash).
#[test]
fn a_script_the_bundle_lacks_comes_from_the_system() {
    let shipped = || {
        vec![
            common::font("FSPixelSansUnicode-Regular.ttf"),
            common::font("NotoColorEmoji.ttf"),
        ]
    };
    let mut off = TextSystem::new(FontSet::bundled_only(shipped()));
    let mut on = TextSystem::new(FontSet {
        bundled: shipped(),
        system_fallback: true,
        ..Default::default()
    });
    let word = RichText::plain("שלום");
    let without = off.layout(&word, params(16.0), None, Align::Start);
    let with = on.layout(&word, params(16.0), None, Align::Start);
    if !on.has_system_fonts() {
        eprintln!("no system fonts on this machine: skipped");
        return;
    }
    // Whatever FS Pixel Sans Unicode itself covers, the system adds at least as much.
    assert!(with.quads().len() >= without.quads().len());
    assert_eq!(with.boundaries().len(), 5, "four letters, four clusters");
}

/// Underline and strike sit where Chromium puts them (`text-decoration` with everything `auto`),
/// not where the font says: FS Pixel Sans declares its underline ABOVE the baseline, which drew
/// the line through the feet of the letters, so a link read as struck through.
///
/// The rows are measured in headless Chromium with this font file: `<span>HHHHHH</span>` at each
/// size, at device scale 1 and 2. Per row: CSS size, the underline's first row below the feet of
/// the letters, the line's thickness, and how far above the feet the strike starts, all in CSS px
/// (at 2x Chromium draws exactly twice these).
#[test]
fn underline_and_strike_sit_where_chromium_puts_them() {
    const CHROMIUM: &[(f32, f32, f32, f32)] = &[
        (10.0, 1.0, 1.0, 3.0),
        (12.0, 1.0, 1.0, 4.0),
        (12.8, 1.0, 1.0, 4.0),
        (14.0, 1.0, 1.0, 4.0),
        (15.2, 1.0, 1.0, 5.0),
        (16.0, 1.0, 1.0, 5.0),
        (18.0, 1.0, 1.0, 6.0),
        (20.0, 1.0, 2.0, 6.0),
        (24.0, 2.0, 2.0, 8.0),
        (30.4, 2.0, 3.0, 10.0),
        (32.0, 2.0, 3.0, 10.0),
    ];
    let mut sys = common::system();
    for scale in [1.0_f32, 2.0] {
        for &(size, gap, thick, strike_up) in CHROMIUM {
            let mut rt = RichText::default();
            rt.push(
                "HHHHHH",
                SpanStyle {
                    link: Some("https://example.com/".into()),
                    strike: true,
                    ..Default::default()
                },
            );
            let l = sys.layout_scaled(&rt, params(size), None, Align::Start, scale);
            // The feet of the letters: an H has no descender, so its quad ends on the baseline.
            let feet = l.quads().iter().map(|q| q.pos[3]).fold(f32::MIN, f32::max);
            let line = |k: DecorationKind| {
                let d: Vec<_> = l.decorations().iter().filter(|d| d.kind == k).collect();
                assert_eq!(d.len(), 1, "{size} px at {scale}x: one {k:?}");
                d[0].rect
            };
            let what = format!("{size} px at {scale}x");
            let u = line(DecorationKind::Underline);
            assert_eq!(u[1] - feet, gap, "{what}: underline below the feet");
            assert_eq!(u[3] - u[1], thick, "{what}: underline thickness");
            let st = line(DecorationKind::Strike);
            assert_eq!(feet - st[1], strike_up, "{what}: strike above the feet");
            assert_eq!(st[3] - st[1], thick, "{what}: strike thickness");
        }
    }
}
