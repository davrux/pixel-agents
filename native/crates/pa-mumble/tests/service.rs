//! The voice controller against an in-process fake Murmur and the audio engine on its virtual
//! devices. Time-driven rules (backoff, suspend, talking) run on tokio's paused clock; the one test
//! that needs the engine's real 10 ms pump (the microphone) runs in real time.

mod common;

use common::*;
use pa_audio::{AudioEngine, EngineConfig, EngineEvent, EngineHandle, NoiseFilter};
use pa_mumble::prefs::{MemoryPrefs, PrefStore, key};
use pa_mumble::protocol::{self as p, UserStatePatch, msg};
use pa_mumble::trust::{Distrust, TrustDecider, TrustGate};
use pa_mumble::{
    EventRx, MumbleEnv, MumbleEvent, MumbleHandle, MumbleService, Settings, VoiceState,
};
use pa_net::tls::{TrustHandle, TrustStore, fingerprint};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

const HOST: &str = "murmur.test";
const LEAF: &[u8] = b"a certificate, to the fingerprint";

struct Rig {
    handle: MumbleHandle,
    ev: EventRx<MumbleEvent>,
    dialer: Arc<FakeDialer>,
    servers: UnboundedReceiver<ServerConn>,
    prefs: Arc<MemoryPrefs>,
    audio: EngineHandle,
    _engine_events: Receiver<EngineEvent>,
    seen: Vec<MumbleEvent>,
    dir: std::path::PathBuf,
}

fn settings() -> Settings {
    Settings {
        host: HOST.into(),
        ..Default::default()
    }
}

impl Rig {
    fn new(settings: Settings, prefs: &[(&str, &str)], trusted: bool) -> Rig {
        Rig::with_decider(settings, prefs, trusted, Arc::new(Distrust))
    }

    fn with_decider(
        settings: Settings,
        prefs: &[(&str, &str)],
        trusted: bool,
        decider: Arc<dyn TrustDecider>,
    ) -> Rig {
        let (audio, engine_events) = AudioEngine::start(EngineConfig {
            null_devices: true,
            ..Default::default()
        })
        .unwrap();
        let (dialer, servers) = FakeDialer::new(LEAF);
        let trust = TrustHandle::new(TrustStore::default(), None);
        if trusted {
            trust.accept(HOST, &fingerprint(LEAF));
        }
        let prefs = Arc::new(MemoryPrefs::with(prefs));
        let dir = std::env::temp_dir().join(format!(
            "pa-mumble-svc-{}-{}",
            std::process::id(),
            rand_id()
        ));
        let env = MumbleEnv {
            rt: tokio::runtime::Handle::current(),
            trust: TrustGate::new(trust, decider),
            prefs: prefs.clone() as Arc<dyn PrefStore>,
            dialer: dialer.clone(),
            os: "linux".into(),
            os_version: "test".into(),
            settings_path: Some(dir.join("mumble.json")),
        };
        let (handle, ev) = MumbleService::start(settings, &audio, env);
        Rig {
            handle,
            ev,
            dialer,
            servers,
            prefs,
            audio,
            _engine_events: engine_events,
            seen: vec![],
            dir,
        }
    }

    /// Waits for an event satisfying `pred` (everything before it is kept in `seen`).
    async fn event(&mut self, what: &str, pred: impl Fn(&MumbleEvent) -> bool) -> MumbleEvent {
        for (i, e) in self.seen.iter().enumerate() {
            if pred(e) {
                return self.seen.remove(i);
            }
        }
        loop {
            match tokio::time::timeout(Duration::from_secs(60), self.ev.recv()).await {
                Ok(Some(e)) => {
                    if pred(&e) {
                        return e;
                    }
                    self.seen.push(e);
                }
                other => panic!(
                    "timed out waiting for {what}: {other:?}\nseen: {:#?}",
                    self.seen
                ),
            }
        }
    }

    /// Forgets everything reported so far: the next wait sees only what happens after this.
    fn clear(&mut self) {
        while self.ev.try_recv().is_ok() {}
        self.seen.clear();
    }

    async fn state(&mut self, what: &str, pred: impl Fn(&VoiceState) -> bool) -> VoiceState {
        match self
            .event(what, |e| matches!(e, MumbleEvent::State(s) if pred(s)))
            .await
        {
            MumbleEvent::State(s) => s,
            _ => unreachable!(),
        }
    }

    async fn server(&mut self) -> ServerConn {
        tokio::time::timeout(Duration::from_secs(60), self.servers.recv())
            .await
            .expect("a connection")
            .unwrap()
    }

