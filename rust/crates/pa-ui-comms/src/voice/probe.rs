//! Probe only: the Mumble window held in a state the comparison tool names, with no server, no
//! sound device and no real configuration (`PIXEL_RS_PROBE` steps `mumble <variant> [modifiers]`).
//!
//! The service (`service.rs`) has no host to dial under the probe, so it reports nothing and its
//! events are not folded in (`Mumble::probe`); what the window shows is what is staged here, by
//! feeding the SAME events the service would send through the view model, which is also how the
//! activity log gets its lines. Nothing here touches protocol, network, session or audio code.

use bevy::prelude::*;
use pa_mumble::service::{MumbleEvent, VoiceState};
use pa_mumble::{Channel, Roster, User, perm};

use super::panel::{PanelState, Suggestion};
use super::service::Mumble;
use crate::audio_panel::{AudioPanel, DeviceEntry};

pub use crate::ProbeVoice;

/// 13:45 local on a fixed day: the log shows a time of day, which a capture cannot otherwise hold.
fn stamp() -> u64 {
    let offset = i64::from(chrono::Local::now().offset().local_minus_utc() / 60);
    (20_000 * 86_400_000_i64 + (13 * 60 + 45 - offset) * 60_000) as u64
}

fn user(session: u32, name: &str, channel: u32, f: impl FnOnce(&mut User)) -> User {
    let mut u = User {
        session,
        name: name.to_owned(),
        channel,
        self_mute: false,
        self_deaf: false,
        mute: false,
        deaf: false,
        suppress: false,
        user_id: None,
        listening: Vec::new(),
    };
    f(&mut u);
    u
}

fn channel(id: u32, parent: u32, name: &str, position: i32) -> Channel {
    Channel { id, parent, name: name.to_owned(), description: None, position }
}

fn state(enabled: bool, connected: bool, host: &str) -> VoiceState {
    VoiceState {
        enabled,
        suspended: false,
        connected,
        connecting: false,
        mic_on: false,
        deafened: false,
        mic_gain: 4.0,
        mic_threshold: 0.0,
        master: 1.0,
        channel: if connected { 1 } else { 0 },
        channel_name: if connected { "Office".into() } else { String::new() },
        registered: false,
        join_alerts: true,
        noise_filter: false,
        host: host.to_owned(),
        error: None,
        notice: None,
        notice_hint: None,
        gave_up: false,
    }
}

/// The roster the original's stub bridge syncs.
fn roster() -> Roster {
    Roster {
        channels: vec![
            channel(0, 0, "Root", 0),
            channel(1, 0, "Office", 0),
            channel(2, 0, "Meeting room", 1),
            channel(3, 2, "Side room", 0),
        ],
        users: vec![
            user(1, "tester", 1, |_| {}),
            user(2, "Ada", 1, |u| u.self_mute = true),
            user(3, "Grace", 1, |u| {
                u.self_mute = true;
                u.self_deaf = true;
            }),
            user(4, "Linus", 2, |_| {}),
        ],
        me: 1,
        ..Roster::default()
    }
}

/// Sends `ev` the way the service would, with the model's own bookkeeping.
fn feed(m: &mut Mumble, ev: MumbleEvent) {
    m.model.on_event(ev, stamp());
}

fn change(m: &mut Mumble, session: u32, f: impl FnOnce(&mut User)) {
    let mut r = m.model.roster.clone();
    let Some(i) = r.users.iter().position(|u| u.session == session) else { return };
    let before = r.users[i].clone();
    f(&mut r.users[i]);
    let after = r.users[i].clone();
    feed(m, MumbleEvent::UserChanged { before: Some(before), after });
    feed(m, MumbleEvent::Roster(r));
}

fn stage_activity(m: &mut Mumble) {
    let hopper = |ch: u32, f: &dyn Fn(&mut User)| {
        let mut u = user(5, "Hopper", ch, |_| {});
        f(&mut u);
        u
    };
    let mut r = m.model.roster.clone();
    let steps: Vec<User> = vec![
        hopper(2, &|_| {}),
        hopper(1, &|_| {}),
        hopper(1, &|u| u.self_mute = true),
        hopper(1, &|u| {
            u.self_mute = true;
            u.self_deaf = true;
        }),
        hopper(1, &|u| u.self_mute = true),
        hopper(1, &|_| {}),
    ];
    let mut before: Option<User> = None;
    for after in steps {
        feed(m, MumbleEvent::UserChanged { before: before.clone(), after: after.clone() });
        match r.users.iter().position(|u| u.session == 5) {
            Some(i) => r.users[i] = after.clone(),
            None => r.users.push(after.clone()),
        }
        feed(m, MumbleEvent::Roster(r.clone()));
        before = Some(after);
    }
    change(m, 2, |u| u.mute = true);
    change(m, 3, |u| u.deaf = true);
    // Grace moves to the meeting room while muted and deafened by the server.
    let mut r = m.model.roster.clone();
    let i = r.users.iter().position(|u| u.session == 3).unwrap_or(0);
    let b = r.users[i].clone();
    r.users[i].channel = 2;
    r.users[i].mute = true;
    let a = r.users[i].clone();
    feed(m, MumbleEvent::UserChanged { before: Some(b), after: a });
    feed(m, MumbleEvent::Roster(r.clone()));
    // Linus leaves.
    if let Some(i) = r.users.iter().position(|u| u.session == 4) {
        let gone = r.users.remove(i);
        feed(m, MumbleEvent::UserRemoved(gone));
        feed(m, MumbleEvent::Roster(r));
    }
}

