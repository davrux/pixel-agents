//! Pictures of this crate's surfaces (the Mumble window and the Audio popover) for
//! `native/scripts/ui-compare.sh`, which sets them beside the original client's.
//!
//!   cargo run -p pa-voice-ui --example ui_shots -- <out-dir> [shot ...]
//!
//! Every surface is drawn by the function the application calls, hosted as the application hosts
//! it, with the state `native/tools/ui-compare/shots/base.mts` gives the original (same channels,
//! same people, same devices). No window is opened and no server is contacted.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use pa_audio::{DeviceInfo, Devices};
use pa_kit::Dock;
use pa_kit::testing::{Cut, picture, run_pictures};
use pa_mumble::service::VoiceState;
use pa_mumble::{Channel, Roster, Settings, User};
use pa_voice_ui::{
    ActivityKind, ActivityLog, MumblePanel, MumblePanelState, MumbleView, Suggestion, Tab,
};

fn user(session: u32, name: &str, channel: u32) -> User {
    User {
        session,
        name: name.into(),
        channel,
        self_mute: false,
        self_deaf: false,
        mute: false,
        deaf: false,
        suppress: false,
        user_id: None,
        listening: vec![],
    }
}

fn channel(id: u32, parent: u32, name: &str, position: i32) -> Channel {
    Channel {
        id,
        parent,
        name: name.into(),
        description: None,
        position,
    }
}

struct Mumble {
    state: VoiceState,
    roster: Roster,
    log: ActivityLog,
    settings: Settings,
    devices: Devices,
    panel: MumblePanelState,
    muted: BTreeSet<String>,
    keychain: bool,
    suggestion: Option<Suggestion>,
    /// The window's width, px, when it is not the default (`pa-mb-win-w`).
    width: Option<f32>,
}

fn mumble(connected: bool) -> Mumble {
    let state = VoiceState {
        enabled: connected,
        suspended: false,
        connected,
        connecting: false,
        mic_on: false,
        deafened: false,
        mic_gain: 4.0,
        mic_threshold: 0.0,
        master: 1.0,
        channel: if connected { 1 } else { 0 },
        channel_name: if connected {
            "Office".into()
        } else {
            String::new()
        },
        registered: false,
        join_alerts: true,
        noise_filter: false,
        host: if connected {
            "mumble.example.org".into()
        } else {
            String::new()
        },
        error: None,
        notice: None,
        notice_hint: None,
        gave_up: false,
    };
    let roster = if connected {
        let mut ada = user(2, "Ada", 1);
        ada.self_mute = true;
        let mut grace = user(3, "Grace", 1);
        grace.self_mute = true;
        grace.self_deaf = true;
        Roster {
            channels: vec![
                channel(0, 0, "Root", 0),
                channel(1, 0, "Office", 0),
                channel(2, 0, "Meeting room", 1),
                channel(3, 2, "Side room", 0),
            ],
            users: vec![user(1, "tester", 1), ada, grace, user(4, "Linus", 2)],
            me: 1,
            ..Default::default()
        }
    } else {
        Roster::default()
    };
    let devices = if connected {
        Devices {
            inputs: vec![DeviceInfo {
                id: "in".into(),
                label: "Fake Default Audio Input".into(),
                is_default: true,
            }],
            outputs: vec![DeviceInfo {
                id: "out".into(),
                label: "Fake Default Audio Output".into(),
                is_default: true,
            }],
        }
    } else {
        Devices::default()
    };
    Mumble {
        state,
        roster,
        log: ActivityLog::default(),
        settings: Settings {
            host: if connected {
                "mumble.example.org".into()
            } else {
                String::new()
            },
            username: if connected {
                "tester".into()
            } else {
                String::new()
            },
            auto_connect: connected,
            ..Settings::default()
        },
        devices,
        panel: MumblePanelState::default(),
        muted: BTreeSet::new(),
        keychain: true,
        suggestion: None,
        width: None,
    }
}

/// The time every line of the original's log shows in these shots (the stage fixes it).
const LOG_TIME_MS: u64 = (13 * 3600 + 45 * 60) * 1000;