    /// Accepts the connection, plays the standard tree and waits until the controller is connected.
    async fn connect(&mut self) -> ServerConn {
        let mut s = self.server().await;
        s.expect_handshake().await;
        for (t, payload) in standard_tree(Some(0x804)) {
            s.send(t, &payload).await;
        }
        self.state("connected", |s| s.connected).await;
        s
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn rand_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

fn self_state(session: u32, mute: bool, deaf: bool) -> (u16, Vec<u8>) {
    (
        msg::USER_STATE,
        p::encode_user_state(&UserStatePatch {
            session: Some(session),
            self_mute: Some(mute),
            self_deaf: Some(deaf),
            ..Default::default()
        }),
    )
}

async fn next_us(s: &mut ServerConn) -> Vec<u8> {
    s.until(msg::USER_STATE, Duration::from_secs(2))
        .await
        .expect("a UserState")
}

fn query(ch: u32) -> (u16, Vec<u8>) {
    (msg::PERMISSION_QUERY, p::encode_permission_query(ch))
}

#[tokio::test(start_paused = true)]
async fn mumble_08_sync_publishes_the_tree_once_and_asks_every_channel_in_tree_order() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    let frames = s.drain(Duration::from_millis(200)).await;
    // The self state first, then one PermissionQuery per channel walked from the root, the landing
    // channel (1) excepted: the ServerSync already answered for it.
    assert_eq!(
        frames,
        vec![self_state(7, true, false), query(0), query(2), query(3)]
    );
    let roster = rig.handle.roster();
    assert_eq!(
        (roster.channels.len(), roster.users.len(), roster.me),
        (4, 2, 7)
    );
    assert_eq!(
        roster.welcome.as_deref(),
        Some("Welcome"),
        "kept (MUMBLE-26)"
    );
    assert_eq!(
        roster.permissions.get(&1),
        Some(&0x804),
        "the landing answer seeds the cache"
    );
    let st = rig.handle.state().unwrap();
    assert!(st.connected && !st.connecting && st.channel == 1 && st.channel_name == "Lobby");
    // The voiceChannel report: once, when it became known.
    rig.event(
        "own channel",
        |e| matches!(e, MumbleEvent::OwnChannel(n) if n == "Lobby"),
    )
    .await;
}

#[tokio::test(start_paused = true)]
async fn mumble_02_start_up_follows_the_toggle_then_connect_on_start_and_needs_a_host() {
    // Never touched, connect-on-start off: nothing.
    let mut rig = Rig::new(settings(), &[], true);
    rig.state("first state", |_| true).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(rig.dialer.dial_count(), 0);
    assert!(!rig.handle.state().unwrap().enabled);
    drop(rig);
    // Never touched, connect-on-start on: connects.
    let mut rig = Rig::new(
        Settings {
            auto_connect: true,
            ..settings()
        },
        &[],
        true,
    );
    let mut s = rig.server().await;
    s.expect_handshake().await;
    drop(rig);
    // Touched off beats connect-on-start.
    let rig = Rig::new(
        Settings {
            auto_connect: true,
            ..settings()
        },
        &[(key::ENABLED, "0")],
        true,
    );
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(rig.dialer.dial_count(), 0);
    drop(rig);
    // On, but no host: nothing connects, the toggle reads off and the stored 1 is untouched.
    let rig = Rig::new(Settings::default(), &[(key::ENABLED, "1")], true);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(rig.dialer.dial_count(), 0);
    assert!(!rig.handle.state().unwrap().enabled);
    assert_eq!(rig.prefs.get(key::ENABLED).as_deref(), Some("1"));
}

#[tokio::test(start_paused = true)]
async fn mumble_10_reconnect_backs_off_1_2_4_seconds_and_a_sync_resets_it() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    rig.dialer.plan([
        Some("connection refused — check the address and port".to_owned()),
        Some("connection refused — check the address and port".to_owned()),
        Some("connection refused — check the address and port".to_owned()),
    ]);
    let t0 = tokio::time::Instant::now();
    let mut s = rig.server().await;
    s.expect_handshake().await;
    let dials = rig.dialer.dials.lock().unwrap().clone();
    let secs: Vec<u64> = dials
        .iter()
        .map(|t| t.duration_since(t0).as_secs())
        .collect();
    // The plan was consumed by the first dial, which failed; the connection above is the fourth.
    assert_eq!(secs, vec![0, 1, 3, 7], "retries at +1, +2, +4 s");
    let st = rig
        .state("error shown", |s| {
            s.error.as_deref() == Some("connection refused — check the address and port")
        })
        .await;
    assert!(st.enabled);
    // A successful sync resets the delay to one second.
    for (t, payload) in standard_tree(None) {
        s.send(t, &payload).await;
    }
    rig.state("connected", |s| s.connected && s.error.is_none())
        .await;
    drop(s);
    let before = tokio::time::Instant::now();
    // The server end drops: the session closes and the next try is one second away.
    let mut s2 = rig.server().await;
    assert_eq!(
        tokio::time::Instant::now().duration_since(before).as_secs(),
        1
    );
    s2.expect_handshake().await;
}

#[tokio::test(start_paused = true)]
async fn mumble_56_a_reject_is_retried_forever_and_only_a_refused_certificate_stops() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    for _ in 0..3 {
        let mut s = rig.server().await;
        s.expect_handshake().await;
        s.send(
            msg::REJECT,
            &pa_mumble::pb::Writer::new().uvarint(1, 9).finish(),
        )
        .await;
        rig.state("the ban", |s| {
            s.error.as_deref() == Some("you are banned from this server")
        })
        .await;
    }
    assert_eq!(rig.dialer.dial_count(), 3);
    drop(rig);

    // An untrusted certificate with nobody to say yes: switched off, no retry, nothing sent.
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], false);
    let mut s = rig.server().await;
    rig.event("fatal", |e| matches!(e, MumbleEvent::Fatal(_)))
        .await;
    let st = rig
        .state("not trusted", |s| {
            s.error.as_deref() == Some("certificate not trusted")
        })
        .await;
    assert!(!st.enabled);
    assert_eq!(rig.prefs.get(key::ENABLED).as_deref(), Some("0"));
    assert!(
        s.drain(Duration::from_millis(100)).await.is_empty(),
        "no frame before trust (MUMBLE-04)"
    );
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(rig.dialer.dial_count(), 1, "no retry");
}

#[tokio::test(start_paused = true)]
async fn mumble_12_suspend_disconnects_and_reasons_nest() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    s.drain(Duration::from_millis(100)).await;
    rig.handle.suspend("conference");
    assert!(
        s.closed(Duration::from_secs(2)).await,
        "a real leave on the server"
    );
    let st = rig
        .state("suspended", |s| s.suspended && !s.connected)
        .await;
    assert!(st.enabled, "the toggle still reads on");
    rig.handle.suspend("meetingArea");
    rig.handle.resume("conference");
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(rig.dialer.dial_count(), 1, "one reason left: still away");
    rig.handle.resume("meetingArea");
    let mut s2 = rig.server().await;
    s2.expect_handshake().await;
    assert_eq!(rig.dialer.dial_count(), 2);
}

