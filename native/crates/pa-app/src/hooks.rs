//! Hooks to the subsystems the chrome does not own (UI-77), and the self-reported presence that
//! must follow the viewer into every room (WIRE-31, UI-87).
//!
//! UI-77 is "interface only": the scene and the chrome raise intents ([`SceneIntent::Call`],
//! [`SceneIntent::OpenMatrix`], [`SceneIntent::Cue`], ...) and something has to hand each one to the
//! crate that owns it. That something is [`route`], which maps an intent onto one method of
//! [`Subsystems`]. The trait has a no-op default for every method, so a build without a subsystem
//! (no `matrix` feature, no webhost, a headless smoke run) is a build that ignores that hook rather
//! than a build that fails to compile, and a test can implement it with a recorder.
//!
//! Presence is the other half: a time-clock poll or a Mumble channel change is remembered here and
//! re-sent after every join, because each zone is its own room and a status reported to the last one
//! means nothing to the next (wire.md 4.2). [`Presence::after_join`] is the one place that rule
//! lives.

use pa_scene::{CallIntent, DialogRequest, Scene, SceneIntent, SoundCue};
use pa_wire::ServerMsg;

/// What an answer from a worker carries back to the main thread (an HTTP call that finished, a
/// file the person picked). The executor that issued the call knows how to read it.
#[derive(Debug)]
pub enum Answer {
    /// An event for the boot controller (probe, sign-in, pairing, token storage).
    Boot(pa_ui_boot::Event),
    /// A picture was packed for a television; `Ok` carries what to upload.
    TvPacked(Result<pa_media::tv::PackedTv, String>),
    /// A television upload or clear finished.
    TvDone {
        /// The call was the switch-off.
        clear: bool,
        /// How it ended.
        outcome: pa_ui_hud::tv_dialog::Outcome,
    },
    /// An account route answered (TOTP and SSO calls of the Settings panel).
    Account {
        /// The path that was called.
        path: String,
        /// The JSON answer, or the text of the failure.
        result: Result<serde_json::Value, String>,
    },
    /// An HTTP call failed on a certificate nobody trusts yet (SHELL-60): the TOFU dialog must
    /// open for it, and `retry` (never carrying a secret) runs again when it is accepted.
    Untrusted {
        /// What the verifier saw.
        prompt: pa_net::tls::TrustPrompt,
        /// The boot step to repeat after an accept; `None` when the person repeats the action.
        retry: Option<pa_ui_boot::Intent>,
    },
    /// The arcade: a download finished, or a helper wrote something.
    Arcade(ArcadeAnswer),
    /// The Settings panel's SSO link poll ended.
    Sso(pa_ui_menus::SsoEnd),
    /// The time clock's service answered (SHELL-36 .. SHELL-45).
    Clock(ClockAnswer),
    /// An admin route answered (`id` is the call's correlation id: the overlay and the embedded
    /// zone widgets each take the ids they own).
    Admin {
        /// The call's id.
        id: u64,
        /// The route's answer.
        result: pa_net::routes::admin::ApiResult,
    },
    /// The Matrix session or one of its operations.
    Matrix(crate::matrix_host::MatrixAnswer),
    /// A save of the editors finished.
    Editor(crate::editor_host::EditorAnswer),
    /// The media engine of a call.
    Call(crate::call_host::CallAnswer),
    /// The voice service or its trust question.
    Voice(crate::voice::VoiceAnswer),
    /// The audio engine reported something (device list, a microphone that would not open, a
    /// noise filter that could not run).
    Audio(pa_audio::EngineEvent),
    /// The ticket-bound state changed in a way the HUD must hear about (reserved for the
    /// executors; carried as text so a new answer needs no new variant).
    Note(String),
}

/// What the arcade's workers reported.
#[cfg(feature = "webhost")]
#[derive(Debug)]
pub enum ArcadeAnswer {
    /// A helper wrote a message (its reader thread woke the loop): poll the controller.
    Poll,
    /// `GET /arcade/catalog` finished.
    Catalog {
        /// Echoed from the intent.
        ticket: u64,
        /// The parsed games (empty on failure, ARCADE-47).
        games: Vec<pa_arcade::ArcadeGame>,
    },
    /// `GET /arcade/allowed-games` finished (`None` = no restriction).
    Allowed {
        /// Echoed from the intent.
        ticket: u64,
        /// The allow-list.
        allowed: Option<Vec<String>>,
    },
    /// A content download finished.
    Content {
        /// The request id of the intent.
        id: u64,
        /// What the helper is told.
        result: pa_arcade::ContentResult,
    },
}

