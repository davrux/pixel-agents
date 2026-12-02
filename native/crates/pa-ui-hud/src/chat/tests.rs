use super::*;
use pa_shared::commands::lookup;
use pa_wire::{ChatLine, ClientMsg};

fn now() -> Now {
    Now {
        mono_ms: 1000.0,
        epoch_ms: 0.0,
    }
}

fn cmd(name: &str, args: &str) -> Intent {
    Intent::Send(ClientMsg::Command {
        name: name.into(),
        args: args.into(),
    })
}

fn chat(text: &str) -> Intent {
    Intent::Send(ClientMsg::Chat { text: text.into() })
}

#[test]
fn slash_split() {
    assert_eq!(
        parse_slash("/Race  easy  now"),
        Some(Slash {
            name: "race".into(),
            args: "easy now".into()
        })
    );
    assert_eq!(parse_slash("hello"), None);
    assert_eq!(parse_slash("/"), None);
}

/// WIRE-43 (wire.md 3.10.1): help, the three client commands, the registry check, the admin gate.
#[test]
fn wire_43_routing_table() {
    let sys = |s: &str| Routed {
        system: vec![s.into()],
        intents: vec![],
    };
    let sent = |i: Intent| Routed {
        system: vec![],
        intents: vec![i],
    };
    let none = |s: &str| (s.to_owned(), false, true);
    let cases: Vec<((String, bool, bool), Routed)> = vec![
        (none("hello"), sent(chat("hello"))),
        (none("not a /command"), sent(chat("not a /command"))),
        (none("/race hard"), sent(cmd("race", "hard"))),
        (none("/RACE   stop  "), sent(cmd("race", "stop"))),
        (none("/race"), sent(cmd("race", ""))),
        (none("/season"), sent(cmd("season", ""))),
        (none("/afk"), sent(cmd("afk", ""))),
        (none("/users all"), sent(cmd("users", "all"))),
        (none("/ race x"), sent(cmd("race", "x"))),
        (
            none("/nosuch a"),
            sys("Unknown command: /nosuch. Try /help."),
        ),
        (none("/"), sys("Unknown command: /. Try /help.")),
        (none("/add bob secret"), sys("/add is for admins only.")),
        (none("/delete bob"), sys("/delete is for admins only.")),
        (
            none("/set-admin bob"),
            sys("/set-admin is for admins only."),
        ),
        (
            none("/remove-admin bob"),
            sys("/remove-admin is for admins only."),
        ),
        (none("/kick bob"), sys("/kick is for admins only.")),
        (none("/admin-site"), sys("/admin-site is for admins only.")),
        (
            ("/add bob secret".into(), true, true),
            sent(cmd("add", "bob secret")),
        ),
        (
            ("/delete bob".into(), true, true),
            sent(cmd("delete", "bob")),
        ),
        (
            ("/set-admin bob".into(), true, true),
            sent(cmd("set-admin", "bob")),
        ),
        (
            ("/remove-admin bob".into(), true, true),
            sent(cmd("remove-admin", "bob")),
        ),
        (("/kick bob".into(), true, true), sent(cmd("kick", "bob"))),
        (
            ("/admin-site".into(), true, true),
            sent(Intent::OpenAdminSite),
        ),
        (
            none("/reload"),
            Routed {
                system: vec!["Reloading\u{2026}".into()],
                intents: vec![Intent::Reload],
            },
        ),
        (
            ("/matrix".into(), false, false),
            sys("Still connecting \u{2014} try again in a moment."),
        ),
        (none("/matrix"), sent(Intent::OpenMatrix(None))),
        (
            none("/matrix @a:b.c"),
            sent(Intent::OpenMatrix(Some("@a:b.c".into()))),
        ),
        (none("/matrix @a:b:c"), sys("Usage: /matrix [@user:server]")),
        (none("/matrix a:b"), sys("Usage: /matrix [@user:server]")),
        (none("/matrix @a b:c"), sys("Usage: /matrix [@user:server]")),
    ];
    for ((line, admin, known), want) in cases {
        assert_eq!(route(&line, admin, known), want, "{line:?} admin={admin}");
    }
    // `help` is local, never sent, filtered by group, and worded as the TS words it.
    let user = route("/help", false, true);
    assert!(user.intents.is_empty());
    assert_eq!(
        user.system,
        [
            "Commands: /help, /race, /season, /afk, /users, /matrix, /reload. Use /help <command> for details."
        ]
    );
    let admin = route("/help", true, true);
    assert_eq!(admin.system[0].matches(", ").count(), 12);
    let race = lookup("race").unwrap();
    assert_eq!(
        route("/help /race", false, true).system,
        [format!("{} \u{2014} {}", race.usage, race.summary)]
    );
    assert_eq!(
        route("/help add", false, true).system,
        ["No such command: /add"]
    );
    assert_eq!(
        route("/help nosuch", true, true).system,
        ["No such command: /nosuch"]
    );
}

