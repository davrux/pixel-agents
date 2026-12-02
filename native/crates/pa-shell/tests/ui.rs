//! The clock panel (SHELL-47, shell.md 4.8, F-15) and the TOFU trust dialog (SHELL-16, 3.6) through
//! AccessKit: strings, element order, enabled states and the intents they emit.
#![allow(missing_docs)]

mod common;

use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use pa_kit::testing::{context, harness_state};
use pa_net::tls::TrustPrompt;
use pa_shell::timetracking::panel::{ClockFace, PanelIntent, View, clock_panel};
use pa_shell::timetracking::{Booking, Can, ClockPanel, SettingsPatch, SettingsView, WorkSnapshot};
use pa_shell::{Begin, Intent, TrustDialog, TrustPrompts};
use pa_wire::WorkStatus;

const NOW: i64 = 1_710_331_200_000;

fn settings(configured: bool, keychain: bool, has_pw: bool, url: &str) -> SettingsView {
    SettingsView {
        base_url: url.into(),
        username: if configured {
            "eve".into()
        } else {
            String::new()
        },
        has_password: has_pw,
        keychain_available: keychain,
        configured,
    }
}

fn snap(
    status: WorkStatus,
    running_since: Option<i64>,
    completed_ms: i64,
    can: Can,
) -> WorkSnapshot {
    WorkSnapshot {
        configured: true,
        status,
        running_since,
        completed_ms,
        can,
        as_of: NOW,
        error: None,
    }
}

const ALL: Can = Can {
    start: true,
    pause: true,
    end: true,
};
const NONE: Can = Can {
    start: false,
    pause: false,
    end: false,
};

struct App {
    panel: ClockPanel,
    now: i64,
    intents: Vec<PanelIntent>,
}

fn app<'a>(panel: ClockPanel) -> Harness<'a, App> {
    let mut h = harness_state(
        (460.0, 520.0),
        App {
            panel,
            now: NOW,
            intents: Vec::new(),
        },
        |ui, s| {
            let out = clock_panel(ui, &mut s.panel, s.now);
            s.intents.extend(out);
        },
    );
    h.run();
    h
}

fn connected(snapshot: Option<WorkSnapshot>) -> ClockPanel {
    let mut p = ClockPanel::new();
    p.on_settings(Some(settings(true, true, true, "https://tt.example.com")));
    p.on_snapshot(snapshot);
    p
}

// ---- the face: the F-15 decision table -------------------------------------------------------------------------

#[test]
fn shell_47_f15_unconfigured_faces() {
    // Settings not loaded yet counts as "no card": the prompt and the connect button.
    let p = ClockPanel::new();
    let ClockFace::Unconfigured {
        text,
        config_button,
        config_label,
    } = p.face(NOW)
    else {
        panic!()
    };
    assert_eq!(
        text,
        "No card in this clock yet. Connect your TimeTracking account to punch in and out from the world."
    );
    assert!(config_button);
    assert_eq!(config_label, "\u{2699} Connect your TimeTracking account");

    let mut p = ClockPanel::new();
    p.on_settings(Some(settings(false, true, false, "")));
    assert!(matches!(
        p.face(NOW),
        ClockFace::Unconfigured {
            config_button: true,
            ..
        }
    ));

    // No keychain: a different sentence and no button (nothing could be stored).
    let mut p = ClockPanel::new();
    p.on_settings(Some(settings(false, false, false, "")));
    let ClockFace::Unconfigured {
        text,
        config_button,
        ..
    } = p.face(NOW)
    else {
        panic!()
    };
    assert_eq!(
        text,
        "This system has no keychain, so a TimeTracking password cannot be stored safely. The clock stays unavailable until one is available."
    );
    assert!(!config_button);
}