/// A log with a line of every kind, in the order the original's stage emits them.
fn full_log(m: &mut Mumble) {
    let t = LOG_TIME_MS;
    let log = &mut m.log;
    let s = |x: &str| Some(x.to_owned());
    log.push(t, "Hopper", ActivityKind::Joined, None, None, false);
    log.push(
        t,
        "Hopper",
        ActivityKind::Moved,
        s("Meeting room"),
        s("Office"),
        false,
    );
    log.push(t, "Hopper", ActivityKind::Muted, None, None, false);
    log.push(t, "Hopper", ActivityKind::Deafened, None, None, false);
    log.push(t, "Hopper", ActivityKind::Undeafened, None, None, false);
    log.push(t, "Hopper", ActivityKind::Unmuted, None, None, false);
    log.push(t, "Ada", ActivityKind::Muted, None, None, true);
    log.push(t, "Grace", ActivityKind::Deafened, None, None, true);
    log.push(
        t,
        "Grace",
        ActivityKind::Moved,
        s("Office"),
        s("Meeting room"),
        false,
    );
    log.push(t, "Linus", ActivityKind::Left, None, None, false);
}

/// Where the people are once the events behind [`full_log`] have happened: Hopper arrived in the
/// Office, Ada was muted and Grace deafened by an admin and sent to the Meeting room, Linus left.
fn after_full_log(m: &mut Mumble) {
    m.roster.users.retain(|u| u.session != 4);
    m.roster.users.push(user(5, "Hopper", 1));
    for u in &mut m.roster.users {
        match u.session {
            2 => u.mute = true,
            3 => {
                u.mute = true;
                u.deaf = true;
                u.channel = 2;
            }
            _ => {}
        }
    }
}

/// What the server answered when asked what may be done in the two other channels.
fn grant_listen(m: &mut Mumble) {
    for id in [2, 3] {
        m.roster.permissions.insert(id, 0x4 | 0x800);
    }
}

/// Ada hears the Meeting room and the Side room from the Office, and we hear the Meeting room.
fn stage_ears(m: &mut Mumble) {
    grant_listen(m);
    for u in &mut m.roster.users {
        match u.session {
            1 => u.listening = vec![2],
            2 => u.listening = vec![2, 3],
            _ => {}
        }
    }
}

fn mumble_shot(out: &Path, name: &str, mut m: Mumble) -> Result<(), String> {
    let width = m
        .width
        .unwrap_or(pa_kit::MUMBLE_DOCK.default_rem * pa_kit::tokens::REM);
    let volumes = BTreeMap::new();
    let muted = m.muted.clone();
    // A right docked window ends at the window's edge.
    picture(out, name, Cut::LikeReferenceRightAt(1600.0, 0.0), |ctx| {
        let view = MumbleView {
            state: &m.state,
            roster: &m.roster,
            log: &m.log,
            settings: &m.settings,
            user_volumes: &volumes,
            muted: &muted,
            devices: &m.devices,
            chosen_input: "",
            chosen_output: "",
            level: 0.0,
            keychain_available: m.keychain,
            password_stored: false,
            passphrase_stored: false,
            suggestion: m.suggestion.as_ref(),
            utc_offset_min: 0,
        };
        let mut dock = Dock {
            right: Some(width),
            ..Dock::default()
        };
        let panel = &mut m.panel;
        // As `App::show_voice_dock` hosts it: the dock says whether the window is compact.
        let compact = dock.right_compact(1600.0);
        panel.compact = compact;
        dock.show_right(ctx, |ui| {
            let _ = pa_kit::dock_panel(ui, "Mumble", compact, |ui| {
                let _ = MumblePanel::show(ui, &view, panel);
            });
        });
    })
}