#[tokio::test(start_paused = true)]
async fn mumble_57_save_always_reconnects_and_writes_the_file() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    // Only a hotkey changes, and the connection is still dropped and remade.
    rig.handle.save_settings(serde_json::json!({"hotkeyMuteMic": "Shift+Ctrl+M", "password": "pw", "username": "  Eve  "}));
    assert!(s.closed(Duration::from_secs(2)).await);
    let s2 = rig.server().await;
    assert_eq!(s2.target.host, HOST);
    let written = std::fs::read_to_string(rig.dir.join("mumble.json")).unwrap();
    assert_eq!(
        written,
        r#"{"host":"murmur.test","port":64738,"username":"Eve","channel":"","certPath":null,"autoConnect":false,"hotkeyMuteMic":"Ctrl+Shift+M","hotkeyDeafen":""}"#
    );
    assert!(!written.contains("pw"), "secrets never reach mumble.json");
    let mut s2 = s2;
    let (_, auth) = {
        s2.next().await;
        s2.next().await.unwrap()
    };
    assert!(
        auth.windows(5)
            .any(|w| w == b"Eve\x12\x02" || w == b"\nEve\x12"),
        "connects as Eve with the new password: {auth:?}"
    );
    assert!(auth.windows(2).any(|w| w == b"pw"));
    // While voice is off, a save only refreshes.
    rig.handle.set_enabled(false);
    rig.state("off", |s| !s.enabled).await;
    let n = rig.dialer.dial_count();
    rig.handle
        .save_settings(serde_json::json!({"host": "other.example"}));
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(rig.dialer.dial_count(), n);
    assert_eq!(rig.handle.settings().host, "other.example");
}

#[tokio::test(start_paused = true)]
async fn mumble_17_mic_and_deafen_are_coupled_the_way_the_server_couples_them() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    s.drain(Duration::from_millis(100)).await;

    rig.handle.set_mic(true);
    assert_eq!(next_us(&mut s).await, self_state(7, false, false).1);
    rig.handle.set_deaf(true);
    assert_eq!(
        next_us(&mut s).await,
        self_state(7, true, true).1,
        "deafening mutes the mic"
    );
    let st = rig.state("deafened", |s| s.deafened && !s.mic_on).await;
    assert_eq!(rig.prefs.get(key::MIC_ON).as_deref(), Some("0"));
    assert_eq!(rig.prefs.get(key::DEAFENED).as_deref(), Some("1"));
    assert!(st.connected);
    rig.handle.set_deaf(false);
    assert_eq!(
        next_us(&mut s).await,
        self_state(7, false, false).1,
        "un-deafening gives the mic back"
    );
    rig.handle.set_mic(false);
    assert_eq!(next_us(&mut s).await, self_state(7, true, false).1);
    // Deafened, then the mic asked for: both lift.
    rig.handle.set_deaf(true);
    assert_eq!(next_us(&mut s).await, self_state(7, true, true).1);
    rig.handle.set_mic(true);
    assert_eq!(next_us(&mut s).await, self_state(7, false, false).1);
    let st = rig.state("both lifted", |s| s.mic_on && !s.deafened).await;
    assert!(st.connected);
    // A hotkey or tray toggle is ignored while not connected.
    rig.handle.suspend("m");
    rig.state("away", |s| !s.connected).await;
    rig.handle.toggle_mic();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(rig.handle.state().unwrap().mic_on, "unchanged");
}

#[tokio::test(start_paused = true)]
async fn mumble_21_ears_need_the_listen_permission_and_come_down_on_entering_the_channel() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    s.drain(Duration::from_millis(100)).await;
    // Unknown permission: nothing is sent.
    rig.handle.listen(3, true);
    assert!(s.drain(Duration::from_millis(200)).await.is_empty());
    // Granted for channel 3 (Listen), and for channel 2 only a blanket Write.
    s.send(
        msg::PERMISSION_QUERY,
        &pa_mumble::pb::Writer::new()
            .uvarint(1, 3)
            .uvarint(2, 0x800)
            .finish(),
    )
    .await;
    s.send(
        msg::PERMISSION_QUERY,
        &pa_mumble::pb::Writer::new()
            .uvarint(1, 2)
            .uvarint(2, 0x1)
            .finish(),
    )
    .await;
    rig.event("answers", |e| matches!(e, MumbleEvent::Roster(r) if r.permissions.get(&3) == Some(&0x800) && r.permissions.get(&2) == Some(&1))).await;
    rig.handle.listen(3, true);
    let ear = |add: bool, ch: u32| {
        let mut patch = UserStatePatch {
            session: Some(7),
            ..Default::default()
        };
        if add {
            patch.listen_add = vec![ch]
        } else {
            patch.listen_remove = vec![ch]
        }
        p::encode_user_state(&patch)
    };
    assert_eq!(
        s.until(msg::USER_STATE, Duration::from_secs(1))
            .await
            .unwrap(),
        ear(true, 3)
    );
    // The server echoes it back on our own user.
    s.send(
        msg::USER_STATE,
        &pa_mumble::pb::Writer::new()
            .uvarint(1, 7)
            .uvarint(21, 3)
            .finish(),
    )
    .await;
    rig.event(
        "ear",
        |e| matches!(e, MumbleEvent::Roster(r) if r.is_listening(3)),
    )
    .await;
    // Never in our own channel.
    rig.handle.listen(1, true);
    assert!(s.drain(Duration::from_millis(200)).await.is_empty());
    // Walking into the channel we have an ear in takes the ear down.
    s.send(
        msg::USER_STATE,
        &pa_mumble::pb::Writer::new()
            .uvarint(1, 7)
            .uvarint(5, 3)
            .finish(),
    )
    .await;
    assert_eq!(
        s.until(msg::USER_STATE, Duration::from_secs(1))
            .await
            .unwrap(),
        ear(false, 3)
    );
    // A refusal is a notice, cleared by the next ear action.
    s.send(
        msg::PERMISSION_DENIED,
        &pa_mumble::pb::Writer::new().string(4, "Nope").finish(),
    )
    .await;
    rig.state("notice", |s| s.notice.as_deref() == Some("Nope"))
        .await;
    rig.clear();
    rig.handle.listen(3, false);
    let st = rig.state("notice cleared", |s| s.notice.is_none()).await;
    assert!(st.connected);
}

