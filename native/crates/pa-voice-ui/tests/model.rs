//! The view model against scripted event sequences (mumble.md 4.4, 4.6, 4.7, MUMBLE-50).

use pa_mumble::service::VoiceState;
use pa_mumble::{Channel, MumbleEvent, Roster, User};
use pa_voice_ui::{ActivityKind, Intent, Now, VoiceModel};

fn state(connected: bool, channel: u32, name: &str) -> VoiceState {
    VoiceState {
        enabled: true,
        suspended: false,
        connected,
        connecting: false,
        mic_on: true,
        deafened: false,
        mic_gain: 4.0,
        mic_threshold: 0.0,
        master: 1.0,
        channel,
        channel_name: name.into(),
        registered: false,
        join_alerts: true,
        noise_filter: false,
        host: "m".into(),
        error: None,
        notice: None,
        notice_hint: None,
        gave_up: false,
    }
}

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

fn ch(id: u32, name: &str) -> Channel {
    Channel {
        id,
        parent: 0,
        name: name.into(),
        description: None,
        position: 0,
    }
}

fn roster(users: Vec<User>) -> Roster {
    Roster {
        channels: vec![ch(0, "Root"), ch(1, "Lobby"), ch(2, "Games")],
        users,
        me: 10,
        ..Default::default()
    }
}

/// Connects the model: state first, then the roster, as the service does at a sync.
fn synced() -> VoiceModel {
    let mut m = VoiceModel::default();
    m.on_event(MumbleEvent::State(state(true, 1, "Lobby")), Now::at(0));
    m.on_event(
        MumbleEvent::Roster(roster(vec![user(10, "me", 1)])),
        Now::at(0),
    );
    m
}

fn kinds(m: &VoiceModel) -> Vec<(String, ActivityKind)> {
    m.log.iter().map(|e| (e.name.clone(), e.kind)).collect()
}

#[test]
fn mumble_43_arrival_move_and_leave_are_logged_server_wide() {
    let mut m = synced();
    // Ann arrives in Games (not our channel): logged, no alert.
    m.on_event(
        MumbleEvent::UserChanged {
            before: None,
            after: user(11, "ann", 2),
        },
        Now::at(100),
    );
    m.on_event(
        MumbleEvent::Roster(roster(vec![user(10, "me", 1), user(11, "ann", 2)])),
        Now::at(100),
    );
    assert_eq!(kinds(&m), vec![("ann".into(), ActivityKind::Joined)]);
    assert!(m.next_alert_deadline_ms().is_none());
    // Ann moves into Lobby: a move, and an alert for entering our channel.
    m.on_event(
        MumbleEvent::UserChanged {
            before: Some(user(11, "ann", 2)),
            after: user(11, "ann", 1),
        },
        Now::at(200),
    );
    let e = m.log.newest_first()[0].clone();
    assert_eq!(e.kind, ActivityKind::Moved);
    assert_eq!(
        (e.from.as_deref(), e.to.as_deref()),
        (Some("Games"), Some("Lobby"))
    );
    assert_eq!(m.next_alert_deadline_ms(), Some(800));
    m.on_event(
        MumbleEvent::Roster(roster(vec![user(10, "me", 1), user(11, "ann", 1)])),
        Now::at(200),
    );
    // She leaves.
    m.on_event(MumbleEvent::UserRemoved(user(11, "ann", 1)), Now::at(300));
    assert_eq!(m.log.newest_first()[0].kind, ActivityKind::Left);
    let n = m.poll_alerts(900).unwrap();
    assert_eq!(n.title, "Mumble · Lobby");
    assert_eq!(n.body, "ann joined\nann left");
}