/// A chat line sent is the trimmed line, nothing else.
#[test]
fn submit_trims_clears_and_records_history() {
    let mut c = ChatState {
        input: "  hello there  ".into(),
        ..ChatState::default()
    };
    let out = c.submit(false, true, now());
    assert_eq!(out, vec![chat("hello there")]);
    assert_eq!(c.input, "");
    assert_eq!(c.history, ["hello there"]);
    // Whitespace only: nothing is sent or remembered, the input still clears.
    c.input = "   ".into();
    assert!(c.submit(false, true, now()).is_empty());
    assert_eq!(c.history.len(), 1);
    assert_eq!(c.input, "");
    // A local line lands in the log as a system line.
    c.input = "/nosuch".into();
    assert!(c.submit(false, true, now()).is_empty());
    let last = c.lines.back().unwrap();
    assert!(last.system);
    assert_eq!(last.text, "Unknown command: /nosuch. Try /help.");
}

/// UI-53: the 200 UTF-16 unit cap, with surrogate pairs.
#[test]
fn chat_input_cap_counts_utf16_units() {
    let cut = |s: String| {
        let mut c = ChatState {
            input: s,
            ..ChatState::default()
        };
        c.clamp_input();
        c.input
    };
    let a = "a".repeat(250);
    assert_eq!(cut(a).chars().count(), 200);
    // 199 units + a pair: the pair would be unit 200 and 201, so it is refused whole.
    let s = format!("{}\u{1F600}", "a".repeat(199));
    assert_eq!(cut(s), "a".repeat(199));
    // 198 units + a pair fits exactly.
    let s = format!("{}\u{1F600}", "a".repeat(198));
    let kept = cut(s.clone());
    assert_eq!(kept, s);
    assert_eq!(utf16(&kept), 200);
    // Only pairs: 100 of them.
    let kept = cut("\u{1F600}".repeat(150));
    assert_eq!(kept.chars().count(), 100);
    assert_eq!(utf16(&kept), 200);
    // BMP characters outside ASCII are one unit each.
    assert_eq!(cut("\u{e4}".repeat(300)).chars().count(), 200);
}

fn utf16(s: &str) -> usize {
    s.encode_utf16().count()
}

#[test]
fn history_is_capped_at_100_and_skips_consecutive_duplicates() {
    let mut c = ChatState::default();
    for i in 0..105 {
        c.push_history(&format!("m{i}"));
    }
    assert_eq!(c.history.len(), 100);
    assert_eq!(c.history[0], "m5");
    c.push_history("m104");
    assert_eq!(c.history.len(), 100, "a repeat of the newest is not added");
    c.push_history("m103");
    assert_eq!(c.history.len(), 100);
    assert_eq!(c.history.last().unwrap(), "m103");
}

#[test]
fn the_log_keeps_120_lines() {
    let mut c = ChatState::default();
    for i in 0..130 {
        c.add_chat_line("a", &format!("{i}"), Some(60_000.0), false, now());
    }
    assert_eq!(c.lines.len(), LOG_MAX_LINES);
    assert_eq!(c.lines.front().unwrap().text, "10");
    c.add_system_line("sys", now());
    assert_eq!(c.lines.len(), LOG_MAX_LINES);
    assert_eq!(c.lines.front().unwrap().text, "11");
}