#[tokio::test(start_paused = true)]
async fn mumble_22_a_flush_asks_again_and_register_leaves_a_hint() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    s.drain(Duration::from_millis(100)).await;
    s.send(
        msg::PERMISSION_QUERY,
        &pa_mumble::pb::Writer::new().bool(3, true).finish(),
    )
    .await;
    let frames = s.drain(Duration::from_millis(200)).await;
    // The cache is empty again: every channel is asked, the landing one included this time.
    assert_eq!(frames, vec![query(0), query(1), query(2), query(3)]);
    // A channel that arrives later is asked about once.
    s.send(chan(9, 0, "Late", 5).0, &chan(9, 0, "Late", 5).1)
        .await;
    assert_eq!(s.drain(Duration::from_millis(200)).await, vec![query(9)]);

    rig.handle.register_self();
    assert_eq!(
        s.until(msg::USER_STATE, Duration::from_secs(1))
            .await
            .unwrap(),
        p::encode_user_state(&UserStatePatch {
            session: Some(7),
            user_id: Some(0),
            ..Default::default()
        })
    );
    // The hint is shown with the refusal that follows, not on its own.
    s.send(
        msg::PERMISSION_DENIED,
        &pa_mumble::pb::Writer::new()
            .string(4, "Not allowed")
            .finish(),
    )
    .await;
    let st = rig
        .state("refusal", |s| s.notice.as_deref() == Some("Not allowed"))
        .await;
    assert_eq!(
        st.notice_hint.as_deref(),
        Some("ask a server admin to register your certificate")
    );
}

#[tokio::test(start_paused = true)]
async fn mumble_15_user_and_text_events_arrive_before_the_roster_that_holds_them() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    s.send(user(8, "alice", 1).0, &user(8, "alice", 1).1).await;
    match rig
        .event("the move", |e| matches!(e, MumbleEvent::UserChanged { .. }))
        .await
    {
        MumbleEvent::UserChanged { before, after } => {
            assert_eq!(before.unwrap().channel, 3);
            assert_eq!(after.channel, 1);
        }
        _ => unreachable!(),
    }
    s.send(
        msg::USER_REMOVE,
        &pa_mumble::pb::Writer::new().uvarint(1, 8).finish(),
    )
    .await;
    match rig
        .event("the leave", |e| matches!(e, MumbleEvent::UserRemoved(_)))
        .await
    {
        MumbleEvent::UserRemoved(u) => assert_eq!(u.name, "alice"),
        _ => unreachable!(),
    }
    s.send(
        msg::TEXT_MESSAGE,
        &pa_mumble::pb::Writer::new()
            .uvarint(1, 8)
            .string(5, "hello")
            .finish(),
    )
    .await;
    rig.event(
        "the text",
        |e| matches!(e, MumbleEvent::Text { message, .. } if message == "hello"),
    )
    .await;
    // Our own channel renamed: the voiceChannel report follows, and an empty name on disconnect.
    s.send(chan(1, 0, "Foyer", 0).0, &chan(1, 0, "Foyer", 0).1)
        .await;
    rig.event(
        "renamed",
        |e| matches!(e, MumbleEvent::OwnChannel(n) if n == "Foyer"),
    )
    .await;
    rig.handle.set_enabled(false);
    rig.event(
        "reported empty",
        |e| matches!(e, MumbleEvent::OwnChannel(n) if n.is_empty()),
    )
    .await;
}

#[tokio::test(start_paused = true)]
async fn mumble_37_a_speaker_is_talking_for_300_ms_after_the_last_packet() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    let mut enc = pa_audio::opus::Encoder::new(32_000).unwrap();
    let pcm: Vec<f32> = (0..960).map(|i| 0.3 * (i as f32 * 0.13).sin()).collect();
    let mut out = [0u8; 1500];
    let n = enc.encode(&pcm, &mut out).unwrap();
    let opus = out[..n].to_vec();
    s.send(msg::UDP_TUNNEL, &incoming_voice(8, 0, &opus, false))
        .await;
    let r = rig
        .event(
            "talking",
            |e| matches!(e, MumbleEvent::Roster(r) if r.talking.contains(&8)),
        )
        .await;
    let MumbleEvent::Roster(r) = r else {
        unreachable!()
    };
    assert_eq!(r.talking.iter().copied().collect::<Vec<_>>(), vec![8]);
    assert_eq!(
        rig.audio.mixer().voices(),
        1,
        "a decoder and a source per speaker"
    );
    // 200 ms later another packet keeps it lit; 300 ms after THAT it goes out.
    tokio::time::sleep(Duration::from_millis(200)).await;
    s.send(msg::UDP_TUNNEL, &incoming_voice(8, 2, &opus, false))
        .await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(
        rig.handle.roster().talking.contains(&8),
        "still within the hold"
    );
    rig.clear();
    rig.event(
        "quiet",
        |e| matches!(e, MumbleEvent::Roster(r) if r.talking.is_empty()),
    )
    .await;
    // A terminator ends it at once, with or without audio.
    rig.clear();
    s.send(msg::UDP_TUNNEL, &incoming_voice(8, 4, &opus, false))
        .await;
    rig.event(
        "talking again",
        |e| matches!(e, MumbleEvent::Roster(r) if r.talking.contains(&8)),
    )
    .await;
    rig.clear();
    s.send(msg::UDP_TUNNEL, &incoming_voice(8, 6, &[], true))
        .await;
    rig.event(
        "terminated",
        |e| matches!(e, MumbleEvent::Roster(r) if r.talking.is_empty()),
    )
    .await;
    // A locally muted name is still decoded and still lights its dot.
    rig.handle.set_user_muted("alice", true);
    rig.clear();
    s.send(msg::UDP_TUNNEL, &incoming_voice(8, 0, &opus, false))
        .await;
    rig.event(
        "talking while muted",
        |e| matches!(e, MumbleEvent::Roster(r) if r.talking.contains(&8)),
    )
    .await;
}