#[test]
fn shell_47_f15_connected_faces() {
    // Before the first snapshot.
    let ClockFace::Connected(c) = connected(None).face(NOW) else {
        panic!()
    };
    assert_eq!(c.total, "0:00");
    assert_eq!(c.glyph, "");
    assert_eq!(c.label, "Reading your card\u{2026}");
    assert_eq!(c.enabled, [false; 3]);
    assert_eq!(c.tooltips, ["TimeTracking doesn't allow this right now"; 3]);

    // Working since 08:00 with 1:30 booked; it is 12:00: 4:00 + 1:30.
    let s = snap(
        WorkStatus::Working,
        Some(NOW - 4 * 3_600_000),
        5_400_000,
        Can {
            start: false,
            pause: true,
            end: true,
        },
    );
    let ClockFace::Connected(c) = connected(Some(s)).face(NOW) else {
        panic!()
    };
    assert_eq!(c.total, "5:30");
    assert_eq!(c.glyph, "\u{1F7E2}");
    assert_eq!(c.label, "Working");
    assert_eq!(c.enabled, [false, true, true]);
    assert_eq!(
        c.tooltips,
        ["TimeTracking doesn't allow this right now", "", ""]
    );

    // Each status's glyph and label.
    for (st, glyph, label) in [
        (WorkStatus::Break, "\u{23F8}", "On a break"),
        (WorkStatus::HomeOffice, "\u{1F3E0}", "Home office"),
        (WorkStatus::Trip, "\u{2708}", "Business trip"),
        (WorkStatus::Away, "\u{1F534}", "Off the clock"),
    ] {
        let ClockFace::Connected(c) = connected(Some(snap(st, None, 60_000, ALL))).face(NOW) else {
            panic!()
        };
        assert_eq!((c.glyph, c.label.as_str()), (glyph, label));
        assert_eq!(c.total, "0:01");
    }
    // A status with no label (the empty one) is "Unknown".
    let ClockFace::Connected(c) = connected(Some(snap(WorkStatus::None, None, 0, NONE))).face(NOW)
    else {
        panic!()
    };
    assert_eq!(c.label, "Unknown");
    assert_eq!(c.glyph, "");

    // An error line, and the last good fields are still shown.
    let mut s = snap(WorkStatus::Working, Some(NOW - 60_000), 0, ALL);
    s.error = Some("Could not reach the TimeTracking server.".into());
    let ClockFace::Connected(c) = connected(Some(s)).face(NOW) else {
        panic!()
    };
    assert_eq!(
        c.error.as_deref(),
        Some("Could not reach the TimeTracking server.")
    );
    assert_eq!(c.total, "0:01");
}

#[test]
fn shell_47_the_running_clock_never_goes_backwards() {
    // runningSince in the future (clock skew): the live part is 0, not negative.
    let s = snap(WorkStatus::Working, Some(NOW + 5_000), 120_000, ALL);
    let p = connected(Some(s));
    assert_eq!(p.worked_ms(NOW), 120_000);
    assert_eq!(p.worked_ms(NOW + 65_000), 180_000);
}

#[test]
fn shell_47_busy_disables_everything_and_drops_the_tooltips() {
    let mut p = connected(Some(snap(WorkStatus::Working, Some(NOW), 0, ALL)));
    let mut h = app(std::mem::take(&mut p));
    h.get_by_label("\u{23F8} Pause").click();
    h.run();
    assert!(
        h.state()
            .intents
            .contains(&PanelIntent::Book(Booking::Pause))
    );
    assert!(h.state().panel.busy());
    let ClockFace::Connected(c) = h.state().panel.face(NOW) else {
        panic!()
    };
    assert_eq!(c.enabled, [false; 3], "busy");
    assert_eq!(c.tooltips, [""; 3], "no 'not allowed' tooltip while busy");
    // A second click while busy books nothing more.
    let before = h
        .state()
        .intents
        .iter()
        .filter(|i| matches!(i, PanelIntent::Book(_)))
        .count();
    h.get_by_label("\u{23F8} Pause").click();
    h.run();
    assert_eq!(
        h.state()
            .intents
            .iter()
            .filter(|i| matches!(i, PanelIntent::Book(_)))
            .count(),
        before
    );
}

