//! The composer's state machine and keyboard (MATRIX-56/58/59/70/100).

use std::sync::Arc;

use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::Queryable;
use pa_matrix_timeline::attach::PickedFile;
use pa_matrix_timeline::mentions::Candidate;
use pa_matrix_timeline::{Composer, Intent, ReplyTarget};

fn members() -> Vec<Candidate> {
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
    ]
}

fn composer() -> Composer {
    let mut c = Composer::new();
    c.open("!r:x");
    c.set_members(members(), vec![]);
    c
}

#[test]
fn enter_sends_the_trimmed_literal_text_and_clears_the_draft() {
    let mut c = composer();
    c.draft = "  hello **world**  ".into();
    let out = c.submit();
    assert_eq!(
        out,
        vec![Intent::Send {
            body: "hello **world**".into(),
            formatted: Some("<p>hello <strong>world</strong></p>".into()),
            mentions: vec![],
        }]
    );
    assert_eq!(c.draft, "");
    assert!(c.submit().is_empty(), "an empty body sends nothing");
}

#[test]
fn plain_text_has_no_formatted_body() {
    let mut c = composer();
    c.draft = "just words".into();
    assert!(matches!(
        &c.submit()[..],
        [Intent::Send {
            formatted: None,
            ..
        }]
    ));
}

#[test]
fn mentions_are_resolved_on_send() {
    let mut c = composer();
    c.draft = "hi @Ann and @bob:x.org!".into();
    let out = c.submit();
    let [
        Intent::Send {
            formatted,
            mentions,
            ..
        },
    ] = &out[..]
    else {
        panic!("{out:?}")
    };
    assert_eq!(mentions, &["@ann:x.org", "@bob:x.org"]);
    assert_eq!(
        formatted.as_deref(),
        Some(
            "<p>hi <a href=\"https://matrix.to/#/@ann:x.org\">Ann</a> and <a href=\"https://matrix.to/#/@bob:x.org\">Bob</a>!</p>"
        )
    );
}

#[test]
fn a_reply_is_cleared_before_sending() {
    let mut c = composer();
    c.start_reply(ReplyTarget {
        event_id: "$t".into(),
        name: "Ann".into(),
        body: "q".into(),
    });
    c.draft = "answer".into();
    let out = c.submit();
    assert!(matches!(&out[..], [Intent::Reply { to, .. }] if to == "$t"));
    assert!(c.reply_target().is_none());
}

#[test]
fn editing_stashes_the_draft_and_saving_restores_it_before_the_edit_is_sent() {
    let mut c = composer();
    c.draft = "half written".into();
    c.on_input(0);
    c.start_edit("$m", "old text");
    assert_eq!(c.draft, "old text");
    assert_eq!(c.editing(), Some("$m"));
    c.draft = "new text".into();
    c.on_input(1);
    // The edit text never reaches storage while editing.
    assert_eq!(c.saved_draft("!r:x"), Some("half written"));
    let out = c.submit();
    assert!(
        matches!(out.last(), Some(Intent::Edit { id, body, .. }) if id == "$m" && body == "new text")
    );
    assert_eq!(
        c.draft, "half written",
        "the stash is back before the edit goes out"
    );
    assert!(c.editing().is_none());
}

#[test]
fn an_empty_edit_says_why() {
    let mut c = composer();
    c.start_edit("$m", "x");
    c.draft = "   ".into();
    assert_eq!(
        c.submit(),
        vec![Intent::Toast(
            "An edited message cannot be empty \u{2014} delete it instead.".into()
        )]
    );
    assert_eq!(c.editing(), Some("$m"), "still editing");
}

#[test]
fn starting_an_edit_keeps_an_existing_stash_and_drops_a_reply() {
    let mut c = composer();
    c.draft = "mine".into();
    c.start_edit("$a", "first");
    c.start_edit("$b", "second");
    c.start_reply(ReplyTarget {
        event_id: "$t".into(),
        name: "n".into(),
        body: "b".into(),
    });
    assert!(c.editing().is_none(), "a reply cancels the edit");
    assert_eq!(c.draft, "mine", "and the stash comes back");
    c.start_edit("$c", "third");
    assert!(c.reply_target().is_none(), "an edit drops the reply");
}

#[test]
fn escape_cancels_the_context_first_and_only_then_blurs() {
    let mut c = composer();
    c.start_edit("$m", "x");
    assert!(!c.escape(), "cancelled the edit, did not blur");
    assert!(c.escape(), "nothing left to cancel: blur");
}

#[test]
fn deleting_the_message_cancels_what_points_at_it() {
    let mut c = composer();
    c.start_reply(ReplyTarget {
        event_id: "$t".into(),
        name: "n".into(),
        body: "b".into(),
    });
    c.message_deleted("$t");
    assert!(c.reply_target().is_none());
    c.draft = "keep".into();
    c.start_edit("$m", "x");
    c.message_deleted("$m");
    assert!(c.editing().is_none());
    assert_eq!(c.draft, "keep");
}

