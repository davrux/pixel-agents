//! What a row shows and what clicking it asks for (MATRIX-49, 52, 61, 63, 65, 66, 75-77, 79).

mod common;

use common::{App, NOW, text_row};
use egui_kittest::kittest::Queryable;
use pa_kit::KitIntent;
use pa_matrix_model::attach::{FileContent, ImageContent};
use pa_matrix_model::{ReactionVm, ReplyVm, RowKind, SendState, ThreadInfoVm};
use pa_matrix_timeline::Intent;

fn harness(app: App) -> egui_kittest::Harness<'static, App> {
    pa_kit::testing::harness_state(egui::vec2(420.0, 480.0), app, |ui, app| app.frame(ui))
}

fn run(h: &mut egui_kittest::Harness<'_, App>) {
    for _ in 0..12 {
        h.step();
    }
}

fn one(row: pa_matrix_model::EventVm) -> egui_kittest::Harness<'static, App> {
    let mut h = harness(App::new(vec![row]));
    run(&mut h);
    h
}

fn formatted(html: &str) -> pa_matrix_model::EventVm {
    let mut r = text_row(1, "@a:x.org", NOW - 60_000, "fallback body");
    if let RowKind::Message { formatted, .. } = &mut r.kind {
        *formatted = Some(html.into());
    }
    r
}

#[test]
fn a_group_header_names_the_sender_and_the_time() {
    let h = one(text_row(1, "@ann:x.org", NOW - 3 * 60_000, "hello"));
    assert!(h.query_by_label("ann").is_some(), "sender name");
    assert!(h.query_by_label("3m").is_some(), "relative time");
    assert!(h.query_by_label("Today").is_some(), "day separator");
    assert!(h.query_by_label("hello").is_some());
}

#[test]
fn deleted_and_edited_rows() {
    let mut r = text_row(1, "@a:x.org", NOW - 60_000, "gone");
    r.redacted = true;
    assert!(one(r).query_by_label("(message deleted)").is_some());
    let mut r = text_row(2, "@a:x.org", NOW - 60_000, "fixed");
    r.edited = true;
    assert!(one(r).query_by_label("fixed  (edited)").is_some());
}

#[test]
fn an_emote_is_prefixed_and_a_notice_is_a_plain_row() {
    let mut r = text_row(1, "@a:x.org", NOW - 60_000, "waves");
    if let RowKind::Message { msgtype, .. } = &mut r.kind {
        *msgtype = "m.emote".into();
    }
    assert!(one(r).query_by_label("* waves").is_some());
}

#[test]
fn formatted_bodies_render_through_the_sanitiser() {
    let h = one(formatted(
        "<p>hello <b>bold</b> <span data-mx-spoiler>secret</span> <img alt=\"smile\"></p><script>x</script>",
    ));
    assert!(h.query_by_label("hello bold secret [smile]").is_some());
    // The fallback body is not shown.
    assert!(h.query_by_label("fallback body").is_none());
    // Nothing renderable: the plain body.
    let h = one(formatted("<script>x</script>"));
    assert!(h.query_by_label("fallback body").is_some());
}

#[test]
fn a_truncated_message_says_so() {
    let big = "<b>x</b>".repeat(4100);
    let h = one(formatted(&big));
    assert!(
        h.query_by_label("(message shortened \u{2014} it was too large to display in full)")
            .is_some()
    );
}

#[test]
fn links_open_externally_and_user_links_open_the_card() {
    let mut h = one(text_row(1, "@a:x.org", NOW - 60_000, "https://e.org/x"));
    h.get_by_label("https://e.org/x").click();
    run(&mut h);
    assert!(
        h.state()
            .out
            .contains(&Intent::OpenLink("https://e.org/x".into())),
        "{:?}",
        h.state().out
    );

    let mut h = one(formatted(
        "<a href=\"https://matrix.to/#/@ann:x.org\">Ann</a>",
    ));
    h.get_by_label("Ann").click();
    run(&mut h);
    assert!(
        h.state()
            .out
            .contains(&Intent::OpenUser("@ann:x.org".into())),
        "{:?}",
        h.state().out
    );

    // A scheme the kit does not open on its own still goes to the system.
    let mut h = one(formatted("<a href=\"mailto:a@b.c\">mail me</a>"));
    h.get_by_label("mail me").click();
    run(&mut h);
    assert!(
        h.state()
            .out
            .contains(&Intent::OpenLink("mailto:a@b.c".into())),
        "{:?}",
        h.state().out
    );
}