/// ui.md 8.2: the unread-dot rule over a scripted sequence.
#[test]
fn unread_dot_rules() {
    let mut c = ChatState::default();
    let hist = |ambient: bool, from: &str| ChatLine {
        from: from.into(),
        text: "t".into(),
        id: None,
        at: 60_000.0,
        ambient,
    };
    // Ambient lines and system lines never light it while the panel is closed.
    c.on_event(
        &ChatEvent::History(vec![hist(true, "Clock"), hist(true, "")]),
        now(),
    );
    assert!(!c.unread);
    c.on_event(&ChatEvent::System("joined".into()), now());
    assert!(!c.unread);
    c.on_event(
        &ChatEvent::Line {
            from: "Talking object".into(),
            text: "hi".into(),
            at: None,
            ambient: true,
        },
        now(),
    );
    assert!(!c.unread);
    // A history replay with a real line lights it (the panel starts closed), and a missing
    // sender reads `?`.
    c.on_event(
        &ChatEvent::History(vec![hist(true, "x"), hist(false, "")]),
        now(),
    );
    assert!(c.unread);
    assert_eq!(c.lines.back().unwrap().from, "?");
    // Opening clears it; lines while open do not set it; closing and a new line do.
    c.open_panel(now());
    assert!(!c.unread && c.open && c.want_focus);
    c.add_chat_line("a", "b", None, false, now());
    assert!(!c.unread);
    c.close_panel();
    c.add_chat_line("a", "b", None, true, now());
    assert!(!c.unread);
    c.add_chat_line("a", "b", None, false, now());
    assert!(c.unread);
}

#[test]
fn idle_fade_is_eight_seconds_after_activity() {
    let mut c = ChatState::default();
    let t0 = Now {
        mono_ms: 1000.0,
        epoch_ms: 0.0,
    };
    c.bump(t0);
    assert_eq!(c.active_until, 9000.0);
    assert_eq!(c.opacity_target(8999.0, false), 1.0);
    assert_eq!(c.opacity_target(9000.0, false), IDLE_OPACITY);
    assert_eq!(
        c.opacity_target(50_000.0, true),
        1.0,
        "hover or focus forces it"
    );
    c.open = true;
    assert_eq!(c.fade_in_ms(1000.0), Some(8000.0));
    assert_eq!(c.fade_in_ms(9000.0), None);
}

#[test]
fn local_clock_stamps_lines() {
    let mut c = ChatState {
        local_hhmm: |ms| {
            let (h, m) = utc_hhmm(ms);
            ((h + 2) % 24, m)
        },
        ..Default::default()
    };
    let t = Now {
        mono_ms: 0.0,
        epoch_ms: 23.0 * 3_600_000.0 + 5.0 * 60_000.0,
    };
    c.add_chat_line("a", "x", None, false, t);
    assert_eq!(
        c.lines[0].ts, "01:05",
        "a line without `at` is stamped with now"
    );
    c.add_chat_line("a", "x", Some(3_600_000.0 * 10.0), false, t);
    assert_eq!(c.lines[1].ts, "12:00");
    // The TS prints NaN:NaN for a time `Date` cannot hold (DEV-HUD-2); here it reads as now.
    c.add_chat_line("a", "x", Some(f64::NAN), false, t);
    assert_eq!(c.lines[2].ts, "01:05");
    c.add_chat_line("a", "x", Some(1e300), false, t);
    assert_eq!(c.lines[3].ts, "01:05");
}

#[test]
fn history_navigation_keeps_the_draft() {
    let mut c = ChatState::default();
    c.push_history("one");
    c.push_history("two");
    c.input = "dra".into();
    c.nav_history(-1);
    assert_eq!(c.input, "two");
    c.nav_history(-1);
    assert_eq!(c.input, "one");
    c.nav_history(-1);
    assert_eq!(c.input, "one", "clamped at the oldest");
    c.nav_history(1);
    c.nav_history(1);
    assert_eq!(c.input, "dra", "past the newest the draft returns");
    c.nav_history(1);
    assert_eq!(c.input, "dra", "ignored when not browsing");
}

#[test]
fn escape_clears_and_leaves_history() {
    let mut c = ChatState::default();
    c.push_history("one");
    c.input = "x".into();
    c.nav_history(-1);
    c.escape();
    assert_eq!((c.input.as_str(), c.hist_idx), ("", -1));
}