#[tokio::test(start_paused = true)]
async fn mumble_06_a_ping_every_15_seconds_and_a_silent_server_times_out_at_10() {
    // A server that answers the handshake but never syncs: the 10 s timer fails the session.
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.server().await;
    s.expect_handshake().await;
    let t0 = tokio::time::Instant::now();
    rig.state("timed out", |s| {
        s.error.as_deref() == Some("the server did not respond in time")
    })
    .await;
    assert_eq!(tokio::time::Instant::now().duration_since(t0).as_secs(), 10);
    drop(s);
    drop(rig);

    // A synced one is pinged at 15 s and every 15 s after, with the wall clock.
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    s.drain(Duration::from_millis(100)).await;
    let t1 = tokio::time::Instant::now();
    let a = s
        .until(msg::PING, Duration::from_secs(60))
        .await
        .expect("first ping");
    assert_eq!(
        tokio::time::Instant::now().duration_since(t1).as_secs(),
        14,
        "15 s after the handshake, 1 s of which we already waited"
    );
    let b = s
        .until(msg::PING, Duration::from_secs(60))
        .await
        .expect("second ping");
    assert_eq!(tokio::time::Instant::now().duration_since(t1).as_secs(), 29);
    for ping in [a, b] {
        let ts = pa_mumble::pb::read(&ping).num(1, 0.0);
        assert!(ts > 1.6e12, "milliseconds since the epoch: {ts}");
    }
}

#[tokio::test(start_paused = true)]
async fn mumble_55_nothing_wakes_while_nothing_happens() {
    // Connected and idle for ten minutes: the only frames are pings, the only wake-ups the 15 s beat.
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    s.drain(Duration::from_millis(100)).await;
    let before = rig.audio.capture_frames();
    let frames = s.drain(Duration::from_secs(14)).await;
    assert!(frames.is_empty());
    tokio::time::sleep(Duration::from_secs(600)).await;
    let all = s.drain(Duration::from_millis(10)).await;
    assert!(all.iter().all(|(t, _)| *t == msg::PING), "{all:?}");
    assert_eq!(
        rig.audio.capture_frames(),
        before,
        "no capture stream while the mic is off"
    );
    assert!(!rig.handle.state().unwrap().mic_on);
}