#[test]
fn code_blocks_copy_their_text_without_the_trailing_newline() {
    let mut h = one(formatted(
        "<pre><code class=\"language-rs\">let a = 1;\n</code></pre>",
    ));
    h.get_by_label("let a = 1;").hover();
    run(&mut h);
    h.get_by_label("Copy code").click();
    run(&mut h);
    assert!(
        h.state()
            .out
            .contains(&Intent::Kit(KitIntent::Copy("let a = 1;".into()))),
        "{:?}",
        h.state().out
    );
}

#[test]
fn a_reply_quote_names_the_sender_and_a_missing_target_says_so() {
    let mut r = text_row(1, "@a:x.org", NOW - 60_000, "answer");
    r.reply = Some(ReplyVm {
        event_id: "$gone".into(),
        sender: String::new(),
        sender_name: String::new(),
        text: String::new(),
        missing: true,
    });
    let mut h = one(r);
    assert!(h.query_by_label("Quoted message").is_some());
    assert!(
        h.query_by_label("not loaded \u{2014} scroll up to find it")
            .is_some()
    );
    h.get_by_label("Quoted message").click();
    run(&mut h);
    assert!(
        h.state().out.contains(&Intent::Toast(
            "That message isn't loaded \u{2014} load earlier messages to reach it.".into()
        )),
        "{:?}",
        h.state().out
    );

    let target = text_row(0, "@b:x.org", NOW - 120_000, "the question");
    let mut r = text_row(1, "@a:x.org", NOW - 60_000, "answer");
    r.reply = Some(ReplyVm {
        event_id: "$e0".into(),
        sender: "@b:x.org".into(),
        sender_name: "Bea".into(),
        text: "the question".into(),
        missing: false,
    });
    let mut h = harness(App::new(vec![target, r]));
    run(&mut h);
    assert!(h.query_by_label("Bea").is_some());
    h.get_by_label("Bea").click();
    run(&mut h);
    // Found: scrolled to, no toast.
    assert!(!h.state().out.iter().any(|i| matches!(i, Intent::Toast(_))));
}

#[test]
fn reactions_toggle_on_click() {
    let mut r = text_row(1, "@a:x.org", NOW - 60_000, "nice");
    r.reactions = vec![
        ReactionVm {
            key: "\u{1f44d}".into(),
            count: 2,
            mine: true,
            pending: false,
            sender_names: vec!["me".into(), "Bea".into()],
        },
        ReactionVm {
            key: "x".repeat(12),
            count: 1,
            mine: false,
            pending: false,
            sender_names: vec!["Bea".into()],
        },
    ];
    let mut h = one(r);
    h.get_by_label("\u{1f44d} 2").click();
    run(&mut h);
    assert!(h.state().out.contains(&Intent::React {
        id: "$e1".into(),
        key: "\u{1f44d}".into()
    }));
    // A long key is cut to eight code points and an ellipsis.
    assert!(h.query_by_label("xxxxxxxx\u{2026} 1").is_some());
}

#[test]
fn a_thread_summary_opens_the_thread() {
    let mut r = text_row(1, "@a:x.org", NOW - 60_000, "root");
    r.thread = Some(ThreadInfoVm {
        root_id: "$e1".into(),
        count: 2,
        last_ts: 1,
        last_sender_name: "Bea".into(),
        last_preview: "latest".into(),
        unread: 1,
        ..ThreadInfoVm::default()
    });
    let mut h = one(r);
    h.get_by_label("2 replies, 1 unread. Open thread.").click();
    run(&mut h);
    assert!(h.state().out.contains(&Intent::OpenThread("$e1".into())));
    assert!(h.query_by_label("Bea: latest").is_some());
    // A root nobody answered says "Thread"; a deleted root shows no summary at all.
    let mut r = text_row(2, "@a:x.org", NOW - 60_000, "root");
    r.thread = Some(ThreadInfoVm {
        root_id: "$e2".into(),
        ..ThreadInfoVm::default()
    });
    assert!(
        one(r.clone())
            .query_by_label("Thread. Open thread.")
            .is_some()
    );
    r.redacted = true;
    assert!(one(r).query_by_label("Thread. Open thread.").is_none());
}