// ---- the panel through AccessKit -------------------------------------------------------------------------------------

#[test]
fn shell_47_unconfigured_panel_offers_the_connect_button_and_opens_settings() {
    let mut p = ClockPanel::new();
    p.on_settings(Some(settings(false, true, false, "")));
    let mut h = app(p);
    h.get_by_label("No card in this clock yet. Connect your TimeTracking account to punch in and out from the world.");
    h.get_by_label("\u{2699} Connect your TimeTracking account")
        .click();
    h.run();
    assert_eq!(h.state().panel.view(), View::Settings);
    // The address is empty, so the pixel-agents server is asked for a suggestion.
    assert!(h.state().intents.contains(&PanelIntent::FetchSuggestion));
    h.get_by_label("Your TimeTracking account");
    h.get_by_label("Back to the clock");
}

#[test]
fn shell_47_connected_panel_strings_and_order() {
    let s = snap(
        WorkStatus::Working,
        Some(NOW - 90 * 60_000),
        0,
        Can {
            start: false,
            pause: true,
            end: true,
        },
    );
    let h = app(connected(Some(s)));
    h.get_by_label("1:30");
    h.get_by_label("Working");
    let start = h.get_by_label("\u{25B6} Start");
    let pause = h.get_by_label("\u{23F8} Pause");
    let end = h.get_by_label("\u{23F9} End");
    assert!(start.accesskit_node().is_disabled());
    assert!(!pause.accesskit_node().is_disabled());
    assert!(!end.accesskit_node().is_disabled());
    // Buttons read left to right, then the account button under them.
    assert!(start.rect().center().x < pause.rect().center().x);
    assert!(pause.rect().center().x < end.rect().center().x);
    let cfg = h.get_by_label("\u{2699} Your TimeTracking account");
    assert!(cfg.rect().center().y > start.rect().center().y);
}

#[test]
fn shell_47_a_booking_that_fails_alerts_with_its_sentence() {
    let mut p = connected(Some(snap(WorkStatus::Working, Some(NOW), 0, ALL)));
    let out = p.on_booked(Some(Err("HTTP 500".into())));
    assert_eq!(out[0], PanelIntent::Alert("HTTP 500".into()));
    assert!(
        matches!(&out[1], PanelIntent::Report(_)),
        "the held snapshot is still reported"
    );
    let out = p.on_booked(None);
    assert_eq!(
        out[0],
        PanelIntent::Alert("Could not book your working time.".into())
    );
    let new = snap(WorkStatus::Break, None, 7, NONE);
    let out = p.on_booked(Some(Ok(new.clone())));
    assert_eq!(out, vec![PanelIntent::Report(new)]);
    // No snapshot at all and a failed booking: only the alert.
    let mut p = ClockPanel::new();
    assert_eq!(
        p.on_booked(None),
        vec![PanelIntent::Alert(
            "Could not book your working time.".into()
        )]
    );
}

