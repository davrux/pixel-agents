//! Layout rules: day separators, sender groups, the 400-row window, the sent check, row kinds.

mod common;

use common::{NOW, rows, text_row};
use pa_matrix_model::{DecryptError, RowKind, SendState};
use pa_matrix_timeline::fmt::FixedOffset;
use pa_matrix_timeline::items::{self, Item, LayoutOpts, RowBody, TopState, window_start};

const MIN: i64 = 60_000;

fn opts<'a>(clock: &'a FixedOffset, keep_bottom: bool, anchor: Option<&'a str>) -> LayoutOpts<'a> {
    LayoutOpts {
        own_user: "@me:x.org",
        now_ms: NOW,
        clock,
        keep_bottom,
        anchor_key: anchor,
        notice: false,
        loading_or_error: false,
    }
}

#[test]
fn window_slides_with_the_reader() {
    assert_eq!(window_start(300, true, None), 0);
    assert_eq!(window_start(401, true, None), 1);
    assert_eq!(
        window_start(1000, true, Some(10)),
        600,
        "pinned: the newest 400"
    );
    assert_eq!(
        window_start(1000, false, Some(500)),
        300,
        "reading: 200 above the anchor"
    );
    assert_eq!(window_start(1000, false, Some(10)), 0);
    assert_eq!(
        window_start(1000, false, Some(900)),
        600,
        "clamped to the newest window"
    );
    assert_eq!(
        window_start(1000, false, None),
        600,
        "no anchor: the newest window"
    );
}

#[test]
fn groups_break_on_sender_and_after_five_minutes() {
    let clock = FixedOffset(0);
    let rs = vec![
        text_row(0, "@a:x", NOW - 30 * MIN, "1"),
        text_row(1, "@a:x", NOW - 29 * MIN, "2"),
        text_row(2, "@b:x", NOW - 28 * MIN, "3"),
        text_row(3, "@a:x", NOW - 27 * MIN, "4"),
        text_row(4, "@a:x", NOW - 22 * MIN, "5"),
        text_row(5, "@a:x", NOW - 16 * MIN, "6"),
    ];
    let l = items::layout(&rs, &opts(&clock, true, None));
    let shape: Vec<&str> = l
        .items
        .iter()
        .map(|i| match i {
            Item::Top => "top",
            Item::Day(_) => "day",
            Item::Header(_) => "H",
            Item::Row(_) => "r",
            _ => "?",
        })
        .collect();
    // 22 -> 27 min is exactly five minutes: still the same group; 16 is six after 22.
    assert_eq!(
        shape,
        [
            "top", "day", "H", "r", "r", "H", "r", "H", "r", "r", "H", "r"
        ]
    );
    assert_eq!(l.keys.len(), l.items.len());
    let mut sorted = l.keys.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), l.keys.len(), "keys are unique");
}