#[test]
fn drafts_follow_the_room() {
    let mut c = composer();
    c.draft = "in room one".into();
    c.on_input(0);
    c.open("!two:x");
    assert_eq!(c.draft, "");
    c.draft = "in room two".into();
    c.on_input(0);
    c.open("!r:x");
    assert_eq!(c.draft, "in room one");
    c.draft.clear();
    c.on_input(0);
    assert_eq!(c.saved_draft("!r:x"), None, "an empty draft is not kept");
    let _ = c.submit();
}

#[test]
fn typing_is_advertised_at_most_every_six_seconds_and_withdrawn_when_emptied() {
    let mut c = composer();
    c.draft = "a".into();
    assert_eq!(c.on_input(0), vec![Intent::Typing(true)]);
    c.draft = "ab".into();
    assert!(c.on_input(5_999).is_empty());
    assert_eq!(c.on_input(6_000), vec![Intent::Typing(true)]);
    c.draft = " ".into();
    assert!(c.on_input(6_001).is_empty(), "a lone space is non-empty");
    c.draft.clear();
    assert_eq!(c.on_input(6_002), vec![Intent::Typing(false)]);
    assert!(c.on_input(6_003).is_empty());
    c.draft = "x".into();
    c.on_input(7_000);
    c.draft = "x".into();
    let out = c.submit();
    assert_eq!(
        out[0],
        Intent::Typing(false),
        "sending withdraws a standing advertisement"
    );
}

#[test]
fn mention_list_ranks_wraps_and_picks() {
    let mut c = composer();
    c.set_draft("hello @");
    c.refresh_mentions();
    let list = c.mention_list().expect("open");
    assert_eq!(list.items.len(), 2);
    c.mention_move(1);
    assert_eq!(c.mention_list().unwrap().active, 1);
    c.mention_move(1);
    assert_eq!(c.mention_list().unwrap().active, 0, "wraps");
    c.mention_move(-1);
    assert_eq!(c.mention_list().unwrap().active, 1);
    assert!(c.mention_pick_active());
    assert_eq!(c.draft, "hello @Bob ");
    assert!(c.mention_list().is_none());
    assert!(!c.mention_pick_active());
}

#[test]
fn user_card_mention_inserts_with_a_space_when_needed() {
    let mut c = composer();
    c.set_draft("hi");
    c.insert_mention_of("@ann:x.org", "Ann");
    assert_eq!(c.draft, "hi @Ann ");
    let mut c = composer();
    c.insert_mention_of("@ann:x.org", "@ann:x.org");
    assert_eq!(c.draft, "@ann:x.org ");
}

fn file(name: &str, mime: &str, n: usize) -> PickedFile {
    PickedFile {
        name: name.into(),
        mimetype: mime.into(),
        bytes: Arc::new(vec![0; n]),
    }
}

#[test]
fn attachment_refusals_and_dialog_lines() {
    let mut c = composer();
    c.room = ("Room".into(), true);
    let big = file("x.bin", "application/octet-stream", 50 * 1024 * 1024 + 1);
    assert!(c.offer_files(vec![big]).is_empty());
    assert_eq!(
        c.status(),
        Some(("That file is too big (limit 50 MB).", true))
    );

    let out = c.offer_files(vec![file("", "image/png", 1234), file("b", "", 1)]);
    let [Intent::ConfirmAttachment(p)] = &out[..] else {
        panic!("{out:?}")
    };
    assert_eq!(p.title, "Send this picture?");
    assert_eq!(p.name, "pasted.png");
    assert_eq!(p.size_line, "1.2 KB \u{b7} PNG");
    assert_eq!(p.to, "To Room");
    assert_eq!(
        p.security,
        "\u{1f512} Encrypted before it leaves this device"
    );
    assert_eq!(
        p.also_picked.as_deref(),
        Some("Only this one of 2 files will be sent \u{2014} one at a time for now.")
    );
    let id = p.id;
    let sent = c.attachment_confirmed(id);
    assert!(matches!(&sent[..], [Intent::SendAttachment { name, .. }] if name == "pasted.png"));
    assert!(c.is_uploading());
    assert_eq!(c.status(), Some(("Sending pasted.png\u{2026}", false)));
    // A second pick while uploading.
    assert!(c.offer_files(vec![file("y", "", 1)]).is_empty());
    assert_eq!(
        c.status(),
        Some(("Still sending the last file\u{2026}", true))
    );
    c.upload_progress("pasted.png", 1, 3);
    assert_eq!(c.status(), Some(("Sending pasted.png\u{2026} 33%", false)));
    c.upload_finished(None);
    assert_eq!(c.status(), None);
    assert!(!c.is_uploading());
    // An empty file shows 0 B and keeps octet-stream.
    let out = c.offer_files(vec![file("a.bin", "application/octet-stream", 0)]);
    let [Intent::ConfirmAttachment(p)] = &out[..] else {
        panic!()
    };
    assert_eq!(p.size_line, "0 B \u{b7} OCTET-STREAM");
    assert_eq!(p.title, "Send this file?");
    c.attachment_cancelled(p.id);
    c.upload_finished(Some(""));
    assert_eq!(c.status(), Some(("Couldn't send that file.", true)));
    // Crypto unavailable refuses first.
    c.usable = false;
    c.offer_files(vec![file("z", "", 1)]);
    assert_eq!(
        c.status(),
        Some(("Sending isn't available in this session.", true))
    );
}

