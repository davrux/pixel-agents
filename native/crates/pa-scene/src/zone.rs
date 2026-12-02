//! Zone choice, zone travel, join failure and leave handling (SCENE-02, 06, 07, 08; WIRE-17,
//! WIRE-18; HTTP-35).
//!
//! The TypeScript reloads the whole page for every zone change and keeps three values across the
//! reload: `pa-last-zone` (localStorage), the one-shot `pa-arrive` flag (sessionStorage) and the
//! `?zone=` query. Natively a zone change is a RESTART intent: the app tears the session down and
//! builds a new scene for the zone, with the arrive flag in memory and the last zone in the
//! profile.

use crate::Scene;
use crate::intent::{DialogRequest, SceneIntent};
use pa_shared::consts::{DEFAULT_ZONE, KICK_CLOSE_CODE};
use pa_shared::enums::WorkStatus;
use pa_shared::names::{is_zone_id, resolve_zone};
use pa_wire::ClientMsg;

/// What `open()` decided (scene.md 3.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneChoice {
    /// The zone to join.
    pub zone: String,
    /// An active entry: the server lands the viewer at the zone's arrival tile instead of the
    /// stored spot.
    pub arrive: bool,
}

/// `currentZone()` and the start of `open()`: the first valid of the explicit request (a command
/// line flag or deep link), the stored last zone and the default zone; `arrive` is true iff the
/// one-shot flag names exactly this zone. The caller consumes the flag and stores `zone` as the
/// last zone (`RememberZone`) on every connect.
pub fn select_zone(
    requested: Option<&str>,
    last: Option<&str>,
    arrive_flag: Option<&str>,
) -> ZoneChoice {
    let zone = resolve_zone(requested, last);
    let arrive = arrive_flag == Some(zone.as_str());
    ZoneChoice { zone, arrive }
}

/// Why the join failed, classified by pa-net (WIRE-13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinFailure {
    /// An authentication error (not zone-locked, not forbidden).
    Auth,
    /// The requested zone is private and this viewer has no access.
    Forbidden,
    /// The zone is password-locked; the world client never prompts for a password.
    ZoneLocked(String),
    /// Anything else.
    Other(String),
}

impl Scene {
    /// `goToZone`: ignores a non-slug id; remembers the zone and restarts into it with the
    /// one-shot arrive flag (the menu, the zones panel, `zoneTransition` and an accepted invite
    /// all end here).
    pub fn go_to_zone(&mut self, zone: &str) -> Vec<SceneIntent> {
        if !is_zone_id(zone) {
            return Vec::new();
        }
        // Our own navigation, not a dropped connection.
        self.leaving_intentionally = true;
        vec![
            SceneIntent::RememberZone(zone.to_owned()),
            SceneIntent::Restart {
                zone: zone.to_owned(),
                arrive: true,
            },
        ]
    }

    /// The join succeeded: the status line and the state that is re-sent to every new room
    /// (each zone is its own room instance, so a status reported to the last one means nothing).
    pub fn on_connected(&mut self) -> Vec<SceneIntent> {
        let mut out = vec![SceneIntent::Status("connected".to_owned())];
        if !self.work_status.is_empty()
            && let Some(s) = WorkStatus::parse(&self.work_status)
        {
            out.push(SceneIntent::Send(ClientMsg::WorkStatus(s)));
        }
        if !self.voice_channel.is_empty() {
            out.push(SceneIntent::Send(ClientMsg::VoiceChannel(
                self.voice_channel.clone(),
            )));
        }
        out
    }