fn grant_listen(m: &mut Mumble) {
    let mut r = m.model.roster.clone();
    for c in [2, 3] {
        r.permissions.insert(c, perm::ENTER | perm::LISTEN);
    }
    feed(m, MumbleEvent::Roster(r));
}

/// Applies a `mumble <variant> [modifier ...]` request: `devices` (the two device lists only), `off`, `connected`, `error`, then any of
/// `ears` `perm` `activity` `talk` `note` `compact` `blank` `nokeychain`.
pub fn apply(
    mut req: ResMut<ProbeVoice>,
    mumble: Option<ResMut<Mumble>>,
    mut st: ResMut<PanelState>,
    mut audio_panel: ResMut<AudioPanel>,
    mut panels: ResMut<pa_client_core::Panels>,
) {
    let Some(arg) = req.0.take() else { return };
    let Some(mut m) = mumble else {
        warn!("probe: no mumble service to stage");
        return;
    };
    let mut words = arg.split_whitespace();
    let variant = words.next().unwrap_or("connected");
    let mods: Vec<&str> = words.collect();
    let has = |w: &str| mods.contains(&w);

    let dev = |id: &str, label: &str| DeviceEntry { id: id.into(), label: label.into() };
    let inputs = vec![dev("fake-in", "Fake Default Audio Input")];
    let outputs = vec![dev("fake-out", "Fake Default Audio Output")];
    audio_panel.inputs = inputs.clone();
    audio_panel.outputs = outputs.clone();
    if variant == "devices" {
        // Only the device lists (the Audio popover); the Mumble window is left as it is.
        st.probe_devices = Some((inputs, outputs));
        return;
    }
    // Not connected: the original's stub hands the window no devices, so both selects are disabled
    // and show a dash (`fillSelect`).
    let live = !matches!(variant, "off" | "error");
    st.probe_devices = Some(if live { (inputs, outputs) } else { (Vec::new(), Vec::new()) });
    st.keychain_available = !has("nokeychain");
    st.width.probe_set(has("compact").then_some(380.0));
    st.probe_suggestion = has("blank").then(|| Suggestion {
        host: "voice.example.org".into(),
        port: 64739,
        channel: "Lobby".into(),
    });

    m.model = pa_mumble::view::VoiceModel::default();
    m.settings = pa_mumble::Settings::default();
    m.alert = None;
    m.fatal = None;
    match variant {
        "off" => feed(&mut m, MumbleEvent::State(state(false, false, ""))),
        "error" => {
            let mut s = state(true, false, "mumble.example.org");
            s.error = Some("getaddrinfo ENOTFOUND mumble.example.org".into());
            feed(&mut m, MumbleEvent::State(s));
        }
        _ => {
            m.settings.host = if has("blank") { String::new() } else { "mumble.example.org".into() };
            m.settings.username = "tester".into();
            m.settings.auto_connect = true;
            feed(&mut m, MumbleEvent::State(state(true, true, "mumble.example.org")));
            feed(&mut m, MumbleEvent::Roster(roster()));
        }
    }
    if has("perm") || has("ears") {
        grant_listen(&mut m);
    }
    if has("ears") {
        change(&mut m, 2, |u| u.listening = vec![2, 3]);
        change(&mut m, 1, |u| u.listening = vec![2]);
    }
    if has("activity") {
        stage_activity(&mut m);
    }
    if has("talk") {
        let mut r = m.model.roster.clone();
        r.talking.insert(2);
        feed(&mut m, MumbleEvent::Roster(r));
    }
    if has("note") {
        let mut s = state(true, true, "mumble.example.org");
        s.notice = Some("Permission denied: you may not move users into Meeting room".into());
        feed(&mut m, MumbleEvent::State(s));
    }
    st.tab = super::panel::Tab::Channels;
    st.settings_open = false;
    st.menu = None;
    st.recording = None;
    panels.open(crate::ids::MUMBLE);
}