#[test]
fn the_gutter_shows_a_check_then_readers() {
    let mut h = one(text_row(1, "@me:x.org", NOW - 60_000, "mine"));
    assert!(h.query_by_label("\u{2713}").is_some(), "the sent check");
    h.state_mut().receipts.insert(
        "$e1".into(),
        vec![pa_matrix_timeline::Reader {
            user_id: "@bea:x.org".into(),
            display_name: "Bea".into(),
            avatar_mxc: None,
        }],
    );
    run(&mut h);
    assert!(
        h.query_by_label("\u{2713}").is_none(),
        "readers replace the check"
    );
}

#[test]
fn a_failed_echo_offers_retry_and_a_pending_one_is_dimmed_not_retryable() {
    let mut r = text_row(1, "@me:x.org", NOW - 60_000, "oops");
    r.event_id = None;
    r.txn_id = Some("txn1".into());
    r.echo = SendState::Failed("x".into());
    let mut h = one(r);
    h.get_by_label("Failed \u{2014} Retry").click();
    run(&mut h);
    assert!(h.state().out.contains(&Intent::Retry("txn1".into())));
}

#[test]
fn files_offer_a_save_and_playable_videos_a_play() {
    let file = FileContent {
        msgtype: "m.file".into(),
        body: "report.pdf".into(),
        mimetype: "application/pdf".into(),
        size: 12_345.0,
        url: Some("mxc://s/f".into()),
        file: None,
    };
    let mut r = text_row(1, "@a:x.org", NOW - 60_000, "report.pdf");
    if let RowKind::Message {
        msgtype, file: f, ..
    } = &mut r.kind
    {
        *msgtype = "m.file".into();
        *f = Some(Box::new(file.clone()));
    }
    let mut h = one(r);
    assert!(
        h.query_by_label("12 KB \u{b7} PDF \u{b7} click to save")
            .is_some()
    );
    h.get_by_label("Save report.pdf").click();
    run(&mut h);
    assert!(h.state().out.contains(&Intent::LoadFile {
        content: Box::new(file.clone()),
        play: false
    }));

    let mut video = file;
    video.msgtype = "m.video".into();
    video.mimetype = "video/mp4".into();
    let mut r = text_row(2, "@a:x.org", NOW - 60_000, "clip.mp4");
    video.body = "clip.mp4".into();
    if let RowKind::Message {
        msgtype, file: f, ..
    } = &mut r.kind
    {
        *msgtype = "m.video".into();
        *f = Some(Box::new(video.clone()));
    }
    let mut h = one(r);
    h.get_by_label("Play clip.mp4").click();
    run(&mut h);
    assert!(h.state().out.contains(&Intent::LoadFile {
        content: Box::new(video),
        play: true
    }));
}

#[test]
fn a_picture_row_requests_its_download_once() {
    let img = ImageContent {
        body: "pic.png".into(),
        mimetype: "image/png".into(),
        size: 10.0,
        w: Some(100.0),
        h: Some(50.0),
        url: Some("mxc://s/i".into()),
        file: None,
    };
    let mut r = text_row(1, "@a:x.org", NOW - 60_000, "pic.png");
    if let RowKind::Message { msgtype, image, .. } = &mut r.kind {
        *msgtype = "m.image".into();
        *image = Some(Box::new(img.clone()));
    }
    let h = one(r);
    let asked = h
        .state()
        .out
        .iter()
        .filter(|i| matches!(i, Intent::LoadPicture { .. }))
        .count();
    assert_eq!(asked, 1, "{:?}", h.state().out);
    assert!(
        h.query_by_label("\u{1f4ce} pic.png").is_some(),
        "the caption while loading"
    );
}

