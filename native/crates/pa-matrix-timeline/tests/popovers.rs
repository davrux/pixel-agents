//! The emoji picker, the mention list, the lightbox, the jump to a quoted message.

mod common;

use common::{App, NOW, text_row};
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::Queryable;
use pa_matrix_model::attach::ImageContent;
use pa_matrix_model::{ReplyVm, RowKind};
use pa_matrix_timeline::mentions::Candidate;
use pa_matrix_timeline::{
    Composer, FileState, Intent, MediaState, TimelineCtx, TimelineHost, TimelineState, TimelineView,
};

struct Ui {
    c: Composer,
    out: Vec<Intent>,
}

fn composer_harness(c: Composer) -> egui_kittest::Harness<'static, Ui> {
    // The kit's text field draws a glyph the font lacks as a box while editing (DEV-09); the test
    // harness would panic instead.
    pa_kit::testing::builder::<Ui>(egui::vec2(420.0, 480.0))
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app| {
                // The composer sits at the bottom of the panel, like in the room view.
                let panel = ui.max_rect();
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    let o = app.c.show(ui, 0, panel);
                    app.out.extend(o);
                });
            },
            Ui { c, out: vec![] },
        )
}

fn run<S>(h: &mut egui_kittest::Harness<'_, S>) {
    for _ in 0..10 {
        h.step();
    }
}