/// The one test in real time: the engine's virtual clock pumps real 10 ms frames.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mumble_29_the_gate_frames_the_spurt_and_the_terminator_follows_the_last_frame() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    s.drain(Duration::from_millis(100)).await;
    rig.audio.capture().set_noise_filter(NoiseFilter::Off);
    rig.handle.set_mic_threshold(0.3);
    rig.handle.set_mic(true);
    assert_eq!(
        s.until(msg::USER_STATE, Duration::from_secs(2))
            .await
            .unwrap(),
        self_state(7, false, false).1
    );

    // Loud noise for ~600 ms, fed faster than real time so the capture ring is never short.
    let audio = rig.audio.clone();
    let feeder = std::thread::spawn(move || {
        let mut x = 12345u32;
        let t0 = std::time::Instant::now();
        let mut fed = 0usize;
        while t0.elapsed() < Duration::from_millis(700) {
            // 10 ms of white noise per 8 ms of wall clock
            let want = (t0.elapsed().as_secs_f64() * 48_000.0 * 1.2) as usize;
            while fed < want {
                let chunk: Vec<f32> = (0..480)
                    .map(|_| {
                        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        (x >> 8) as f32 / 8_388_608.0 - 1.0
                    })
                    .map(|v| v * 0.6)
                    .collect();
                fed += audio.inject_capture(&chunk);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let mut voice = Vec::new();
    let mut lit_while_speaking = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(4);
    while std::time::Instant::now() < deadline {
        let Ok(Some((ty, payload))) =
            tokio::time::timeout(Duration::from_millis(900), s.next()).await
        else {
            break;
        };
        if ty == msg::UDP_TUNNEL {
            let (seq, opus, term) = parse_outgoing_voice(&payload);
            lit_while_speaking |= rig.handle.roster().talking.contains(&7);
            let end = term;
            voice.push((seq, opus, term));
            if end {
                break;
            }
        }
    }
    feeder.join().unwrap();
    assert!(lit_while_speaking, "our own dot follows the gate");
    assert!(voice.len() >= 5, "a spurt of frames: {}", voice.len());
    let (frames, term) = voice.split_at(voice.len() - 1);
    assert!(
        term[0].2 && term[0].1.is_empty(),
        "ends with the empty terminator"
    );
    for (i, (seq, opus, t)) in frames.iter().enumerate() {
        assert_eq!(*seq, 2 * i as u32, "sequence grows by two per 20 ms frame");
        assert!(!*t && !opus.is_empty() && opus.len() <= 1024);
    }
    assert_eq!(
        term[0].0,
        2 * frames.len() as u32,
        "the terminator carries the next sequence"
    );
    // The next spurt starts again from zero.
    let audio = rig.audio.clone();
    let feeder = std::thread::spawn(move || {
        let t0 = std::time::Instant::now();
        let mut fed = 0usize;
        let mut x = 99u32;
        while t0.elapsed() < Duration::from_millis(300) {
            let want = (t0.elapsed().as_secs_f64() * 48_000.0 * 1.2) as usize;
            while fed < want {
                let chunk: Vec<f32> = (0..480)
                    .map(|_| {
                        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        ((x >> 8) as f32 / 8_388_608.0 - 1.0) * 0.6
                    })
                    .collect();
                fed += audio.inject_capture(&chunk);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let next = loop {
        let (ty, payload) = tokio::time::timeout(Duration::from_secs(3), s.next())
            .await
            .unwrap()
            .unwrap();
        if ty == msg::UDP_TUNNEL {
            break parse_outgoing_voice(&payload);
        }
    };
    feeder.join().unwrap();
    assert_eq!(next.0, 0, "after a terminator the sequence restarts at 0");
    // Turning the mic off ends the spurt with a terminator before the capture is released.
    rig.handle.set_mic(false);
    let mut saw_term = false;
    while let Ok(Some((ty, payload))) = tokio::time::timeout(Duration::from_secs(2), s.next()).await
    {
        if ty == msg::UDP_TUNNEL && parse_outgoing_voice(&payload).2 {
            saw_term = true;
            break;
        }
    }
    assert!(saw_term);
}

/// Answers a trust prompt only when told to, so a dialog can outlive a handshake.
struct Gated {
    release: Arc<tokio::sync::Notify>,
    calls: std::sync::atomic::AtomicUsize,
}

impl TrustDecider for Gated {
    fn decide(
        &self,
        _prompt: pa_net::tls::TrustPrompt,
    ) -> futures_util::future::BoxFuture<'static, bool> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let n = self.release.clone();
        Box::pin(async move {
            n.notified().await;
            true
        })
    }
}

#[tokio::test(start_paused = true)]
async fn mumble_04_a_prompt_slower_than_the_handshake_timer_is_still_remembered() {
    let gated = Arc::new(Gated {
        release: Arc::new(tokio::sync::Notify::new()),
        calls: Default::default(),
    });
    let mut rig = Rig::with_decider(settings(), &[(key::ENABLED, "1")], false, gated.clone());
    let _first = rig.server().await;
    // The dialog is still open when the 10 s timer fails the session...
    rig.state("timed out", |s| {
        s.error.as_deref() == Some("the server did not respond in time")
    })
    .await;
    // ...and a late "Trust and Connect" is remembered, so the next attempt passes without asking.
    gated.release.notify_one();
    let mut second = rig.server().await;
    second.expect_handshake().await;
    assert_eq!(
        gated.calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "one dialog, however many attempts"
    );
}

#[tokio::test(start_paused = true)]
async fn mumble_03_an_unreadable_identity_file_connects_as_a_guest_and_says_so() {
    let s = Settings {
        cert_path: Some("/nonexistent/identity.p12".into()),
        ..settings()
    };
    let mut rig = Rig::new(s, &[(key::ENABLED, "1")], true);
    let conn = rig.server().await;
    assert!(conn.target.pfx.is_none(), "a guest");
    let st = rig
        .state("the notice", |s| {
            s.notice.as_deref()
                == Some("certificate file could not be read — connecting as a guest")
        })
        .await;
    assert!(
        st.connecting || st.connected || st.error.is_none(),
        "the message is not wiped by the connect that follows it"
    );
}

#[tokio::test(start_paused = true)]
async fn mumble_13_a_view_built_later_is_replayed_the_connection_it_missed() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let _s = rig.connect().await;
    rig.clear();
    rig.handle.refresh();
    let st = rig.state("state again", |s| s.connected).await;
    assert_eq!(st.channel_name, "Lobby");
    let MumbleEvent::Roster(r) = rig
        .event("roster again", |e| matches!(e, MumbleEvent::Roster(_)))
        .await
    else {
        unreachable!()
    };
    assert_eq!((r.channels.len(), r.users.len()), (4, 2));
}

#[tokio::test(start_paused = true)]
async fn mumble_53_peer_statistics_only_with_the_debug_preference() {
    let mut enc = pa_audio::opus::Encoder::new(32_000).unwrap();
    let pcm: Vec<f32> = (0..960).map(|i| 0.3 * (i as f32 * 0.1).sin()).collect();
    let mut out = [0u8; 1500];
    let n = enc.encode(&pcm, &mut out).unwrap();
    for (debug, expect) in [("1", true), ("0", false)] {
        let mut rig = Rig::new(
            settings(),
            &[(key::ENABLED, "1"), (key::AUDIO_DEBUG, debug)],
            true,
        );
        let mut s = rig.connect().await;
        s.send(msg::UDP_TUNNEL, &incoming_voice(8, 0, &out[..n], false))
            .await;
        tokio::time::sleep(Duration::from_millis(2500)).await;
        let stats = rig.seen.iter().chain(std::iter::from_fn(|| rig.ev.try_recv().ok()).collect::<Vec<_>>().iter()).any(|e| matches!(e, MumbleEvent::PeerStats(v) if v.iter().any(|(sess, st)| *sess == 8 && st.pushed >= 960)));
        assert_eq!(stats, expect, "audiodebug={debug}");
    }
}

// ---- review fixes -------------------------------------------------------------------------------

fn reject(ty: u64, reason: &str) -> Vec<u8> {
    pa_mumble::pb::Writer::new()
        .uvarint(1, ty)
        .string(2, reason)
        .finish()
}

/// DEV-MUMBLE-10: a refusal that waiting cannot cure stops the retries (the toggle stays on and the
/// text stays up); one that waiting does cure keeps retrying; and the user's next move tries again.
#[tokio::test(start_paused = true)]
async fn mumble_56_a_refusal_that_cannot_heal_stops_the_retries_and_a_save_tries_again() {
    // 3 = wrong user password, in Murmur's RejectType numbering.
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.server().await;
    s.expect_handshake().await;
    s.send(msg::REJECT, &reject(3, "Wrong certificate or password"))
        .await;
    let st = rig
        .state("given up", |s| {
            s.gave_up && s.error.as_deref() == Some("Wrong certificate or password")
        })
        .await;
    assert!(st.enabled, "the toggle still reads on");
    tokio::time::sleep(Duration::from_secs(300)).await;
    assert_eq!(rig.dialer.dial_count(), 1, "no retry");
    // Saving the settings is the user fixing it: one attempt, and the flag clears with it.
    rig.handle
        .save_settings(serde_json::json!({"password": "right one"}));
    let mut s = rig.server().await;
    s.expect_handshake().await;
    assert_eq!(rig.dialer.dial_count(), 2);
    rig.state("trying", |s| !s.gave_up && s.connecting).await;
    drop(s);
    drop(rig);

    // 6 = server full, 5 = name in use (often our own ghost session): both heal by waiting.
    for ty in [5, 6, 0, 42] {
        let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
        let mut s = rig.server().await;
        s.expect_handshake().await;
        s.send(msg::REJECT, &reject(ty, "try later")).await;
        rig.state("the refusal", |s| {
            s.error.as_deref() == Some("try later") && !s.gave_up
        })
        .await;
        let mut s2 = rig.server().await;
        s2.expect_handshake().await;
        assert_eq!(rig.dialer.dial_count(), 2, "type {ty} is retried");
    }
}

/// The hint belongs to the refusal that answers the register request, and to no other.
#[tokio::test(start_paused = true)]
async fn mumble_23_the_register_hint_goes_with_its_own_refusal_only() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    s.drain(Duration::from_millis(100)).await;
    let denied = |text: &str| pa_mumble::pb::Writer::new().string(4, text).finish();
    // A refusal nobody asked for through the register button carries no hint.
    s.send(msg::PERMISSION_DENIED, &denied("No entry")).await;
    let st = rig
        .state("a refusal", |s| s.notice.as_deref() == Some("No entry"))
        .await;
    assert_eq!(st.notice_hint, None);

    rig.handle.register_self();
    s.until(msg::USER_STATE, Duration::from_secs(1))
        .await
        .unwrap();
    s.send(msg::PERMISSION_DENIED, &denied("Not allowed")).await;
    let st = rig
        .state("the answer", |s| s.notice.as_deref() == Some("Not allowed"))
        .await;
    assert_eq!(
        st.notice_hint.as_deref(),
        Some("ask a server admin to register your certificate")
    );
    // The next refusal is somebody else's: the hint does not follow it.
    s.send(msg::PERMISSION_DENIED, &denied("Cannot enter"))
        .await;
    let st = rig
        .state("the next refusal", |s| {
            s.notice.as_deref() == Some("Cannot enter")
        })
        .await;
    assert_eq!(
        st.notice_hint, None,
        "the hint was for the register request"
    );
}

/// MUMBLE-12: a resume that does not reconnect still changes `suspended`, and the view hears it.
#[tokio::test(start_paused = true)]
async fn mumble_12_a_resume_that_reconnects_nothing_is_still_published() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    s.drain(Duration::from_millis(100)).await;
    // Voice off, then a meeting: suspended, and nothing to reconnect afterwards.
    rig.handle.set_enabled(false);
    rig.state("off", |s| !s.enabled && !s.connected).await;
    rig.handle.suspend("conference");
    rig.state("suspended", |s| s.suspended).await;
    rig.handle.resume("conference");
    rig.state("no longer suspended", |s| !s.suspended && !s.enabled)
        .await;
    assert_eq!(rig.dialer.dial_count(), 1, "voice is off: nothing connects");

    // Two reasons: the first resume leaves one, and `suspended` stays true but is re-published.
    rig.handle.set_enabled(true);
    let mut s = rig.connect().await;
    s.drain(Duration::from_millis(100)).await;
    rig.handle.suspend("a");
    rig.handle.suspend("b");
    rig.state("suspended", |s| s.suspended && !s.connected)
        .await;
    rig.clear();
    rig.handle.resume("a");
    rig.state("still suspended, published", |s| s.suspended)
        .await;
}

/// Audio from a session the roster never announced costs nothing: no decoder, no mixer source.
#[tokio::test(start_paused = true)]
async fn mumble_33_audio_from_an_unknown_session_creates_no_speaker() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "1")], true);
    let mut s = rig.connect().await;
    let mut enc = pa_audio::opus::Encoder::new(32_000).unwrap();
    let pcm: Vec<f32> = (0..960).map(|i| 0.3 * (i as f32 * 0.13).sin()).collect();
    let mut out = [0u8; 1500];
    let n = enc.encode(&pcm, &mut out).unwrap();
    for session in 100..140 {
        s.send(
            msg::UDP_TUNNEL,
            &incoming_voice(session, 0, &out[..n], false),
        )
        .await;
    }
    s.send(msg::UDP_TUNNEL, &incoming_voice(8, 0, &out[..n], false))
        .await;
    rig.event(
        "the known speaker",
        |e| matches!(e, MumbleEvent::Roster(r) if r.talking.contains(&8)),
    )
    .await;
    assert_eq!(rig.audio.mixer().voices(), 1, "only alice has a source");
    assert_eq!(rig.handle.roster().talking.len(), 1);
}