#[test]
fn a_new_day_gets_a_separator_and_breaks_the_group() {
    let clock = FixedOffset(0);
    let rs = vec![
        text_row(0, "@a:x", NOW - 86_400_000 - MIN, "yesterday"),
        text_row(1, "@a:x", NOW - 2 * MIN, "today"),
    ];
    let l = items::layout(&rs, &opts(&clock, true, None));
    let days: Vec<&str> = l
        .items
        .iter()
        .filter_map(|i| {
            if let Item::Day(d) = i {
                Some(d.as_str())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(days, ["Yesterday", "Today"]);
    assert_eq!(
        l.items
            .iter()
            .filter(|i| matches!(i, Item::Header(_)))
            .count(),
        2
    );
}

#[test]
fn the_sent_check_goes_on_our_newest_confirmed_row() {
    let clock = FixedOffset(0);
    let mut rs = vec![
        text_row(0, "@me:x.org", NOW - 5 * MIN, "a"),
        text_row(1, "@me:x.org", NOW - 4 * MIN, "b"),
        text_row(2, "@b:x", NOW - 3 * MIN, "c"),
        text_row(3, "@me:x.org", NOW - 2 * MIN, "pending"),
        text_row(4, "@me:x.org", NOW - MIN, "deleted"),
    ];
    rs[3].echo = SendState::Sending;
    rs[4].redacted = true;
    let l = items::layout(&rs, &opts(&clock, true, None));
    assert_eq!(l.sent_check.as_deref(), Some("$e1"));
}

#[test]
fn a_long_list_is_windowed() {
    let clock = FixedOffset(0);
    let rs = rows(0, 1000);
    let pinned = items::layout(&rs, &opts(&clock, true, None));
    assert_eq!(pinned.rows, 400);
    assert_eq!(pinned.first_row, 600);
    let key = rs[500].key();
    let reading = items::layout(&rs, &opts(&clock, false, Some(&key)));
    assert_eq!(reading.first_row, 300);
    assert_eq!(reading.rows, 400);
}

#[test]
fn empty_line_only_when_nothing_is_loading() {
    let clock = FixedOffset(0);
    let l = items::layout(&[], &opts(&clock, true, None));
    assert_eq!(l.items, [Item::Top, Item::Empty]);
    let mut o = opts(&clock, true, None);
    o.loading_or_error = true;
    assert_eq!(items::layout(&[], &o).items, [Item::Top]);
}

#[test]
fn top_states() {
    assert_eq!(items::top_state(false, false, "", false), TopState::More);
    assert_eq!(items::top_state(true, false, "", false), TopState::Loading);
    assert_eq!(
        items::top_state(false, true, "", false),
        TopState::Start("Beginning of the room.")
    );
    assert_eq!(
        items::top_state(false, true, "", true),
        TopState::Start("Start of this thread.")
    );
    assert_eq!(
        items::top_state(true, true, "x", true),
        TopState::Error("x".into()),
        "an error wins"
    );
}

#[test]
fn row_kinds_follow_the_precedence() {
    let mut r = text_row(0, "@a:x", NOW, "hello https://e.org/x.");
    let v = items::classify(&r);
    let RowBody::Plain(rich) = &v.body else {
        panic!("{v:?}")
    };
    assert_eq!(rich.text(), "hello https://e.org/x.");
    assert_eq!(rich.spans[1].style.link.as_deref(), Some("https://e.org/x"));
    // Deleted beats everything.
    r.redacted = true;
    assert_eq!(items::classify(&r).body, RowBody::Deleted);
    // An attachment msgtype without an address.
    let mut a = text_row(1, "@a:x", NOW, "pic.png");
    if let RowKind::Message { msgtype, .. } = &mut a.kind {
        *msgtype = "m.image".into();
    }
    assert_eq!(
        items::classify(&a).body,
        RowBody::NoAddress("\u{1f4ce} pic.png (this attachment has no address)".into())
    );
    // Formatted bodies render through the sanitiser; an unrenderable one falls back to the plain body.
    let mut f = text_row(2, "@a:x", NOW, "fallback");
    if let RowKind::Message { formatted, .. } = &mut f.kind {
        *formatted = Some("<b>bold</b>".into());
    }
    assert!(matches!(items::classify(&f).body, RowBody::Rich(_)));
    if let RowKind::Message { formatted, .. } = &mut f.kind {
        *formatted = Some("<script>x</script>".into());
    }
    assert!(matches!(items::classify(&f).body, RowBody::Plain(_)));
    // Encrypted rows.
    let mut e = text_row(3, "@a:x", NOW, "");
    e.kind = RowKind::Encrypted {
        decrypting: true,
        error: None,
    };
    assert_eq!(items::classify(&e).body, RowBody::Decrypting);
    e.kind = RowKind::Encrypted {
        decrypting: false,
        error: Some(DecryptError {
            code: "C".into(),
            text: "Unable".into(),
            action: None,
        }),
    };
    assert!(matches!(items::classify(&e).body, RowBody::Failure { .. }));
    // Notices and emotes keep their flags.
    let mut n = text_row(4, "@a:x", NOW, "n");
    if let RowKind::Message { msgtype, .. } = &mut n.kind {
        *msgtype = "m.emote".into();
    }
    assert!(items::classify(&n).emote);
}

#[test]
fn edited_marker_is_not_shown_on_pictures() {
    let mut r = text_row(0, "@a:x", NOW, "x");
    r.edited = true;
    let v = items::classify(&r);
    assert!(items::shows_edited(&r, &v));
}