#[test]
fn mumble_43_unknown_channel_is_named_by_id_and_a_sync_resets_the_log() {
    let mut m = synced();
    m.on_event(
        MumbleEvent::UserChanged {
            before: Some(user(11, "bo", 7)),
            after: user(11, "bo", 8),
        },
        Now::at(1),
    );
    let e = &m.log.newest_first()[0];
    assert_eq!(
        (e.from.as_deref(), e.to.as_deref()),
        (Some("channel 7"), Some("channel 8"))
    );
    // Disconnect and sync again: seq restarts at 1.
    m.on_event(MumbleEvent::State(state(false, 1, "")), Now::at(2));
    assert_eq!(m.log.len(), 1, "a close leaves the log");
    m.on_event(MumbleEvent::State(state(true, 1, "Lobby")), Now::at(3));
    assert!(m.log.is_empty());
    m.on_event(MumbleEvent::UserRemoved(user(5, "x", 2)), Now::at(4));
    assert_eq!(m.log.newest_seq(), 1);
}

#[test]
fn mumble_43_audio_toggles_only_in_our_channel_and_forced_is_marked() {
    let mut m = synced();
    let before = user(11, "ann", 1);
    let mut after = before.clone();
    after.self_mute = true;
    m.on_event(
        MumbleEvent::UserChanged {
            before: Some(before.clone()),
            after,
        },
        Now::at(1),
    );
    let mut after = before.clone();
    after.self_deaf = true;
    after.self_mute = true;
    m.on_event(
        MumbleEvent::UserChanged {
            before: Some(before.clone()),
            after,
        },
        Now::at(2),
    );
    let mut after = before.clone();
    after.mute = true;
    m.on_event(
        MumbleEvent::UserChanged {
            before: Some(before.clone()),
            after,
        },
        Now::at(3),
    );
    let got: Vec<_> = m.log.iter().map(|e| (e.kind, e.forced)).collect();
    assert_eq!(
        got,
        vec![
            (ActivityKind::Muted, false),
            (ActivityKind::Deafened, false), // deaf wins over mute
            (ActivityKind::Muted, true),
        ]
    );
    // Somebody elsewhere toggling is not logged.
    let far = user(12, "cy", 2);
    let mut after = far.clone();
    after.self_mute = true;
    m.on_event(
        MumbleEvent::UserChanged {
            before: Some(far),
            after,
        },
        Now::at(4),
    );
    assert_eq!(m.log.len(), 3);
    // Our own echo is not logged either (the press is).
    let me = user(10, "me", 1);
    let mut after = me.clone();
    after.self_mute = true;
    m.on_event(
        MumbleEvent::UserChanged {
            before: Some(me),
            after,
        },
        Now::at(5),
    );
    assert_eq!(m.log.len(), 3);
}

#[test]
fn mumble_17_18_own_toggles_are_logged_at_the_press() {
    let mut m = synced();
    m.on_intent(&Intent::Mic(false), Now::at(10));
    m.on_intent(&Intent::Deaf(true), Now::at(11));
    m.on_intent(&Intent::Deaf(false), Now::at(12));
    let k: Vec<_> = m.log.iter().map(|e| e.kind).collect();
    assert_eq!(
        k,
        vec![
            ActivityKind::Muted,
            ActivityKind::Deafened,
            ActivityKind::Undeafened
        ]
    );
    assert_eq!(m.log.iter().next().unwrap().name, "me");
    // Mic on while deafened logs 'undeafened'.
    let mut s = state(true, 1, "Lobby");
    s.deafened = true;
    m.on_event(MumbleEvent::State(s), Now::at(13));
    m.on_intent(&Intent::Mic(true), Now::at(14));
    assert_eq!(m.log.newest_first()[0].kind, ActivityKind::Undeafened);
}