/// However many ids a server uses, the receive side holds no more speakers than the mixer can play.
#[test]
fn mumble_33_the_receive_side_holds_a_bounded_number_of_speakers() {
    let (audio, _ev) = AudioEngine::start(EngineConfig {
        null_devices: true,
        ..Default::default()
    })
    .unwrap();
    let mut playback = pa_mumble::playback::Playback::new(audio.mixer());
    let mut enc = pa_audio::opus::Encoder::new(32_000).unwrap();
    let pcm: Vec<f32> = (0..960).map(|i| 0.3 * (i as f32 * 0.13).sin()).collect();
    let mut out = [0u8; 1500];
    let n = enc.encode(&pcm, &mut out).unwrap();
    for session in 0..1_000u32 {
        playback.on_audio(
            0.0,
            &p::IncomingAudio {
                session,
                sequence: 0,
                opus: out[..n].to_vec(),
                terminator: false,
            },
            1.0,
        );
    }
    assert_eq!(playback.len(), pa_mumble::playback::MAX_PEERS);
    // One of those leaves: its place is free again.
    playback.drop_peer(3);
    playback.on_audio(
        0.0,
        &p::IncomingAudio {
            session: 5_000,
            sequence: 0,
            opus: out[..n].to_vec(),
            terminator: false,
        },
        1.0,
    );
    assert_eq!(playback.len(), pa_mumble::playback::MAX_PEERS);
}

