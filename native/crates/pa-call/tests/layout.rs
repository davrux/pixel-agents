//! Grid geometry (CONFERENCE-102), the nested layouts (CONFERENCE-101, 103, 104) and the share link
//! (CONFERENCE-24, HTTP-40).

use egui_kittest::kittest::Queryable;
use pa_call::{
    CallController, CallView, CallWindow, Intent, Layout, cap_chat, contain_rect, cover_uv,
    grid_cell, grid_columns, grid_layout, grid_tile_width, share_link,
};
use pa_conference::{CallEvent, Tile as CTile, VideoSlot};
use pa_kit::testing::harness_state;
use pa_wire::ServerMsg;
use serde_json::json;

/// The formula of `layoutGrid` written out again, independent of the implementation.
fn reference(n: usize, w: f32, h: f32) -> (usize, f32) {
    let (w, h) = (w - 16.0, h - 16.0);
    let mut best = (1, 0.0f32);
    for cols in 1..=n {
        let rows = n.div_ceil(cols);
        let tw = ((w - 8.0 * (cols as f32 - 1.0)) / cols as f32)
            .min((h - 8.0 * (rows as f32 - 1.0)) / rows as f32 * (16.0 / 9.0));
        if tw > best.1 {
            best = (cols, tw);
        }
    }
    (best.0, 120f32.max(best.1.floor()))
}

#[test]
fn grid_hand_computed_cases() {
    // Stage 1280x720: client size minus 16 is 1264x704.
    assert_eq!(grid_layout(5, 1280.0, 720.0), Some((3, 416.0)));
    assert_eq!(grid_layout(2, 1280.0, 720.0), Some((2, 628.0)));
    // One tile is height-bound: 704 * 16/9 = 1251.55 -> but width 1264 is wider, so 1251.
    assert_eq!(grid_layout(1, 1280.0, 720.0), Some((1, 1251.0)));
    // The minimum tile width wins on a tiny stage.
    assert_eq!(grid_tile_width(4, 100.0, 100.0), 120.0);
    assert_eq!(grid_columns(3, 1280.0, 720.0), 2);
    // Nothing to lay out.
    assert_eq!(grid_layout(0, 1280.0, 720.0), None);
    assert_eq!(grid_layout(3, 10.0, 10.0), None);
    assert_eq!(grid_columns(0, 1280.0, 720.0), 1);
}

#[test]
fn grid_matches_the_reference_formula_everywhere() {
    for &(w, h) in &[
        (1280.0, 720.0),
        (2560.0, 1440.0),
        (800.0, 600.0),
        (390.0, 700.0),
        (1920.0, 300.0),
    ] {
        for n in 1..=24 {
            let got = grid_layout(n, w, h).unwrap();
            assert_eq!(got, reference(n, w, h), "n={n} {w}x{h}");
        }
    }
}

#[test]
fn grid_cells_fit_inside_the_stage_when_they_can() {
    let (w, h) = (1280.0, 720.0);
    for n in 1..=9 {
        let (cols, tw) = grid_layout(n, w, h).unwrap();
        for i in 0..n {
            let (x, y, cw, ch) = grid_cell(i, n, w, h);
            assert_eq!(cw, tw);
            assert!((ch - tw * 9.0 / 16.0).abs() < 1e-3);
            if tw > 120.0 {
                assert!(x >= 0.0 && x + cw <= w + 1e-3, "n={n} i={i}");
                assert!(y >= 0.0 && y + ch <= h + 1e-3, "n={n} i={i}");
            }
        }
        // Cells in a row share y, cells in a column share x.
        let c0 = grid_cell(0, n, w, h);
        if n > 1 {
            assert_eq!(grid_cell(1, n, w, h).1 == c0.1, cols > 1);
        }
    }
}

#[test]
fn cover_and_contain() {
    // A 4:3 picture covering a 16:9 tile loses top and bottom.
    let uv = cover_uv(egui::vec2(640.0, 480.0), egui::vec2(160.0, 90.0), false);
    assert!((uv.left() - 0.0).abs() < 1e-5 && (uv.right() - 1.0).abs() < 1e-5);
    assert!(uv.top() > 0.0 && uv.bottom() < 1.0);
    // Mirrored: the horizontal order flips.
    let m = cover_uv(egui::vec2(640.0, 480.0), egui::vec2(160.0, 90.0), true);
    assert!(m.left() > m.right());
    // Contain never crops: a 16:9 share in a square tile is letterboxed.
    let r = contain_rect(
        egui::vec2(1920.0, 1080.0),
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0)),
    );
    assert_eq!((r.width(), r.height()), (100.0, 56.25));
}

#[test]
fn share_link_uses_the_server_origin() {
    assert_eq!(
        share_link("https://pixels.example/", "abc"),
        "https://pixels.example/meet/abc"
    );
    assert_eq!(
        share_link("https://p.example", "a b/ü"),
        "https://p.example/meet/a%20b%2F%C3%BC"
    );
    // Never an app:// origin.
    assert!(!share_link("https://p.example", "x").starts_with("app://"));
}

#[test]
fn chat_cap_counts_utf16_units() {
    let s = "a".repeat(499) + "😀😀";
    assert_eq!(pa_kit::utf16_len(cap_chat(&s)), 499);
    assert_eq!(cap_chat("short"), "short");
}

// ------------------------------------------------------------------------ layout state machine