/// What the arcade's workers reported (a build without the arcade never receives one).
#[cfg(not(feature = "webhost"))]
#[derive(Debug)]
pub enum ArcadeAnswer {}

/// What the time-clock service reported back to the panel.
#[derive(Debug)]
pub enum ClockAnswer {
    /// A snapshot (pushed by the poller, or the answer of `getStatus`); `None` is a failed call.
    Snapshot(Option<pa_shell::timetracking::service::WorkSnapshot>),
    /// A booking's answer.
    Booked(Option<Result<pa_shell::timetracking::service::WorkSnapshot, String>>),
    /// A settings save's answer.
    Saved(Option<Result<pa_shell::timetracking::settings::SettingsView, String>>),
    /// The address the server suggests.
    Suggestion(Option<String>),
}

/// The hooks. Every method has a no-op default.
pub trait Subsystems {
    /// `/matrix [@user:server]` or a Matrix button: open the chat client, optionally on a direct chat.
    fn open_matrix(&mut self, _dm: Option<&str>) {}
    /// `/admin-site`: the in-game admin overlay.
    fn open_admin(&mut self) {}
    /// `M` with an active call: flip the microphone.
    fn toggle_mic(&mut self) {}
    /// Call media (connect, leave, suspend Mumble).
    fn call(&mut self, _intent: &CallIntent) {}
    /// An arcade cabinet was used at this anchor.
    fn open_arcade(&mut self, _col: i32, _row: i32) {}
    /// A web page of the world (an iframe action).
    fn open_iframe(&mut self, _url: &str, _overlay: bool) {}
    /// The time clock panel.
    fn open_time_clock(&mut self) {}
    /// Arcade messages the scene keeps no state for (`arcadeSaveData`, `arcadeLobby`, `arcadeLaunch`).
    fn arcade_message(&mut self, _msg: &ServerMsg) {}
    /// A sound.
    fn cue(&mut self, _cue: SoundCue) {}
}

/// Hands one scene intent to the subsystem that owns it. Returns whether it was a subsystem's.
pub fn route(sys: &mut dyn Subsystems, intent: &SceneIntent) -> bool {
    match intent {
        SceneIntent::OpenMatrix { dm } => sys.open_matrix(dm.as_deref()),
        SceneIntent::OpenAdmin => sys.open_admin(),
        SceneIntent::ToggleMic => sys.toggle_mic(),
        SceneIntent::Call(c) => sys.call(c),
        SceneIntent::Cue(c) => sys.cue(*c),
        SceneIntent::Open(DialogRequest::Arcade { col, row }) => sys.open_arcade(*col, *row),
        SceneIntent::Open(DialogRequest::Iframe { url, overlay }) => sys.open_iframe(url, *overlay),
        SceneIntent::Open(DialogRequest::TimeClock) => sys.open_time_clock(),
        SceneIntent::Deliver(
            m @ (ServerMsg::ArcadeSaveData { .. }
            | ServerMsg::ArcadeLobby(_)
            | ServerMsg::ArcadeLaunch(_)),
        ) => sys.arcade_message(m),
        _ => return false,
    }
    true
}

/// The last status the time clock reported and the last Mumble channel (UI-87).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Presence {
    /// `''` (not configured), `working`, `break`, `homeoffice`, `trip` or `away`.
    pub work_status: String,
    /// `''` = in no channel.
    pub voice_channel: String,
}

impl Presence {
    /// The time clock polled. Remembered, and sent now to the room that exists.
    pub fn work_status(&mut self, scene: &mut Scene, status: &str) -> Vec<SceneIntent> {
        status.clone_into(&mut self.work_status);
        scene.report_work_status(status)
    }

    /// Mumble changed channel. Remembered, and sent now.
    pub fn voice_channel(&mut self, scene: &mut Scene, name: &str) -> Vec<SceneIntent> {
        name.clone_into(&mut self.voice_channel);
        scene.report_voice_channel(name)
    }