/// A save that changes the password or the passphrase says so (they are never in `mumble.json`),
/// and one that changes neither is silent about it.
#[tokio::test(start_paused = true)]
async fn mumble_03_a_save_that_changes_a_secret_reports_it() {
    let mut rig = Rig::new(settings(), &[(key::ENABLED, "0")], true);
    rig.handle
        .save_settings(serde_json::json!({"password": "hunter2"}));
    let e = rig
        .event("the secret", |e| {
            matches!(e, MumbleEvent::SecretsChanged(_))
        })
        .await;
    let MumbleEvent::SecretsChanged(sec) = e else {
        unreachable!()
    };
    assert_eq!(sec.password, "hunter2");
    assert_eq!(sec.passphrase, "");
    assert!(!format!("{sec:?}").contains("hunter2"), "never printed");
    rig.clear();
    // The same value again, and a save with no secret in it: nothing to persist.
    rig.handle
        .save_settings(serde_json::json!({"password": "hunter2"}));
    rig.handle
        .save_settings(serde_json::json!({"username": "eric"}));
    rig.handle
        .save_settings(serde_json::json!({"passphrase": "pp"}));
    let e = rig
        .event("the passphrase", |e| {
            matches!(e, MumbleEvent::SecretsChanged(_))
        })
        .await;
    let MumbleEvent::SecretsChanged(sec) = e else {
        unreachable!()
    };
    assert_eq!(
        (sec.password.as_str(), sec.passphrase.as_str()),
        ("hunter2", "pp")
    );
    assert!(
        !rig.seen
            .iter()
            .any(|e| matches!(e, MumbleEvent::SecretsChanged(_))),
        "only the passphrase save reported anything"
    );
}

/// A stream whose shutdown takes a while to finish, and which says when it has.
struct SlowClose {
    inner: Box<dyn pa_mumble::dial::Io>,
    done: Arc<std::sync::atomic::AtomicBool>,
    pause: Option<std::pin::Pin<Box<tokio::time::Sleep>>>,
}

impl tokio::io::AsyncRead for SlowClose {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl tokio::io::AsyncWrite for SlowClose {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let this = &mut *self;
        let pause = this
            .pause
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(Duration::from_millis(400))));
        if pause.as_mut().poll(cx).is_pending() {
            return std::task::Poll::Pending;
        }
        let r = std::pin::Pin::new(&mut this.inner).poll_shutdown(cx);
        if r.is_ready() {
            this.done.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        r
    }
}

struct SlowDialer {
    inner: Arc<FakeDialer>,
    done: Arc<std::sync::atomic::AtomicBool>,
}

impl pa_mumble::Dialer for SlowDialer {
    fn dial(
        &self,
        target: &pa_mumble::dial::Target,
    ) -> futures_util::future::BoxFuture<'static, Result<pa_mumble::dial::Dialed, String>> {
        let fut = self.inner.dial(target);
        let done = self.done.clone();
        Box::pin(async move {
            let d = fut.await?;
            Ok(pa_mumble::dial::Dialed {
                stream: Box::new(SlowClose {
                    inner: d.stream,
                    done,
                    pause: None,
                }),
                leaf_der: d.leaf_der,
            })
        })
    }
}

/// MUMBLE-14: `shutdown` returns when the socket has been shut down, not 50 ms after the request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mumble_14_shutdown_waits_for_the_stream_to_be_closed() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (audio, _ev) = AudioEngine::start(EngineConfig {
        null_devices: true,
        ..Default::default()
    })
    .unwrap();
    let (fake, mut servers) = FakeDialer::new(LEAF);
    let done = Arc::new(AtomicBool::new(false));
    let trust = TrustHandle::new(TrustStore::default(), None);
    trust.accept(HOST, &fingerprint(LEAF));
    let env = MumbleEnv {
        rt: tokio::runtime::Handle::current(),
        trust: TrustGate::new(trust, Arc::new(Distrust)),
        prefs: Arc::new(MemoryPrefs::with(&[(key::ENABLED, "1")])) as Arc<dyn PrefStore>,
        dialer: Arc::new(SlowDialer {
            inner: fake,
            done: done.clone(),
        }),
        os: "linux".into(),
        os_version: "test".into(),
        settings_path: None,
    };
    let (handle, mut ev) = MumbleService::start(settings(), &audio, env);
    let mut conn = servers.recv().await.unwrap();
    conn.expect_handshake().await;
    for (t, payload) in standard_tree(Some(0x804)) {
        conn.send(t, &payload).await;
    }
    loop {
        if let Some(MumbleEvent::State(s)) = ev.recv().await
            && s.connected
        {
            break;
        }
    }
    assert!(!done.load(Ordering::SeqCst));
    let t0 = std::time::Instant::now();
    // The controller runs on the runtime; the caller of `shutdown` blocks, so it is on its own thread.
    let h = handle.clone();
    tokio::task::spawn_blocking(move || h.shutdown(Duration::from_secs(5)))
        .await
        .unwrap();
    assert!(
        done.load(Ordering::SeqCst),
        "shutdown() returned before the stream was shut ({:?})",
        t0.elapsed()
    );
    assert!(t0.elapsed() >= Duration::from_millis(350));
    assert!(
        t0.elapsed() < Duration::from_secs(2),
        "bounded by the grace"
    );
}