// ---- drawing ------------------------------------------------------------------------------

struct Ui {
    c: Composer,
    out: Vec<Intent>,
}

fn harness(c: Composer) -> egui_kittest::Harness<'static, Ui> {
    pa_kit::testing::harness_state(
        egui::vec2(420.0, 300.0),
        Ui { c, out: vec![] },
        |ui, app| {
            let panel = ui.max_rect();
            let o = app.c.show(ui, 0, panel);
            app.out.extend(o);
        },
    )
}

fn key(h: &mut egui_kittest::Harness<'_, Ui>, k: Key, m: Modifiers) {
    h.event(Event::Key {
        key: k,
        physical_key: Some(k),
        pressed: true,
        repeat: false,
        modifiers: m,
    });
    h.event(Event::Key {
        key: k,
        physical_key: Some(k),
        pressed: false,
        repeat: false,
        modifiers: m,
    });
    h.run();
}

fn type_text(h: &mut egui_kittest::Harness<'_, Ui>, t: &str) {
    h.event(Event::Text(t.into()));
    h.run();
}

fn focused(h: &mut egui_kittest::Harness<'_, Ui>) {
    h.state_mut().c.focus();
    h.run();
    h.run();
}

#[test]
fn enter_in_the_box_sends_and_shift_enter_breaks_the_line() {
    let mut h = harness(composer());
    focused(&mut h);
    type_text(&mut h, "hello");
    key(&mut h, Key::Enter, Modifiers::SHIFT);
    type_text(&mut h, "again");
    assert_eq!(h.state().c.draft, "hello\nagain");
    key(&mut h, Key::Enter, Modifiers::NONE);
    let sends: Vec<&Intent> = h
        .state()
        .out
        .iter()
        .filter(|i| matches!(i, Intent::Send { .. }))
        .collect();
    assert_eq!(sends.len(), 1, "{:?}", h.state().out);
    assert!(matches!(sends[0], Intent::Send { body, .. } if body == "hello\nagain"));
    assert_eq!(h.state().c.draft, "");
    assert!(h.state().out.contains(&Intent::Typing(true)));
}

#[test]
fn enter_does_not_send_an_uncommitted_ime_composition() {
    let mut h = harness(composer());
    focused(&mut h);
    type_text(&mut h, "ab");
    h.event(Event::Ime(egui::ImeEvent::Preedit {
        text: "kk".into(),
        active_range_chars: None,
    }));
    h.run();
    key(&mut h, Key::Enter, Modifiers::NONE);
    assert!(
        !h.state()
            .out
            .iter()
            .any(|i| matches!(i, Intent::Send { .. })),
        "Enter that arrives while composing must not send"
    );
}

#[test]
fn escape_cancels_a_reply_and_the_second_escape_blurs() {
    let mut c = composer();
    c.start_reply(ReplyTarget {
        event_id: "$t".into(),
        name: "Ann".into(),
        body: "what".into(),
    });
    let mut h = harness(c);
    focused(&mut h);
    assert!(h.query_by_label_contains("Replying to Ann").is_some());
    key(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.state().c.reply_target().is_none());
    assert!(h.query_by_label_contains("Replying to Ann").is_none());
    key(&mut h, Key::Escape, Modifiers::NONE);
    type_text(&mut h, "x");
    assert_eq!(
        h.state().c.draft,
        "",
        "blurred: the next key does not reach the box"
    );
}

#[test]
fn the_mention_list_owns_the_navigation_keys() {
    let mut h = harness(composer());
    focused(&mut h);
    type_text(&mut h, "hi @");
    assert!(h.state().c.mention_list().is_some());
    key(&mut h, Key::ArrowDown, Modifiers::NONE);
    key(&mut h, Key::Enter, Modifiers::NONE);
    assert_eq!(h.state().c.draft, "hi @Bob ");
    assert!(
        !h.state()
            .out
            .iter()
            .any(|i| matches!(i, Intent::Send { .. })),
        "Enter picked, it did not send"
    );
    // Escape closes the list and is consumed.
    type_text(&mut h, "@");
    assert!(h.state().c.mention_list().is_some());
    key(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.state().c.mention_list().is_none());
}

#[test]
fn buttons_are_named_and_the_edit_button_saves() {
    let mut c = composer();
    c.start_edit("$m", "old");
    let mut h = harness(c);
    h.run();
    assert!(h.query_by_label("Insert an emoji").is_some());
    assert!(h.query_by_label_contains("Send a file").is_some());
    h.get_by_label("Save the edit").click();
    h.run();
    assert!(
        h.state()
            .out
            .iter()
            .any(|i| matches!(i, Intent::Edit { id, body, .. } if id == "$m" && body == "old"))
    );
}

#[test]
fn an_unusable_composer_draws_nothing() {
    let mut c = composer();
    c.usable = false;
    let mut h = harness(c);
    h.run();
    assert!(h.query_by_label("Insert an emoji").is_none());
}