#[test]
fn mumble_44_our_own_move_clears_pending_alerts_and_other_edges_never_alert() {
    let mut m = synced();
    m.on_event(
        MumbleEvent::UserChanged {
            before: None,
            after: user(11, "ann", 1),
        },
        Now::at(0),
    );
    assert!(m.next_alert_deadline_ms().is_some());
    // We move to Games: the pending alert is dropped.
    m.on_event(
        MumbleEvent::UserChanged {
            before: Some(user(10, "me", 1)),
            after: user(10, "me", 2),
        },
        Now::at(5),
    );
    assert!(m.next_alert_deadline_ms().is_none());
    // A move between two other channels: logged, no alert.
    m.on_event(
        MumbleEvent::UserChanged {
            before: Some(user(12, "cy", 0)),
            after: user(12, "cy", 1),
        },
        Now::at(6),
    );
    assert!(m.next_alert_deadline_ms().is_none());
    assert_eq!(m.log.newest_first()[0].kind, ActivityKind::Moved);
}

#[test]
fn mumble_44_alerts_off_queues_nothing() {
    let mut m = VoiceModel::default();
    let mut s = state(true, 1, "Lobby");
    s.join_alerts = false;
    m.on_event(MumbleEvent::State(s), Now::at(0));
    m.on_event(
        MumbleEvent::Roster(roster(vec![user(10, "me", 1)])),
        Now::at(0),
    );
    m.on_event(
        MumbleEvent::UserChanged {
            before: None,
            after: user(11, "ann", 1),
        },
        Now::at(1),
    );
    assert!(m.next_alert_deadline_ms().is_none());
}

#[test]
fn mumble_50_voice_channel_is_sent_on_change_and_resent_after_reconnect_only_when_non_empty() {
    let mut m = VoiceModel::default();
    let sent = |v: Vec<Intent>| -> Vec<String> {
        v.into_iter()
            .filter_map(|i| match i {
                Intent::ReportChannel(n) => Some(n),
                _ => None,
            })
            .collect()
    };
    assert!(
        sent(m.on_event(MumbleEvent::State(state(false, 0, "")), Now::at(0))).is_empty(),
        "nothing yet"
    );
    assert_eq!(
        sent(m.on_event(MumbleEvent::State(state(true, 1, "Lobby")), Now::at(1))),
        vec!["Lobby"]
    );
    assert!(
        sent(m.on_event(MumbleEvent::State(state(true, 1, "Lobby")), Now::at(2))).is_empty(),
        "no change"
    );
    assert!(sent(m.on_event(MumbleEvent::OwnChannel("Lobby".into()), Now::at(2))).is_empty());
    // A rename of our channel is reported too.
    assert_eq!(
        sent(m.on_event(MumbleEvent::State(state(true, 1, "Hall")), Now::at(3))),
        vec!["Hall"]
    );
    // A reconnect of the ROOM re-sends the last value...
    assert_eq!(m.reporter.on_room_connected(), Some("Hall".into()));
    // ...a close reports '' (stale channel name is ignored while not connected)...
    assert_eq!(
        sent(m.on_event(MumbleEvent::State(state(false, 1, "Hall")), Now::at(4))),
        vec![""]
    );
    // ...and then there is nothing to re-send.
    assert_eq!(m.reporter.on_room_connected(), None);
}

/// The log is stamped with WALL time and the alerts run on MONOTONIC time. The app used to pass
/// process uptime for both, and every activity row read 1970-01-01.
#[test]
fn log_takes_wall_time_and_alerts_take_monotonic_time() {
    let mut m = synced();
    let wall = 1_797_500_000_000; // 2026-12-17
    let now = Now {
        mono_ms: 5_000,
        wall_ms: wall,
    };
    m.on_event(
        MumbleEvent::UserChanged {
            before: None,
            after: user(11, "ann", 1),
        },
        now,
    );
    m.on_event(MumbleEvent::UserRemoved(user(11, "ann", 1)), now);
    m.on_intent(&Intent::Mic(false), now);
    assert!(
        m.log.iter().all(|e| e.ts == wall),
        "{:?}",
        m.log.newest_first()
    );
    assert_eq!(m.log.len(), 3);
    // The alert window opens on the monotonic clock: 600 ms after it, not after the wall time.
    assert_eq!(m.next_alert_deadline_ms(), Some(5_600));
    assert!(m.poll_alerts(5_600).is_some());
}
