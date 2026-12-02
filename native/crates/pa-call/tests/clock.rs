//! Fake-clock tests of the window and popup behaviours that depend on time and the pointer:
//! the theatre bar fade (CONFERENCE-104), and the popup's drag, clamp, restore and dock shift
//! (CONFERENCE-106, 135). Time is `RawInput::time`; nothing sleeps.

use egui::epaint::Shape;
use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
use pa_call::{
    CallController, CallState, CallView, CallWindow, Intent, Layout, MiniPopup, MiniView,
    POPUP_INSET, POPUP_WIDTH, Popover, THEATRE_IDLE_S,
};
use pa_conference::{CallEvent, Participant, Tile as CTile, VideoSlot};
use pa_kit::testing::context;
use pa_wire::{ServerMsg, Tile};
use serde_json::json;

fn part(id: &str, local: bool) -> Participant {
    Participant {
        identity: id.into(),
        name: id.into(),
        speaking: false,
        mic_muted: false,
        camera: true,
        screen: false,
        is_local: local,
        volume: 0.5,
        muted_locally: false,
    }
}

fn ctile(id: &str, local: bool) -> CTile {
    CTile {
        key: format!("p:{id}"),
        identity: id.into(),
        screen: false,
        local,
        slot: VideoSlot::default(),
    }
}

fn monitor_call() -> CallController {
    let mut c = CallController::new();
    c.confirm_join(Tile { col: 3, row: 4 }, "War room");
    c.on_server_msg(
        &ServerMsg::MeetingRoomMembers(json!({"source":"furniture","col":3,"row":4,"video":true,"members":[{"id":1,"name":"a"}]})),
        1,
    );
    c.on_server_msg(
        &ServerMsg::MeetingRoomToken(
            json!({"source":"furniture","col":3,"row":4,"url":"u","token":"t","video":true}),
        ),
        1,
    );
    c.on_call_event(&CallEvent::State(pa_conference::decide::CallState {
        connected: true,
        mic_on: true,
        ..Default::default()
    }));
    c.on_call_event(&CallEvent::Participants(vec![
        part("me", true),
        part("bob", false),
    ]));
    c.on_call_event(&CallEvent::Tiles(vec![
        ctile("me", true),
        ctile("bob", false),
    ]));
    c
}

fn area_call() -> CallController {
    let mut c = CallController::new();
    c.on_server_msg(
        &ServerMsg::MeetingRoomMembers(json!({"source":"tile","col":10,"row":10,"members":[
            {"id":1,"name":"Me","col":10,"row":10},{"id":2,"name":"Bob","col":30,"row":2}]})),
        1,
    );
    c.on_server_msg(
        &ServerMsg::MeetingRoomToken(
            json!({"source":"tile","col":10,"row":10,"url":"u","token":"t"}),
        ),
        1,
    );
    c.on_call_event(&CallEvent::Participants(vec![part("me", true)]));
    c.on_call_event(&CallEvent::Tiles(vec![ctile("me", true)]));
    c
}

struct Clock {
    ctx: Context,
    t: f64,
    events: Vec<Event>,
}

impl Clock {
    fn new() -> Self {
        Self {
            ctx: context(),
            t: 0.0,
            events: Vec::new(),
        }
    }