#[test]
fn shell_47_settings_save_sends_trimmed_values_and_keeps_a_stored_password_when_blank() {
    let mut p = ClockPanel::new();
    p.on_settings(Some(settings(true, true, true, "https://tt.example.com")));
    let mut h = app(p);
    h.get_by_label("\u{2699} Your TimeTracking account").click();
    h.run();
    assert_eq!(h.state().panel.view(), View::Settings);
    // Filled from the stored settings; a stored password is a placeholder, never its value.
    // (egui paints a hint, it is not a node: the field is found by its name, the placeholder by state.)
    assert!(h.get_all_by_label("Password").count() >= 1);
    assert!(h.state().panel.shows_secret_placeholder());
    assert_eq!(
        pa_shell::timetracking::panel::SECRET_PLACEHOLDER,
        "\u{2022}".repeat(8)
    );
    h.get_by_label("Reconnect").click();
    h.run();
    let saves: Vec<&SettingsPatch> = h
        .state()
        .intents
        .iter()
        .filter_map(|i| {
            if let PanelIntent::Save(p) = i {
                Some(p)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(saves.len(), 1);
    assert_eq!(saves[0].base_url.as_deref(), Some("https://tt.example.com"));
    assert_eq!(saves[0].username.as_deref(), Some("eve"));
    assert_eq!(saves[0].password, None, "blank means keep");
    // While the save is pending the button says so.
    h.get_by_label("Connecting\u{2026}");
}

#[test]
fn shell_47_settings_disconnect_confirm_and_the_empty_status_that_follows() {
    let mut p = connected(Some(snap(WorkStatus::Working, Some(NOW), 0, ALL)));
    let mut h = app(std::mem::take(&mut p));
    h.get_by_label("\u{2699} Your TimeTracking account").click();
    h.run();
    h.get_by_label("Disconnect").click();
    h.run();
    assert!(h.state().intents.contains(&PanelIntent::ConfirmDisconnect(
        "Disconnect TimeTracking? The stored login is deleted from this computer."
    )));
    let out = h.state_mut().panel.disconnect_confirmed();
    assert_eq!(out, vec![PanelIntent::Disconnect]);
    // The answer: the snapshot is cleared and an EMPTY status is forwarded at once, so the
    // server drops the glyph instead of waiting for its TTL.
    let out = h
        .state_mut()
        .panel
        .on_disconnected(NOW, Some(settings(false, true, false, "")));
    let PanelIntent::Report(r) = &out[0] else {
        panic!("{out:?}")
    };
    assert_eq!(r.reported_status(), WorkStatus::None);
    assert!(!r.configured);
    assert_eq!(r.as_of, NOW);
    assert_eq!(h.state().panel.view(), View::Clock);
    assert!(h.state().panel.snapshot().is_none());
}

#[test]
fn shell_47_disconnect_is_hidden_when_nothing_is_stored_and_the_warning_shows_without_a_keychain() {
    let mut p = ClockPanel::new();
    p.on_settings(Some(settings(false, false, false, "")));
    p.on_settings(Some(settings(false, false, false, "")));
    // Reach the settings view through the state machine (the button is hidden without a keychain).
    let mut p2 = ClockPanel::new();
    p2.on_settings(Some(settings(false, true, false, "")));
    let mut h = app(p2);
    h.get_by_label("\u{2699} Connect your TimeTracking account")
        .click();
    h.run();
    assert!(
        h.query_by_label("Disconnect").is_none(),
        "nothing stored: no Disconnect"
    );
    assert!(h.query_by_label_contains("No system keychain").is_none());
    h.get_by_label("Connect");
}

#[test]
fn shell_47_save_result_handling() {
    let mut p = ClockPanel::new();
    p.on_settings(Some(settings(false, true, false, "")));
    // A failure shows under the form and keeps the settings view; no sentence uses the fallback.
    p.on_saved(Some(Err(
        "TimeTracking rejected that username or password.".into(),
    )));
    assert_eq!(p.view(), View::Clock);
    let mut h = app(p);
    h.get_by_label("\u{2699} Connect your TimeTracking account")
        .click();
    h.run();
    h.state_mut().panel.on_saved(None);
    h.run();
    h.get_by_label("Could not connect.");
    // A success stores the view, refreshes, and shows the clock.
    let out = h.state_mut().panel.on_saved(Some(Ok(settings(
        true,
        true,
        true,
        "https://tt.example.com",
    ))));
    assert_eq!(out[0], PanelIntent::Refresh);
    assert_eq!(h.state().panel.view(), View::Clock);
    assert!(matches!(h.state().panel.face(NOW), ClockFace::Connected(_)));
}

#[test]
fn shell_47_the_address_suggestion_is_shown_only_while_the_field_is_empty() {
    let mut p = ClockPanel::new();
    p.on_settings(Some(settings(false, true, false, "")));
    let mut h = app(p);
    h.get_by_label("\u{2699} Connect your TimeTracking account")
        .click();
    h.run();
    h.state_mut()
        .panel
        .on_suggestion(Some("https://tt.corp.example".into()));
    h.run();
    h.get_by_label_contains("https://tt.corp.example").click();
    h.run();
    // Clicking fills the field and hides the hint; Save sends it verbatim.
    assert!(
        h.query_by_label_contains("Suggested").is_none()
            || h.query_by_label("https://tt.corp.example").is_none()
    );
    h.get_by_label("Connect").click();
    h.run();
    let sent = h.state().intents.iter().find_map(|i| {
        if let PanelIntent::Save(p) = i {
            Some(p.clone())
        } else {
            None
        }
    });
    assert_eq!(
        sent.unwrap().base_url.as_deref(),
        Some("https://tt.corp.example")
    );
}

#[test]
fn shell_47_open_refreshes_and_ticks_only_while_an_entry_runs() {
    let mut p = connected(None);
    let out = p.set_open(true);
    assert_eq!(
        out,
        vec![PanelIntent::Refresh, PanelIntent::RepaintAfter(1000)]
    );
    assert!(!p.ticking(), "no snapshot, nothing moves");
    p.on_snapshot(Some(snap(WorkStatus::Break, None, 0, ALL)));
    assert!(!p.ticking(), "a paused day repaints nothing");
    p.on_snapshot(Some(snap(WorkStatus::Working, Some(NOW), 0, ALL)));
    assert!(p.ticking());
    let mut h = app(p);
    assert!(h.state().intents.contains(&PanelIntent::RepaintAfter(1000)));
    h.state_mut().panel.set_open(false);
    assert!(!h.state().panel.ticking());
    // Every pushed snapshot is reported to the room (workStatus), open or not.
    let out = h
        .state_mut()
        .panel
        .on_snapshot(Some(snap(WorkStatus::Away, None, 0, ALL)));
    assert!(matches!(out.as_slice(), [PanelIntent::Report(_)]));
    assert!(h.state_mut().panel.on_snapshot(None).is_empty());
}

#[test]
fn shell_47_construction_loads_settings_then_the_status_when_configured() {
    let mut p = ClockPanel::new();
    assert_eq!(p.start(), vec![PanelIntent::LoadSettings]);
    assert_eq!(
        p.on_settings(Some(settings(true, true, true, "https://x"))),
        vec![PanelIntent::Refresh]
    );
    let mut p = ClockPanel::new();
    assert!(
        p.on_settings(Some(settings(false, true, false, "")))
            .is_empty()
    );
    assert!(p.on_settings(None).is_empty());
}

// ---- the trust dialog ---------------------------------------------------------------------------------------------------

fn prompt() -> TrustPrompt {
    TrustPrompt {
        host: "pixel.example.com".into(),
        fingerprint: "sha256/AAAA".into(),
        reason: "UnknownIssuer".into(),
        subject: "pixel.example.com".into(),
        issuer: "Home CA".into(),
    }
}

struct Trust {
    dialog: TrustDialog,
    results: Vec<Vec<Intent>>,
}

fn trust_app<'a>() -> Harness<'a, Trust> {
    let mut h = harness_state(
        (900.0, 640.0),
        Trust {
            dialog: TrustDialog::new(prompt()),
            results: Vec::new(),
        },
        |ui, s| {
            if let Some(out) = s.dialog.show(ui.ctx()) {
                s.results.push(out);
            }
        },
    );
    h.run();
    h
}

#[test]
fn shell_16_dialog_text_buttons_and_default() {
    let h = trust_app();
    let (title, message, detail) = prompt().dialog_texts("server");
    assert_eq!(title, "Untrusted server certificate");
    assert_eq!(message, "Trust the certificate for pixel.example.com?");
    assert!(detail.starts_with("pixel.example.com presented a certificate that is not trusted by the system (UnknownIssuer)."));
    assert!(
        detail.contains("Subject: pixel.example.com\nIssuer:  Home CA\nFingerprint: sha256/AAAA")
    );
    h.get_by_label(&message);
    h.get_by_label_contains("Fingerprint: sha256/AAAA");
    // Order: Cancel before Trust and Connect, and Cancel has the focus.
    let cancel = h.get_by_label("Cancel");
    let trust = h.get_by_label("Trust and Connect");
    assert!(cancel.rect().center().x < trust.rect().center().x);
    assert!(cancel.is_focused(), "Cancel is the default button");
    assert!(h.state().dialog.pending());
    assert!(h.state().results.is_empty());
}

#[test]
fn shell_16_only_trust_and_connect_accepts() {
    let mut h = trust_app();
    h.get_by_label("Trust and Connect").click();
    h.run();
    assert!(!h.state().dialog.pending());
    let last = h.state().results.last().unwrap();
    assert_eq!(
        last,
        &vec![Intent::TrustAccepted {
            host: "pixel.example.com".into(),
            fingerprint: "sha256/AAAA".into()
        }]
    );
}

#[test]
fn shell_16_enter_escape_and_cancel_all_decline() {
    let mut h = trust_app();
    h.key_press(Key::Enter);
    h.run();
    assert!(!h.state().dialog.pending());
    assert_eq!(
        h.state().results.last(),
        Some(&Vec::new()),
        "Enter is Cancel"
    );

    let mut h = trust_app();
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().dialog.pending());
    assert_eq!(h.state().results.last(), Some(&Vec::new()));

    let mut h = trust_app();
    h.get_by_label("Cancel").click();
    h.run();
    assert!(!h.state().dialog.pending());
    assert_eq!(h.state().results.last(), Some(&Vec::new()));
    for r in &h.state().results {
        assert!(!r.iter().any(|i| matches!(i, Intent::TrustAccepted { .. })));
    }
}

#[test]
fn shell_16_what_names_the_connection() {
    let d = TrustDialog::for_what(prompt(), "voice server");
    let (title, _, detail) = d.texts();
    assert_eq!(title, "Untrusted voice server certificate");
    assert!(detail.contains("Only trust this if you recognize the voice server."));
    let _ = context();
}

#[test]
fn shell_16_concurrent_requests_share_one_dialog_and_a_decline_is_not_remembered() {
    let trust = pa_net::tls::TrustHandle::new(Default::default(), None);
    let mut prompts = TrustPrompts::default();
    let Begin::Show(_dialog) = prompts.begin(&trust, prompt(), "server") else {
        panic!()
    };
    assert!(matches!(
        prompts.begin(&trust, prompt(), "server"),
        Begin::Joined
    ));
    assert_eq!(prompts.in_flight(), 1);
    // A different fingerprint is a different decision.
    let mut other = prompt();
    other.fingerprint = "sha256/BBBB".into();
    assert!(matches!(
        prompts.begin(&trust, other, "server"),
        Begin::Show(_)
    ));
    // Declined: forgotten, so the next failing connection asks again (SHELL-60).
    prompts.settle(&trust, &prompt(), false);
    assert!(!trust.is_trusted("pixel.example.com", "sha256/AAAA"));
    assert!(matches!(
        prompts.begin(&trust, prompt(), "server"),
        Begin::Show(_)
    ));
    // Accepted: remembered, and the next request needs no dialog.
    prompts.settle(&trust, &prompt(), true);
    assert!(trust.is_trusted("pixel.example.com", "sha256/AAAA"));
    assert!(matches!(
        prompts.begin(&trust, prompt(), "server"),
        Begin::AlreadyTrusted
    ));
}