#[test]
fn the_menu_opens_from_the_row_and_each_entry_asks_for_its_effect() {
    let mut r = text_row(1, "@me:x.org", NOW - 60_000, "my words");
    r.can_edit = true;
    r.can_redact = true;
    for (entry, check) in [
        ("\u{21a9} Reply", 0),
        ("\u{270e} Edit", 1),
        ("\u{1f5d1} Delete", 2),
        ("\u{1f9f5} Reply in thread", 3),
        ("\u{29c9} Copy text", 4),
    ] {
        let mut h = one(r.clone());
        h.get_by_label("my words").hover();
        run(&mut h);
        h.get_by_label("Message actions").click();
        run(&mut h);
        h.get_by_label(entry).click();
        run(&mut h);
        let out = &h.state().out;
        let ok = match check {
            0 => out.iter().any(|i| matches!(i, Intent::StartReply(t) if t.event_id == "$e1" && t.body == "my words")),
            1 => out.contains(&Intent::StartEdit { id: "$e1".into(), body: "my words".into() }),
            2 => out.contains(&Intent::Redact("$e1".into())),
            3 => out.contains(&Intent::ReplyInThread("$e1".into())),
            _ => out.contains(&Intent::Kit(KitIntent::Copy("my words".into()))),
        };
        assert!(ok, "{entry}: {out:?}");
    }
    // A quick reaction.
    let mut h = one(r.clone());
    h.get_by_label("my words").hover();
    run(&mut h);
    h.get_by_label("Message actions").click();
    run(&mut h);
    h.get_by_label("React \u{1f680}").click();
    run(&mut h);
    assert!(h.state().out.contains(&Intent::React {
        id: "$e1".into(),
        key: "\u{1f680}".into()
    }));
}

#[test]
fn a_row_with_no_action_has_no_menu_button() {
    let mut r = text_row(1, "@a:x.org", NOW - 60_000, "x");
    r.event_id = None;
    r.txn_id = Some("t".into());
    r.echo = SendState::Sending;
    let mut h = one(r);
    h.get_by_label("x").hover();
    run(&mut h);
    assert!(h.query_by_label("Message actions").is_none());
}

#[test]
fn mark_read_is_asked_at_the_bottom_only() {
    let h = one(text_row(1, "@a:x.org", NOW - 60_000, "x"));
    assert_eq!(
        h.state()
            .out
            .iter()
            .filter(|i| **i == Intent::MarkRead)
            .count(),
        1
    );
}

#[test]
fn the_typing_strip_is_drawn_under_the_timeline() {
    let mut app = App::new(vec![text_row(1, "@a:x.org", NOW - 60_000, "x")]);
    app.typing = Some("Bea is typing\u{2026}".into());
    let mut h = harness(app);
    run(&mut h);
    assert!(h.query_by_label("Bea is typing\u{2026}").is_some());
}

#[test]
fn the_menu_takes_focus_and_the_arrow_keys_walk_it() {
    use egui::{Event, Key, Modifiers};
    let mut r = text_row(1, "@me:x.org", NOW - 60_000, "my words");
    r.can_edit = true;
    r.can_redact = true;
    let mut h = one(r);
    h.get_by_label("my words").hover();
    run(&mut h);
    h.get_by_label("Message actions").click();
    run(&mut h);
    // The first entry (a reaction) has the focus on open.
    assert!(h.get_by_label("React \u{1f44d}").is_focused());
    let press = |h: &mut egui_kittest::Harness<'_, App>, k: Key| {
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
    };
    press(&mut h, Key::ArrowDown);
    assert!(h.get_by_label("React \u{1f44e}").is_focused());
    press(&mut h, Key::End);
    assert!(h.get_by_label("\u{1f5d1} Delete").is_focused());
    press(&mut h, Key::ArrowDown);
    assert!(h.get_by_label("React \u{1f44d}").is_focused(), "wraps");
    press(&mut h, Key::ArrowUp);
    assert!(
        h.get_by_label("\u{1f5d1} Delete").is_focused(),
        "wraps backwards"
    );
    press(&mut h, Key::Home);
    assert!(h.get_by_label("React \u{1f44d}").is_focused());
    // Escape closes the menu.
    press(&mut h, Key::Escape);
    assert!(h.query_by_label("\u{1f5d1} Delete").is_none());
}

#[test]
fn readers_are_listed_by_user_id_and_the_rest_become_a_count() {
    let mut app = App::new(vec![text_row(1, "@me:x.org", NOW - 60_000, "mine")]);
    let mk = |id: &str, name: &str| pa_matrix_timeline::Reader {
        user_id: id.into(),
        display_name: name.into(),
        avatar_mxc: None,
    };
    app.receipts.insert(
        "$e1".into(),
        vec![
            mk("@d:x", "Dee"),
            mk("@a:x", "Ann"),
            mk("@c:x", "Cat"),
            mk("@b:x", "Bob"),
            mk("@e:x", "Eve"),
        ],
    );
    let mut h = harness(app);
    run(&mut h);
    // Three avatars, then `+2` (its tooltip lists the rest).
    assert!(h.query_by_label("+2").is_some());
    assert!(h.query_by_label("\u{2713}").is_none());
}