    /// The session joined (or rejoined): both values go to the new room, exactly once each.
    ///
    /// A restart builds a NEW scene, which forgets what the old one was told, so the scene is first
    /// given what this struct remembers (the immediate sends that call returns are dropped: the
    /// connect below sends them) and then [`Scene::on_connected`] emits the status line and the two
    /// messages. A status of `''` and a channel of `''` are not sent, as `wire.md` WIRE-31 says
    /// ("if it has any").
    pub fn after_join(&self, scene: &mut Scene) -> Vec<SceneIntent> {
        if !self.work_status.is_empty() {
            let _ = scene.report_work_status(&self.work_status);
        }
        if !self.voice_channel.is_empty() {
            let _ = scene.report_voice_channel(&self.voice_channel);
        }
        scene.on_connected()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pa_wire::ClientMsg;

    #[derive(Default)]
    struct Rec(Vec<String>);
    impl Subsystems for Rec {
        fn open_matrix(&mut self, dm: Option<&str>) {
            self.0.push(format!("matrix {dm:?}"));
        }
        fn open_admin(&mut self) {
            self.0.push("admin".into());
        }
        fn toggle_mic(&mut self) {
            self.0.push("mic".into());
        }
        fn open_arcade(&mut self, c: i32, r: i32) {
            self.0.push(format!("arcade {c},{r}"));
        }
        fn open_iframe(&mut self, u: &str, o: bool) {
            self.0.push(format!("iframe {u} {o}"));
        }
        fn cue(&mut self, c: SoundCue) {
            self.0.push(format!("cue {c:?}"));
        }
    }

    #[test]
    fn ui_77_every_hook_reaches_its_subsystem_and_nothing_else_does() {
        let mut r = Rec::default();
        assert!(route(
            &mut r,
            &SceneIntent::OpenMatrix {
                dm: Some("@a:b".into())
            }
        ));
        assert!(route(&mut r, &SceneIntent::OpenAdmin));
        assert!(route(&mut r, &SceneIntent::ToggleMic));
        assert!(route(
            &mut r,
            &SceneIntent::Open(DialogRequest::Arcade { col: 3, row: 4 })
        ));
        assert!(route(
            &mut r,
            &SceneIntent::Open(DialogRequest::Iframe {
                url: "https://x".into(),
                overlay: true
            })
        ));
        assert!(route(&mut r, &SceneIntent::Cue(SoundCue::DoneChime)));
        assert_eq!(
            r.0,
            [
                "matrix Some(\"@a:b\")",
                "admin",
                "mic",
                "arcade 3,4",
                "iframe https://x true",
                "cue DoneChime"
            ]
        );
        // Not a subsystem's: chat, status, restart stay with the executor.
        assert!(!route(&mut r, &SceneIntent::Status("x".into())));
        assert!(!route(&mut r, &SceneIntent::Reload));
        // A build that ignores a hook is the default, not an error.
        struct Nothing;
        impl Subsystems for Nothing {}
        assert!(route(&mut Nothing, &SceneIntent::OpenAdmin));
    }

    #[test]
    fn wire_31_and_ui_87_both_values_follow_the_viewer_into_the_next_room_once() {
        let mut p = Presence::default();
        let mut scene = Scene::new("uponu");
        let sent = p.work_status(&mut scene, "working");
        assert!(matches!(
            sent.as_slice(),
            [SceneIntent::Send(ClientMsg::WorkStatus(_))]
        ));
        p.voice_channel(&mut scene, "Lobby");

        // A restart: the new scene knows nothing; the join re-sends exactly one of each.
        let mut next = Scene::new("other");
        let out = p.after_join(&mut next);
        let sends: Vec<_> = out
            .iter()
            .filter_map(|i| match i {
                SceneIntent::Send(m) => Some(m.type_name()),
                _ => None,
            })
            .collect();
        assert_eq!(sends, ["workStatus", "voiceChannel"]);
        assert!(matches!(out[0], SceneIntent::Status(_)));

        // Nothing reported, nothing re-sent (an unconfigured clock says '' and sends nothing).
        let out = Presence::default().after_join(&mut Scene::new("z"));
        assert!(out.iter().all(|i| !matches!(i, SceneIntent::Send(_))));
        // A cleared status is remembered as cleared: it is not resurrected on the next join.
        p.work_status(&mut scene, "");
        let out = p.after_join(&mut Scene::new("z"));
        assert_eq!(
            out.iter()
                .filter(|i| matches!(i, SceneIntent::Send(ClientMsg::WorkStatus(_))))
                .count(),
            0
        );
    }
}