fn key(h: &mut egui_kittest::Harness<'_, Ui>, k: Key) {
    h.event(Event::Key {
        key: k,
        physical_key: Some(k),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
    h.event(Event::Key {
        key: k,
        physical_key: Some(k),
        pressed: false,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
    run(h);
}

#[test]
fn the_emoji_picker_inserts_at_the_caret_and_remembers_the_pick() {
    let mut c = Composer::new();
    c.open("!r:x");
    c.set_draft("hi ");
    let mut h = composer_harness(c);
    run(&mut h);
    h.get_by_label("Insert an emoji").click();
    run(&mut h);
    assert!(
        h.query_by_label("Search emoji").is_some(),
        "the picker is open"
    );
    // A search narrows to the matching entries; the cell is named by its keywords.
    h.get_by_label("Search emoji").click();
    h.get_by_label("Search emoji").type_text("rocket");
    run(&mut h);
    h.get_by_label_contains("rocket").click();
    run(&mut h);
    assert_eq!(h.state().c.draft, "hi \u{1f680}");
    assert_eq!(
        h.state().c.recents.0.first().map(String::as_str),
        Some("\u{1f680}")
    );
    assert!(
        h.query_by_label("Search emoji").is_none(),
        "picking closes it"
    );
}

#[test]
fn a_pasted_emoji_outside_the_set_is_picked_with_enter() {
    let mut c = Composer::new();
    c.open("!r:x");
    let mut h = composer_harness(c);
    run(&mut h);
    h.get_by_label("Insert an emoji").click();
    run(&mut h);
    h.get_by_label("Search emoji").click();
    h.get_by_label("Search emoji").type_text("\u{1fae0}");
    run(&mut h);
    key(&mut h, Key::Enter);
    assert_eq!(h.state().c.draft, "\u{1fae0}");
}

#[test]
fn escape_closes_the_picker_without_picking() {
    let mut c = Composer::new();
    c.open("!r:x");
    let mut h = composer_harness(c);
    run(&mut h);
    h.get_by_label("Insert an emoji").click();
    run(&mut h);
    assert!(h.query_by_label("Search emoji").is_some());
    key(&mut h, Key::Escape);
    assert!(h.query_by_label("Search emoji").is_none());
    assert_eq!(h.state().c.draft, "");
}

#[test]
fn clicking_a_mention_row_picks_it_without_blurring() {
    let mut c = Composer::new();
    c.open("!r:x");
    c.set_members(
        vec![
            Candidate {
                user_id: "@ann:x.org".into(),
                name: "Ann".into(),
                avatar_mxc: None,
            },
            Candidate {
                user_id: "@bob:x.org".into(),
                name: "Bob".into(),
                avatar_mxc: None,
            },
        ],
        vec![],
    );
    let mut h = composer_harness(c);
    run(&mut h);
    h.state_mut().c.focus();
    run(&mut h);
    h.event(Event::Text("@b".into()));
    run(&mut h);
    assert!(h.state().c.mention_list().is_some());
    h.get_by_label("Bob").click();
    run(&mut h);
    assert_eq!(h.state().c.draft, "@Bob ");
    assert!(h.state().c.mention_list().is_none());
}

struct Loaded;

impl TimelineHost for Loaded {
    fn picture(&self, _: &str) -> MediaState {
        MediaState::Ready {
            texture: egui::TextureId::Managed(0),
            size: [40, 20],
        }
    }
    fn file(&self, _: &str) -> FileState {
        FileState::Idle
    }
    fn avatar(&self, _: &str, _: Option<&str>) -> Option<egui::TextureId> {
        None
    }
    fn avatar_mxc(&self, _: &str) -> Option<String> {
        None
    }
}

struct PicApp {
    state: TimelineState,
    out: Vec<Intent>,
}

#[test]
fn a_loaded_picture_opens_the_lightbox_with_save_copy_close() {
    let img = ImageContent {
        body: "pic.png".into(),
        mimetype: "image/png".into(),
        size: 10.0,
        w: Some(40.0),
        h: Some(20.0),
        url: Some("mxc://s/i".into()),
        file: None,
    };
    let mut r = text_row(1, "@a:x.org", NOW - 60_000, "pic.png");
    if let RowKind::Message { msgtype, image, .. } = &mut r.kind {
        *msgtype = "m.image".into();
        *image = Some(Box::new(img.clone()));
    }
    let mut state = TimelineState::new();
    state.set_rows(vec![r]);
    let mut h = pa_kit::testing::harness_state(
        egui::vec2(420.0, 480.0),
        PicApp { state, out: vec![] },
        |ui, app| {
            let clock = pa_matrix_timeline::fmt::FixedOffset(0);
            let receipts = Default::default();
            let ctx = TimelineCtx {
                own_user: "@me:x.org",
                in_thread: false,
                now_ms: NOW,
                clock: &clock,
                loading: false,
                at_start: true,
                error: "",
                warning: None,
                receipts: &receipts,
                typing: None,
                composer_usable: true,
                window_visible: true,
                host: &Loaded,
            };
            let o = TimelineView::show(ui, &mut app.state, &ctx);
            app.out.extend(o);
        },
    );
    run(&mut h);
    assert!(
        !h.state()
            .out
            .iter()
            .any(|i| matches!(i, Intent::LoadPicture { .. })),
        "already loaded"
    );
    // The picture is a button named by its file name; clicking opens the lightbox.
    h.get_by_label("pic.png").click();
    run(&mut h);
    assert!(h.query_by_label("Close").is_some());
    h.get_by_label("Save").click();
    run(&mut h);
    assert!(
        h.state()
            .out
            .iter()
            .any(|i| matches!(i, Intent::SavePicture(c) if c.body == "pic.png"))
    );
    h.get_by_label("Copy").click();
    run(&mut h);
    assert!(
        h.state()
            .out
            .iter()
            .any(|i| matches!(i, Intent::CopyPicture(_)))
    );
    h.get_by_label("Close").click();
    run(&mut h);
    assert!(h.query_by_label("Close").is_none());
}

#[test]
fn jumping_to_a_quoted_message_centres_and_flashes_it() {
    let mut rows = common::rows(0, 80);
    rows[79].reply = Some(ReplyVm {
        event_id: "$e5".into(),
        sender: "@b:x.org".into(),
        sender_name: "b".into(),
        text: "the quote".into(),
        missing: false,
    });
    let app = App::new(rows);
    let mut h =
        pa_kit::testing::harness_state(egui::vec2(420.0, 480.0), app, |ui, app| app.frame(ui));
    run(&mut h);
    assert!(
        h.query_by_label("message number 5").is_none(),
        "far above the view"
    );
    assert!(h.state_mut().state.reveal("$e5"));
    assert!(
        !h.state_mut().state.reveal("$nope"),
        "not loaded: the host toasts"
    );
    run(&mut h);
    let node = h.get_by_label("message number 5");
    let mid = node.rect().center().y;
    // The row is in the middle of the 464 px view (it sits in a 480 px harness with an 8 px margin).
    assert!((mid - 240.0).abs() < 60.0, "centred, at {mid}");
    assert!(!h.state().state.is_at_bottom());
}

#[test]
fn a_hidden_window_asks_for_nothing_time_driven() {
    let mut app = App::new(vec![text_row(1, "@a:x.org", NOW - 60_000, "x")]);
    app.state.reset();
    let mut h = pa_kit::testing::harness_state(egui::vec2(420.0, 480.0), app, |ui, app| {
        let clock = pa_matrix_timeline::fmt::FixedOffset(0);
        let receipts = Default::default();
        let ctx = TimelineCtx {
            own_user: "@me:x.org",
            in_thread: false,
            now_ms: NOW,
            clock: &clock,
            loading: false,
            at_start: true,
            error: "",
            warning: None,
            receipts: &receipts,
            typing: None,
            composer_usable: true,
            window_visible: false,
            host: &pa_matrix_timeline::NoMedia,
        };
        let o = TimelineView::show(ui, &mut app.state, &ctx);
        app.out.extend(o);
    });
    h.state_mut()
        .state
        .set_rows(vec![text_row(1, "@a:x.org", NOW - 60_000, "x")]);
    run(&mut h);
    assert!(
        !h.state().out.contains(&Intent::MarkRead),
        "nothing is marked read while hidden"
    );
}
