//! `user_text` (gate S4): a right-to-left fixture and colour emoji are painted as an egui mesh,
//! selected and copied as the LOGICAL string, and exposed to AccessKit as a label; links open
//! only http(s).

use std::sync::Arc;

use egui::{Event, Key, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, HarnessBuilder};
use pa_kit::testing::{setup, text_system_with};
use pa_kit::{KitIntent, RichText, TextHost, user_text};
use pa_text::SpanStyle;

const HEBREW: &[u8] = include_bytes!("fonts/NotoSansHebrew-Regular.ttf");
const ARABIC: &[u8] = include_bytes!("fonts/NotoSansArabic-Regular.ttf");

/// Hebrew, then English, then a thumbs-up and a dice.
const RTL: &str = "שלום עולם hello 🎲 👁";

struct S {
    text: RichText,
    out: Vec<KitIntent>,
}

fn builder() -> HarnessBuilder<S> {
    HarnessBuilder::default()
        .with_size(Vec2::new(420.0, 120.0))
        .with_pixels_per_point(1.0)
        .with_context_setup(|ctx| {
            setup(ctx);
            TextHost::install(
                ctx,
                text_system_with([
                    Arc::<[u8]>::from(HEBREW.to_vec().into_boxed_slice()),
                    Arc::<[u8]>::from(ARABIC.to_vec().into_boxed_slice()),
                ]),
            );
        })
}

fn harness(text: RichText) -> Harness<'static, S> {
    builder().build_ui_state(
        |ui, s: &mut S| {
            let t = s.text.clone();
            user_text(ui, &t, &mut s.out);
        },
        S {
            text,
            out: Vec::new(),
        },
    )
}

fn click(h: &Harness<'_, S>, p: Pos2) {
    h.hover_at(p);
    h.event(Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.event(Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
}

fn label_rect(h: &Harness<'_, S>, text: &str) -> egui::Rect {
    h.get_by(|n| n.value().as_deref() == Some(text) && n.role() == egui::Role::Label)
        .rect()
}

#[test]
fn rtl_text_is_one_accesskit_label_of_the_logical_string() {
    let mut h = harness(RichText::plain(RTL));
    h.run();
    // egui names a `Label` node by its VALUE.
    let label = h.get_by(|n| n.value().as_deref() == Some(RTL));
    assert_eq!(label.accesskit_node().value().as_deref(), Some(RTL));
    assert_eq!(label.accesskit_node().role(), egui::Role::Label);
}

#[test]
fn select_all_copies_the_logical_string() {
    let mut h = harness(RichText::plain(RTL));
    h.run();
    let r = label_rect(&h, RTL);
    click(&h, r.center());
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.event(Event::Copy);
    h.run();
    assert_eq!(
        h.state().out,
        vec![KitIntent::Copy(RTL.to_owned())],
        "copy is the logical string, not the visual order"
    );
}

#[test]
fn dragging_from_the_start_edge_of_an_rtl_paragraph_selects_a_logical_prefix() {
    let mut h = harness(RichText::plain(RTL));
    h.run();
    let r = label_rect(&h, RTL);
    // The paragraph is right-to-left: its logical start is at the RIGHT edge of the label.
    let start = Pos2::new(r.right() - 1.0, r.center().y);
    // Drag leftwards across the Hebrew word: what is covered is the start of the string.
    let end = Pos2::new(r.right() - 60.0, r.center().y);
    h.hover_at(start);
    h.drag_at(start);
    h.run();
    h.hover_at(end);
    h.run();
    h.drop_at(end);
    h.run();
    h.event(Event::Copy);
    h.run();
    let [KitIntent::Copy(t)] = h.state().out.as_slice() else {
        panic!("no copy: {:?}", h.state().out)
    };
    assert!(!t.is_empty());
    assert!(
        RTL.starts_with(t.as_str()),
        "{t:?} is not a prefix of {RTL:?}"
    );
    assert!(t.len() < RTL.len(), "a partial selection, got all of it");
}

#[test]
fn links_open_http_and_https_only() {
    let mut rich = RichText::plain("see ");
    rich.push(
        "the site",
        SpanStyle {
            link: Some("https://example.org/a".into()),
            ..SpanStyle::default()
        },
    );
    rich.push(" and ", SpanStyle::default());
    rich.push(
        "this",
        SpanStyle {
            link: Some("javascript:alert(1)".into()),
            ..SpanStyle::default()
        },
    );
    let mut h = harness(rich);
    h.run();
    let r = label_rect(&h, "see the site and this");
    // The first link is about a third of the way along, the second near the end.
    click(&h, Pos2::new(r.left() + r.width() * 0.3, r.center().y));
    h.run();
    assert_eq!(
        h.state().out,
        vec![KitIntent::OpenLink("https://example.org/a".into())]
    );
    h.state_mut().out.clear();
    click(&h, Pos2::new(r.right() - 4.0, r.center().y));
    h.run();
    assert!(
        h.state().out.is_empty(),
        "a javascript: link must not be opened"
    );
}

#[test]
fn the_glyph_atlas_pages_stay_bounded() {
    let mut h = harness(RichText::plain(RTL));
    h.run();
    let host = h
        .ctx
        .data(|d| d.get_temp::<TextHost>(egui::Id::unique("pa-kit/text-host")));
    let pages = host.map_or(0, |h| h.page_count());
    assert!((1..=4).contains(&pages), "pages: {pages}");
}