fn audio_shot(out: &Path, name: &str) -> Result<(), String> {
    use pa_kit::tokens::REM;
    let view = pa_voice_ui::AudioView {
        settings: pa_voice_ui::AudioSettings::default(),
        devices: mumble(true).devices,
        level: 0.0,
        call_live: false,
        testing: false,
        test_failed: false,
    };
    // As `App::show_audio_popover` hosts it: a left popover under the bar.
    picture(
        out,
        name,
        Cut::LikeReferenceAt(0.75 * REM, 3.7 * REM),
        |ctx| {
            egui::Area::new(egui::Id::unique("pa-pop-audio"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(0.75 * REM, 3.7 * REM))
                .show(ctx, |ui| {
                    ui.set_width(24.0 * REM);
                    let _ = pa_kit::panel(ui, "Audio", true, |ui| {
                        let _ = pa_voice_ui::AudioSettingsPanel::show(ui, &view);
                    });
                });
        },
    )
}

/// How far the original's form had scrolled when its hotkey field was brought into view.
const HOTKEY_SCROLL: f32 = 3.0;

fn settings_open() -> Mumble {
    let mut m = mumble(true);
    m.panel.settings_open = true;
    m.panel.draft = pa_voice_ui::SettingsDraft::from_settings(&m.settings);
    m
}

impl Mumble {
    /// The form with no server typed, so the account's suggestion is offered.
    fn draft_host_blank(&mut self) {
        self.panel.draft.host.clear();
        self.suggestion = Some(Suggestion {
            host: "voice.example.org".into(),
            port: 64739,
            channel: Some("Lobby".into()),
        });
    }
}

fn main() {
    run_pictures(&mut [
        ("audio", &mut |out, name| audio_shot(out, name)),
        ("mumble-off", &mut |out, name| {
            mumble_shot(out, name, mumble(false))
        }),
        ("mumble-connected", &mut |out, name| {
            mumble_shot(out, name, mumble(true))
        }),
        ("mumble-activity", &mut |out, name| {
            let mut m = mumble(true);
            m.panel.tab = Tab::Activity;
            mumble_shot(out, name, m)
        }),
        ("mumble-activity-full", &mut |out, name| {
            let mut m = mumble(true);
            full_log(&mut m);
            m.panel.tab = Tab::Activity;
            mumble_shot(out, name, m)
        }),
        ("mumble-activity-empty", &mut |out, name| {
            let mut m = mumble(true);
            m.panel.tab = Tab::Activity;
            mumble_shot(out, name, m)
        }),
        ("mumble-activity-badge", &mut |out, name| {
            let mut m = mumble(true);
            full_log(&mut m);
            after_full_log(&mut m);
            mumble_shot(out, name, m)
        }),
        ("mumble-channel-menu", &mut |out, name| {
            let mut m = mumble(true);
            grant_listen(&mut m);
            m.panel.open_menu(2);
            mumble_shot(out, name, m)
        }),
        ("mumble-channel-menu-ear", &mut |out, name| {
            let mut m = mumble(true);
            stage_ears(&mut m);
            m.panel.open_menu(2);
            mumble_shot(out, name, m)
        }),
        ("mumble-ears", &mut |out, name| {
            let mut m = mumble(true);
            stage_ears(&mut m);
            mumble_shot(out, name, m)
        }),
        ("mumble-user-muted", &mut |out, name| {
            let mut m = mumble(true);
            m.muted.insert("Ada".into());
            mumble_shot(out, name, m)
        }),
        ("mumble-talking", &mut |out, name| {
            let mut m = mumble(true);
            m.roster.talking.insert(2);
            mumble_shot(out, name, m)
        }),
        ("mumble-note", &mut |out, name| {
            let mut m = mumble(true);
            m.state.notice =
                Some("Permission denied: you may not move users into Meeting room".into());
            mumble_shot(out, name, m)
        }),
        ("mumble-error", &mut |out, name| {
            let mut m = mumble(false);
            m.state.enabled = true;
            m.state.host = "mumble.example.org".into();
            m.state.error = Some("getaddrinfo ENOTFOUND mumble.example.org".into());
            mumble_shot(out, name, m)
        }),
        ("mumble-compact", &mut |out, name| {
            let mut m = mumble(true);
            stage_ears(&mut m);
            m.muted.insert("Ada".into());
            m.width = Some(380.0);
            mumble_shot(out, name, m)
        }),
        ("mumble-compact-activity", &mut |out, name| {
            let mut m = mumble(true);
            full_log(&mut m);
            m.panel.tab = Tab::Activity;
            m.width = Some(380.0);
            mumble_shot(out, name, m)
        }),
        ("mumble-compact-settings", &mut |out, name| {
            let mut m = settings_open();
            m.width = Some(380.0);
            mumble_shot(out, name, m)
        }),
        ("mumble-settings-end", &mut |out, name| {
            let mut m = settings_open();
            m.keychain = false;
            m.draft_host_blank();
            m.panel.scroll_settings_to(1.0e6);
            mumble_shot(out, name, m)
        }),
        ("mumble-settings-suggest", &mut |out, name| {
            let mut m = settings_open();
            m.keychain = false;
            m.draft_host_blank();
            mumble_shot(out, name, m)
        }),
        ("mumble-hotkey-recording", &mut |out, name| {
            let mut m = settings_open();
            m.panel.draft.rec_mic.focus_next = true;
            m.panel.scroll_settings_to(HOTKEY_SCROLL);
            mumble_shot(out, name, m)
        }),
        ("mumble-hotkey-set", &mut |out, name| {
            let mut m = settings_open();
            m.panel.draft.hotkey_mic = "Ctrl+Shift+M".into();
            m.panel.scroll_settings_to(HOTKEY_SCROLL);
            mumble_shot(out, name, m)
        }),
        ("mumble-settings", &mut |out, name| {
            let mut m = mumble(true);
            m.panel.settings_open = true;
            m.panel.draft = pa_voice_ui::SettingsDraft::from_settings(&m.settings);
            mumble_shot(out, name, m)
        }),
    ]);
}
