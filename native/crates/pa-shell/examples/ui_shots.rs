//! Pictures of this crate's surface, the Time Clock panel, for `native/scripts/ui-compare.sh`, which
//! sets them beside the original client's.
//!
//!   cargo run -p pa-shell --example ui_shots -- <out-dir> [shot ...]
//!
//! The panel is drawn by the function the application calls (`clock_popover`), with the state
//! `native/tools/ui-compare/shots/shell.mts` gives the original (same settings, same snapshot).
//! No window is opened and no server is contacted.

use std::path::Path;

use pa_kit::testing::{Cut, picture, run_pictures};
use pa_shell::timetracking::panel::{ClockPanel, clock_popover};
use pa_shell::timetracking::{Can, SettingsView, WorkSnapshot};
use pa_wire::WorkStatus;

const NOW: i64 = 1_800_000_000_000;
const MIN: i64 = 60_000;

fn settings(configured: bool, keychain: bool) -> SettingsView {
    SettingsView {
        base_url: if configured {
            "https://tt.example.com".into()
        } else {
            String::new()
        },
        username: if configured {
            "tester".into()
        } else {
            String::new()
        },
        has_password: configured,
        keychain_available: keychain,
        configured,
    }
}

fn snap(
    status: WorkStatus,
    completed_min: i64,
    running: bool,
    can: Can,
    error: Option<&str>,
) -> WorkSnapshot {
    WorkSnapshot {
        configured: true,
        status,
        running_since: running.then_some(NOW),
        completed_ms: completed_min * MIN,
        can,
        as_of: NOW,
        error: error.map(str::to_owned),
    }
}

const ALL: Can = Can {
    start: true,
    pause: true,
    end: true,
};

/// A panel as the shell hands it over: settings answered, then the snapshot if there is one.
fn panel(s: SettingsView, snapshot: Option<WorkSnapshot>) -> ClockPanel {
    let mut p = ClockPanel::new();
    let _ = p.start();
    let _ = p.on_settings(Some(s));
    let _ = p.on_snapshot(snapshot);
    let _ = p.set_open(true);
    p
}

fn shot(out: &Path, name: &str, mut p: ClockPanel) -> Result<(), String> {
    // A right popover ends 0.75 rem inside the window's edge and hangs 3.7 rem down.
    picture(
        out,
        name,
        Cut::LikeReferenceAt(1600.0 - 0.75 * 20.0 - 484.0, 3.7 * 20.0),
        |ctx| {
            let _ = clock_popover(ctx, &mut p, NOW);
        },
    )
}

/// The settings view of `p`, reached the way a user reaches it (the gear button), after the server
/// answered the address suggestion or the save.
fn settings_view(
    out: &Path,
    name: &str,
    mut p: ClockPanel,
    suggestion: Option<&str>,
    error: Option<&str>,
) -> Result<(), String> {
    let _ = p.open_settings();
    if let Some(s) = suggestion {
        p.on_suggestion(Some(s.to_owned()));
    }
    if let Some(e) = error {
        let _ = p.on_saved(Some(Err(e.to_owned())));
    }
    shot(out, name, p)
}

fn main() {
    run_pictures(&mut [
        ("clock-unconfigured", &mut |o, n| {
            shot(o, n, panel(settings(false, true), None))
        }),
        ("clock-no-keychain", &mut |o, n| {
            shot(o, n, panel(settings(false, false), None))
        }),
        ("clock-loading", &mut |o, n| {
            shot(o, n, panel(settings(true, true), None))
        }),
        ("clock-unknown", &mut |o, n| {
            let none = Can {
                start: false,
                pause: false,
                end: false,
            };
            shot(
                o,
                n,
                panel(
                    settings(true, true),
                    Some(snap(WorkStatus::None, 0, false, none, None)),
                ),
            )
        }),
        ("clock-working", &mut |o, n| {
            let c = Can {
                start: false,
                pause: true,
                end: true,
            };
            shot(
                o,
                n,
                panel(
                    settings(true, true),
                    Some(snap(WorkStatus::Working, 187, true, c, None)),
                ),
            )
        }),
        ("clock-break", &mut |o, n| {
            let c = Can {
                start: true,
                pause: false,
                end: true,
            };
            shot(
                o,
                n,
                panel(
                    settings(true, true),
                    Some(snap(WorkStatus::Break, 270, false, c, None)),
                ),
            )
        }),
        ("clock-off", &mut |o, n| {
            let c = Can {
                start: true,
                pause: false,
                end: false,
            };
            shot(
                o,
                n,
                panel(
                    settings(true, true),
                    Some(snap(WorkStatus::Away, 480, false, c, None)),
                ),
            )
        }),
        ("clock-error", &mut |o, n| {
            let e = "TimeTracking did not answer. Check the server address and try again later.";
            shot(
                o,
                n,
                panel(
                    settings(true, true),
                    Some(snap(WorkStatus::Working, 60, false, ALL, Some(e))),
                ),
            )
        }),
        ("clock-settings-new", &mut |o, n| {
            settings_view(o, n, panel(settings(false, true), None), None, None)
        }),
        ("clock-settings-connected", &mut |o, n| {
            settings_view(
                o,
                n,
                panel(
                    settings(true, true),
                    Some(snap(WorkStatus::Working, 0, false, ALL, None)),
                ),
                None,
                None,
            )
        }),
        ("clock-settings-error", &mut |o, n| {
            settings_view(
                o,
                n,
                panel(
                    settings(true, true),
                    Some(snap(WorkStatus::Working, 0, false, ALL, None)),
                ),
                None,
                Some("Login failed: wrong username or password."),
            )
        }),
        ("clock-settings-suggest", &mut |o, n| {
            settings_view(
                o,
                n,
                panel(settings(false, true), None),
                Some("https://timetracking.acme.example"),
                None,
            )
        }),
    ]);
}