    fn frame(&mut self, dt: f64, f: impl FnOnce(&Context)) -> egui::FullOutput {
        self.t += dt;
        self.ctx.begin_pass(RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0))),
            time: Some(self.t),
            events: std::mem::take(&mut self.events),
            ..Default::default()
        });
        f(&self.ctx);
        let mut o = self.ctx.end_pass();
        o.textures_delta.clear();
        o
    }

    /// Lets the areas' fade-in (egui animates a new area for a moment) run out.
    fn settle(&mut self, f: impl Fn(&Context)) {
        for _ in 0..3 {
            self.frame(0.2, &f);
        }
    }

    fn mouse(&mut self, p: Pos2) {
        self.events.push(Event::PointerMoved(p));
    }

    fn button(&mut self, p: Pos2, pressed: bool) {
        self.events.push(Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
}

fn rects(o: &egui::FullOutput) -> Vec<egui::epaint::RectShape> {
    fn walk(s: &Shape, v: &mut Vec<egui::epaint::RectShape>) {
        match s {
            Shape::Vec(l) => l.iter().for_each(|s| walk(s, v)),
            Shape::Rect(r) => v.push(r.clone()),
            _ => {}
        }
    }
    let mut v = Vec::new();
    for c in &o.shapes {
        walk(&c.shape, &mut v);
    }
    v
}

/// The control bar is the one `SURFACE` box, 96 px tall (98 with the floating bar's border) and
/// more than 900 wide: the full-width strip along the bottom, or the panel over the picture
/// in theatre.
fn bar_shown(o: &egui::FullOutput) -> bool {
    rects(o).iter().any(|r| {
        r.fill == pa_kit::tokens::SURFACE
            && r.rect.width() > 900.0
            && (95.0..=99.0).contains(&r.rect.height())
    })
}

fn theatre_frame(
    clk: &mut Clock,
    c: &CallController,
    v: &mut CallView,
    dt: f64,
) -> egui::FullOutput {
    clk.frame(dt, |ctx| {
        let _ = CallWindow::show(ctx, c.state(), v, &|_| None);
    })
}

#[test]
fn theatre_bar_fades_after_the_idle_time_and_returns_on_movement() {
    assert!((THEATRE_IDLE_S - 2.6).abs() < 1e-9);
    let c = monitor_call();
    let mut v = CallView::default();
    let mut clk = Clock::new();
    clk.settle(|ctx| {
        let _ = CallWindow::show(ctx, c.state(), &mut CallView::default(), &|_| None);
    });
    // A grid shows the bar at any time.
    assert!(bar_shown(&theatre_frame(&mut clk, &c, &mut v, 0.1)));
    v.layout = Layout::Theatre;
    // The pointer moves at t = 1.0 (a still pointer from the start would not count).
    // (the first PointerMoved only places the pointer; a delta needs a second one)
    clk.mouse(Pos2::new(90.0, 100.0));
    theatre_frame(&mut clk, &c, &mut v, 0.0);
    clk.mouse(Pos2::new(100.0, 100.0));
    clk.t = 1.0;
    assert!(
        bar_shown(&theatre_frame(&mut clk, &c, &mut v, 0.1)),
        "just moved"
    );
    // egui itself repaints a frame or two after a pointer event; let those pass.
    theatre_frame(&mut clk, &c, &mut v, 0.016);
    theatre_frame(&mut clk, &c, &mut v, 0.016);
    let o = theatre_frame(&mut clk, &c, &mut v, 0.016);
    // A repaint is asked for no later than when the bar is due to hide (egui adds its own, earlier, hover timers).
    let delay = o
        .viewport_output
        .values()
        .map(|vo| vo.repaint_delay.as_secs_f64())
        .fold(f64::MAX, f64::min);
    assert!(
        delay > 0.0 && delay <= 2.6 + 1e-6,
        "a repaint is due no later than the fade, got {delay}"
    );
    // 2.5 s after the move: still shown; 2.7 s: gone (the quiet frame above already ran at +0).
    assert!(
        bar_shown(&theatre_frame(&mut clk, &c, &mut v, 2.4)),
        "2.45 s idle"
    );
    assert!(
        !bar_shown(&theatre_frame(&mut clk, &c, &mut v, 0.2)),
        "2.7 s idle"
    );
    // Stays hidden while nothing moves.
    assert!(!bar_shown(&theatre_frame(&mut clk, &c, &mut v, 5.0)));
    // Movement brings it back.
    clk.mouse(Pos2::new(120.0, 100.0));
    assert!(
        bar_shown(&theatre_frame(&mut clk, &c, &mut v, 0.016)),
        "movement brings the bar back"
    );
    assert!(
        bar_shown(&theatre_frame(&mut clk, &c, &mut v, 2.5)),
        "and it holds the full idle time again"
    );
    assert!(!bar_shown(&theatre_frame(&mut clk, &c, &mut v, 0.2)));
}

#[test]
fn theatre_bar_is_held_while_a_popover_is_open() {
    let c = monitor_call();
    let mut v = CallView::default();
    let mut clk = Clock::new();
    theatre_frame(&mut clk, &c, &mut v, 0.5);
    v.layout = Layout::Theatre;
    theatre_frame(&mut clk, &c, &mut v, 0.5);
    v.popover = Some(Popover::React);
    let o = theatre_frame(&mut clk, &c, &mut v, 30.0);
    assert!(
        bar_shown(&o),
        "30 s idle with a popover open: the bar stays"
    );
    v.popover = None;
    assert!(
        !bar_shown(&theatre_frame(&mut clk, &c, &mut v, 0.1)),
        "closed again: idle counts from the last move"
    );
}

// ---------------------------------------------------------------------------------- popup

fn popup_rect(o: &egui::FullOutput) -> Rect {
    rects(o)
        .into_iter()
        .map(|r| r.rect)
        .find(|r| (r.width() - POPUP_WIDTH).abs() < 6.0 && r.height() > 20.0)
        .unwrap_or_else(|| {
            panic!(
                "the popup frame in {:?}",
                rects(o)
                    .iter()
                    .map(|r| (r.rect, r.fill))
                    .collect::<Vec<_>>()
            )
        })
}

fn settled(clk: &mut Clock, st: &CallState, v: &mut MiniView) -> egui::FullOutput {
    for _ in 0..4 {
        pop_frame(clk, st, v);
    }
    pop_frame(clk, st, v).0
}

fn pop_frame(clk: &mut Clock, st: &CallState, v: &mut MiniView) -> (egui::FullOutput, Vec<Intent>) {
    let mut out = Vec::new();
    let o = clk.frame(0.3, |ctx| out = MiniPopup::show(ctx, st, v, &|_| None));
    (o, out)
}

#[test]
fn popup_docks_bottom_right_and_shifts_left_for_a_side_window() {
    let c = area_call();
    let mut v = MiniView::default();
    let mut clk = Clock::new();
    let o = settled(&mut clk, c.state(), &mut v);
    let r = popup_rect(&o);
    assert!((r.right() - (1280.0 - POPUP_INSET)).abs() < 1.5, "{r:?}");
    assert!((r.bottom() - (720.0 - POPUP_INSET)).abs() < 1.5, "{r:?}");
    v.dock_shift = 200.0;
    let (o, _) = pop_frame(&mut clk, c.state(), &mut v);
    let r2 = popup_rect(&o);
    assert!(
        (r.right() - r2.right() - 200.0).abs() < 1.5,
        "shifted left by the dock: {r:?} {r2:?}"
    );
}

#[test]
fn popup_restores_a_stored_position_and_clamps_it_into_the_window() {
    let c = area_call();
    let mut clk = Clock::new();
    let mut v = MiniView::default();
    v.set_position(100.0, 80.0);
    let o = settled(&mut clk, c.state(), &mut v);
    let r = popup_rect(&o);
    assert!(
        (r.min - Pos2::new(100.0, 80.0)).length() < 1.5,
        "restored: {r:?}"
    );
    // A stored position from a bigger window is pulled back inside.
    let mut v = MiniView::default();
    v.set_position(5000.0, 5000.0);
    let o = settled(&mut clk, c.state(), &mut v);
    let r = popup_rect(&o);
    assert!(
        r.right() <= 1280.0 + 1.0 && r.bottom() <= 720.0 + 1.0,
        "{r:?}"
    );
    assert!(
        r.left() > 1280.0 - POPUP_WIDTH - 2.0,
        "kept against the far corner: {r:?}"
    );
    let mut v = MiniView::default();
    v.set_position(-300.0, -300.0);
    let o = settled(&mut clk, c.state(), &mut v);
    let r = popup_rect(&o);
    assert!(r.left() >= -1.0 && r.top() >= -1.0, "{r:?}");
}

#[test]
fn dragging_the_header_moves_the_popup_clamps_it_and_saves_the_position_once() {
    let c = area_call();
    let mut clk = Clock::new();
    let mut v = MiniView::default();
    v.set_position(400.0, 300.0);
    let o = settled(&mut clk, c.state(), &mut v);
    let r = popup_rect(&o);
    // The title text sits in the header, left of the minimise button.
    let grab = Pos2::new(r.left() + 40.0, r.top() + 22.0);
    clk.mouse(grab);
    pop_frame(&mut clk, c.state(), &mut v);
    clk.button(grab, true);
    pop_frame(&mut clk, c.state(), &mut v);
    let mut saved = Vec::new();
    let mut cur = grab;
    for _ in 0..5 {
        cur += vec2(-30.0, -20.0);
        clk.mouse(cur);
        let (_, out) = pop_frame(&mut clk, c.state(), &mut v);
        saved.extend(out);
    }
    assert!(
        saved.iter().all(|i| !matches!(i, Intent::SavePopupPos(..))),
        "nothing is saved mid-drag"
    );
    clk.button(cur, false);
    let (o, out) = pop_frame(&mut clk, c.state(), &mut v);
    let saves: Vec<_> = out
        .iter()
        .filter_map(|i| {
            if let Intent::SavePopupPos(x, y) = i {
                Some((*x, *y))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(saves.len(), 1, "one save on release: {out:?}");
    let (x, y) = saves[0];
    assert!(
        (x - 250.0).abs() < 25.0 && (y - 200.0).abs() < 25.0,
        "moved by about (-150, -100): {saves:?}"
    );
    let r2 = popup_rect(&o);
    assert!((r2.min - Pos2::new(x, y)).length() < 1.5);
    assert!(r2.min.x < r.min.x && r2.min.y < r.min.y);

    // Dragged far off the window: clamped to the corner, the saved value is clamped too.
    let grab = Pos2::new(r2.left() + 40.0, r2.top() + 22.0);
    clk.mouse(grab);
    pop_frame(&mut clk, c.state(), &mut v);
    clk.button(grab, true);
    pop_frame(&mut clk, c.state(), &mut v);
    clk.mouse(grab + vec2(-5000.0, -5000.0));
    pop_frame(&mut clk, c.state(), &mut v);
    clk.button(grab + vec2(-5000.0, -5000.0), false);
    let (_, out) = pop_frame(&mut clk, c.state(), &mut v);
    let p = out
        .iter()
        .find_map(|i| {
            if let Intent::SavePopupPos(x, y) = i {
                Some((*x, *y))
            } else {
                None
            }
        })
        .expect("saved");
    assert_eq!(p, (0.0, 0.0), "clamped to the window's corner");
}