    /// The join failed (SCENE-06): re-authenticate, fall back to the default zone, or show it.
    /// Nothing prompts for a zone password.
    pub fn on_join_failed(&mut self, failure: JoinFailure) -> Vec<SceneIntent> {
        match failure {
            JoinFailure::Auth => vec![
                SceneIntent::Status("session expired \u{2014} signing in\u{2026}".to_owned()),
                SceneIntent::ReAuthenticate,
            ],
            JoinFailure::Forbidden => {
                if self.view.zone != DEFAULT_ZONE {
                    vec![
                        SceneIntent::Status(
                            "that zone is private \u{2014} returning to the default zone\u{2026}"
                                .to_owned(),
                        ),
                        SceneIntent::RememberZone(DEFAULT_ZONE.to_owned()),
                        SceneIntent::Restart {
                            zone: DEFAULT_ZONE.to_owned(),
                            arrive: false,
                        },
                    ]
                } else {
                    vec![
                        SceneIntent::Status("this zone is private".to_owned()),
                        SceneIntent::Open(DialogRequest::Alert(
                            "This zone is private \u{2014} ask its owner to add you to the access list or invite you in."
                                .to_owned(),
                        )),
                    ]
                }
            }
            JoinFailure::ZoneLocked(m) | JoinFailure::Other(m) => {
                vec![SceneIntent::Status(format!("connection failed: {m}"))]
            }
        }
    }

    /// The socket closed (SCENE-07). The race sound is silenced FIRST, where the connection
    /// actually ends: the render loop that would stop it is exactly what sleeps. A kick (4100)
    /// shows the notice and never reconnects; a close the viewer did not ask for, other than a
    /// plain 1000, starts the reconnect (once). A 1000 close shows nothing and the world freezes
    /// on its last state (source behaviour).
    pub fn on_leave(&mut self, code: u16) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        self.silence_race(&mut out);
        if code == KICK_CLOSE_CODE {
            self.leaving_intentionally = true;
            out.push(SceneIntent::Kicked);
            return out;
        }
        if !self.leaving_intentionally && code != 1000 && !self.reconnecting {
            self.reconnecting = true;
            out.push(SceneIntent::Reconnecting);
        }
        out
    }

    /// The desktop app's TimeTracking status changed (`reportWorkStatus`): remembered, so it is
    /// re-sent on every connect, and sent now. `''` means not configured.
    pub fn report_work_status(&mut self, status: &str) -> Vec<SceneIntent> {
        self.work_status = status.to_owned();
        match WorkStatus::parse(status) {
            Some(s) => vec![SceneIntent::Send(ClientMsg::WorkStatus(s))],
            None => Vec::new(),
        }
    }

    /// The Mumble channel changed (`reportVoiceChannel`): remembered and sent; `''` = no channel.
    pub fn report_voice_channel(&mut self, name: &str) -> Vec<SceneIntent> {
        self.voice_channel = name.to_owned();
        vec![SceneIntent::Send(ClientMsg::VoiceChannel(name.to_owned()))]
    }

    /// The viewer answered an invite prompt. Declining is also sent; nothing moves until the
    /// server answers `zoneInviteAccepted`.
    pub fn respond_invite(&mut self, zone_id: &str, accept: bool) -> Vec<SceneIntent> {
        vec![SceneIntent::Send(ClientMsg::ZoneInviteRespond {
            zone_id: zone_id.to_owned(),
            accept,
        })]
    }

    /// The portal picker's button: sends `portalGo` and closes the picker.
    pub fn portal_go(&mut self, zone: &str) -> Vec<SceneIntent> {
        self.view.portal_picker = None;
        vec![SceneIntent::Send(ClientMsg::PortalGo(zone.to_owned()))]
    }

    /// The portal picker's Cancel.
    pub fn portal_cancel(&mut self) {
        self.view.portal_picker = None;
    }

    /// The camera-follow checkbox: sent, mirrored, and turning it on clears any drag detach so the
    /// camera recentres at once.
    pub fn set_camera_follow(&mut self, enabled: bool) -> Vec<SceneIntent> {
        self.view.settings.camera_follow = enabled;
        if enabled {
            self.view.camera.reattach();
        }
        vec![SceneIntent::Send(ClientMsg::SetCameraFollow(enabled))]
    }
}