fn ctile(key: &str, screen: bool) -> CTile {
    CTile {
        key: key.into(),
        identity: key.trim_start_matches("p:").trim_start_matches("s:").into(),
        screen,
        local: false,
        slot: VideoSlot::default(),
    }
}

fn call() -> CallController {
    let mut c = CallController::new();
    c.confirm_join(pa_wire::Tile { col: 1, row: 1 }, "m");
    c.on_server_msg(
        &ServerMsg::MeetingRoomMembers(
            json!({"source":"furniture","col":1,"row":1,"members":[{"id":1}]}),
        ),
        1,
    );
    c.on_server_msg(
        &ServerMsg::MeetingRoomToken(
            json!({"source":"furniture","col":1,"row":1,"url":"u","token":"t"}),
        ),
        1,
    );
    c
}

struct W {
    c: CallController,
    v: CallView,
    out: Vec<Intent>,
}

fn harness<'a>(c: CallController) -> egui_kittest::Harness<'a, W> {
    let mut h = harness_state(
        (1280.0, 720.0),
        W {
            c,
            v: CallView::default(),
            out: vec![],
        },
        |ui, w| {
            let o = CallWindow::show(ui.ctx(), w.c.state(), &mut w.v, &|_| None);
            w.out.extend(w.c.process(o));
        },
    );
    h.run();
    h
}

#[test]
fn a_new_screen_share_focuses_itself_once_and_esc_pops_one_level() {
    let mut h = harness(call());
    h.state_mut().c.on_call_event(&CallEvent::Tiles(vec![
        ctile("p:a", false),
        ctile("p:b", false),
    ]));
    h.run();
    assert_eq!(h.state().v.layout, Layout::Grid);
    h.state_mut().c.on_call_event(&CallEvent::Tiles(vec![
        ctile("p:a", false),
        ctile("p:b", false),
        ctile("s:1", true),
    ]));
    h.run();
    assert_eq!(
        (h.state().v.layout, h.state().v.focus.as_deref()),
        (Layout::Focus, Some("s:1"))
    );
    // The viewer goes back to the grid; the same share does not refocus.
    h.state_mut().v.escape(&mut Vec::new());
    h.run();
    assert_eq!(h.state().v.layout, Layout::Grid);
    h.state_mut().c.on_call_event(&CallEvent::Tiles(vec![
        ctile("p:a", false),
        ctile("s:1", true),
    ]));
    h.run();
    assert_eq!(h.state().v.layout, Layout::Grid);
    // Theatre asks for OS fullscreen; Esc pops theatre first (releasing fullscreen), then focus.
    let mut out = Vec::new();
    h.state_mut().v.focus = Some("s:1".into());
    h.state_mut().v.layout = Layout::Focus;
    h.run();
    let st = h.state_mut();
    st.v.escape(&mut out); // focus -> grid
    assert_eq!(st.v.layout, Layout::Grid);
    // A focused tile that disappears falls back to another share, else the grid.
    st.v.focus = Some("s:1".into());
    st.v.layout = Layout::Focus;
    h.state_mut().c.on_call_event(&CallEvent::Tiles(vec![
        ctile("p:a", false),
        ctile("s:2", true),
    ]));
    h.run();
    assert_eq!(h.state().v.focus.as_deref(), Some("s:2"));
    h.state_mut()
        .c
        .on_call_event(&CallEvent::Tiles(vec![ctile("p:a", false)]));
    h.run();
    assert_eq!(
        (h.state().v.layout, h.state().v.focus.clone()),
        (Layout::Grid, None)
    );
}

#[test]
fn theatre_esc_order_and_fullscreen_intents() {
    let mut h = harness(call());
    h.state_mut().c.on_call_event(&CallEvent::Tiles(vec![
        ctile("p:a", false),
        ctile("s:1", true),
    ]));
    h.run();
    assert_eq!(h.state().v.layout, Layout::Focus);
    // The ⛶ control on the focused tile enters theatre.
    h.get_by_label("Fullscreen — just the picture (Esc to come back)")
        .click();
    h.run();
    h.run();
    assert_eq!(h.state().v.layout, Layout::Theatre);
    assert!(h.state().out.contains(&Intent::Fullscreen(true)));
    // Esc pops exactly one level: theatre -> focus, releasing fullscreen.
    h.state_mut().out.clear();
    h.key_press(egui::Key::Escape);
    h.run();
    h.run();
    assert_eq!(h.state().v.layout, Layout::Focus);
    assert!(h.state().out.contains(&Intent::Fullscreen(false)));
    // Another Esc: focus -> grid.
    h.key_press(egui::Key::Escape);
    h.run();
    h.run();
    assert_eq!(h.state().v.layout, Layout::Grid);
    // A popover is popped before anything else.
    h.state_mut().v.layout = Layout::Focus;
    h.state_mut().v.focus = Some("s:1".into());
    h.state_mut().v.popover = Some(pa_call::Popover::React);
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    h.run();
    assert!(h.state().v.popover.is_none());
    assert_eq!(h.state().v.layout, Layout::Focus);
}

#[test]
fn leaving_fullscreen_by_any_route_leaves_theatre() {
    let mut v = CallView::default();
    v.layout = Layout::Theatre;
    v.fullscreen = true;
    v.on_fullscreen_lost();
    assert_eq!(v.layout, Layout::Focus);
    assert!(!v.fullscreen);
}
