//! The decisions of `LiveKitConference.ts` that do not need a network to be tested: what a failed
//! publish says (4.4), which branch a mic toggle takes (4.5), the device re-read debounce (4.8),
//! what a change of the shared audio settings does to a running call (CONFERENCE-72, 75) and the
//! state callback (CONFERENCE-48). The engine calls these; the tests at the foot of this file pin them.

use crate::BgFilter;

/// `{connected, camOn, micOn, screenOn, error?}` (CONFERENCE-48). Emitted on connect, on every
/// toggle and on every disconnect; teardown resets the three flags BEFORE it is emitted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CallState {
    /// The room is connected.
    pub connected: bool,
    /// A camera track is published.
    pub cam_on: bool,
    /// The microphone is published and not muted.
    pub mic_on: bool,
    /// A screen share is published.
    pub screen_on: bool,
    /// The connect failure (CONFERENCE-41), if that is what this state reports.
    pub error: Option<String>,
}

impl CallState {
    /// The state after teardown (CONFERENCE-49): nothing is published.
    pub fn torn_down(&self) -> CallState {
        CallState {
            connected: false,
            cam_on: false,
            mic_on: false,
            screen_on: false,
            error: None,
        }
    }
}

/// Why a device could not be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureError {
    /// The OS refused the permission (macOS camera/microphone consent, a portal denial). The
    /// original's `NotAllowedError`.
    Denied,
    /// Anything else: none present, busy, unsupported. The text is the one shown after `No ...:`.
    Failed(String),
}

/// How to get a permission back, worded for the platform in front of us (D-3: the browser
/// wording has no referent here). The wording lives with the platform ([`crate::platform`]).
pub fn permission_hint() -> &'static str {
    crate::platform::current().permission_hint()
}

/// What `publishLocalMedia` ends up with, from what each device did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishOutcome {
    /// A camera track is published.
    pub cam_on: bool,
    /// A microphone track is published.
    pub mic_on: bool,
    /// The notice to show, if any.
    pub notice: Option<String>,
}

/// conference.md 4.4 without the combined capture a browser needs for its single prompt: the
/// microphone is tried first ("a meeting survives without a picture, not without sound"), then
/// the camera unless `enable_camera` is false. `cam` is `None` when it was not attempted.
///
/// The `Denied` branch keeps the original wording (`Camera blocked — joined with microphone only.`
/// and `Camera and microphone blocked.`); a camera that merely failed gets the `No <dead>: ...`
/// line, whose text is the first error's message or `device unavailable`.
pub fn publish_outcome(
    enable_camera: bool,
    mic: &Result<(), CaptureError>,
    cam: Option<&Result<(), CaptureError>>,
) -> PublishOutcome {
    let mic_on = mic.is_ok();
    if !enable_camera {
        return PublishOutcome {
            cam_on: false,
            mic_on,
            notice: (!mic_on).then(|| "No microphone: device unavailable.".to_owned()),
        };
    }
    let cam_res = cam
        .cloned()
        .unwrap_or(Err(CaptureError::Failed(String::new())));
    let cam_on = cam_res.is_ok();
    if cam_res == Err(CaptureError::Denied) {
        let hint = permission_hint();
        return PublishOutcome {
            cam_on: false,
            mic_on,
            notice: Some(if mic_on {
                format!("Camera blocked — joined with microphone only. {hint}")
            } else {
                format!("Camera and microphone blocked. {hint}")
            }),
        };
    }
    let dead: Vec<&str> = [
        (!cam_on).then_some("camera"),
        (!mic_on).then_some("microphone"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let notice = (!dead.is_empty()).then(|| {
        let why = [mic.as_ref().err(), cam_res.as_ref().err()]
            .into_iter()
            .flatten()
            .find_map(|e| match e {
                CaptureError::Failed(m) if !m.is_empty() => Some(m.clone()),
                _ => None,
            })
            .unwrap_or_else(|| "device unavailable".to_owned());
        format!("No {}: {why}", dead.join(" or "))
    });
    PublishOutcome {
        cam_on,
        mic_on,
        notice,
    }
}

/// The branch of `toggleMic` (conference.md 4.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicToggle {
    /// No publication of ours, but another one exists: switch THAT one (`setMicrophoneEnabled`).
    /// Native publishes only its own track, so the engine never takes this branch.
    ForeignPublication,
    /// No publication: acquire and publish when turning on, stay off when turning off.
    Publish,
    /// A publication of ours: unmute or mute it, no republish (CONFERENCE-45).
    MutePublication,
}

/// `toggleMic`'s decision from what exists.
pub fn decide_mic_toggle(has_own_publication: bool, has_foreign_publication: bool) -> MicToggle {
    match (has_own_publication, has_foreign_publication) {
        (false, true) => MicToggle::ForeignPublication,
        (false, false) => MicToggle::Publish,
        (true, _) => MicToggle::MutePublication,
    }
}

/// How long after a device change the list is read again (`DEVICE_SETTLE_MS`).
pub const DEVICE_SETTLE_MS: u64 = 800;

/// The re-read after a device change (CONFERENCE-80, 4.8): the list is reported at once and again
/// [`DEVICE_SETTLE_MS`] later, and a second change inside that window restarts the timer.
#[derive(Debug, Clone, Default)]
pub struct Settle {
    due_at: Option<u64>,
}

impl Settle {
    /// A device change at `now_ms`: report now (the caller does) and re-arm the timer.
    pub fn changed(&mut self, now_ms: u64) {
        self.due_at = Some(now_ms + DEVICE_SETTLE_MS);
    }

    /// When the second read is due, if one is pending.
    pub fn deadline(&self) -> Option<u64> {
        self.due_at
    }

    /// Whether the second read is due at `now_ms`; consumes it when it is.
    pub fn take_due(&mut self, now_ms: u64) -> bool {
        match self.due_at {
            Some(t) if now_ms >= t => {
                self.due_at = None;
                true
            }
            _ => false,
        }
    }

    /// Teardown cancels a pending read (CONFERENCE-49).
    pub fn cancel(&mut self) {
        self.due_at = None;
    }
}

/// The shared audio settings a call follows (conference.md 3.7).
#[derive(Debug, Clone, PartialEq)]
pub struct AudioSettings {
    /// Capture device id, `""` = system default.
    pub mic_id: String,
    /// Output device id, `""` = system default.
    pub speaker_id: String,
    /// Playback master, 0..2.
    pub master: f32,
    /// Input gain, 0..20.
    pub mic_gain: f32,
    /// Voice-activity threshold, 0..1.
    pub mic_threshold: f32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            mic_id: String::new(),
            speaker_id: String::new(),
            master: 1.0,
            mic_gain: 1.0,
            mic_threshold: 0.0,
        }
    }
}

/// One effect of a settings change on a running call.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingAction {
    /// Route playback to this output.
    Speaker(String),
    /// Capture from this input.
    Mic(String),
    /// Input gain.
    Gain(f32),
    /// Voice-activity threshold.
    Threshold(f32),
    /// Playback master changed: re-apply every audible participant's volume.
    Volumes,
}

/// What a settings change does to a running call, in the order of `applyAudioSettings`: speaker,
/// mic, gain, threshold, volumes (CONFERENCE-72).
///
/// DEV-CONF-2: the TypeScript compared the STORED device with what the call is on, so any later
/// settings change (dragging the gain slider) put the stored microphone and speaker back and
/// undid a choice made in the call's own picker (CONFERENCE-75). A device is applied here only when
/// the setting itself changed, and `System default` (`""`) still does not switch a running call.
pub fn settings_actions(prev: &AudioSettings, next: &AudioSettings) -> Vec<SettingAction> {
    let mut out = Vec::new();
    if !next.speaker_id.is_empty() && next.speaker_id != prev.speaker_id {
        out.push(SettingAction::Speaker(next.speaker_id.clone()));
    }
    if !next.mic_id.is_empty() && next.mic_id != prev.mic_id {
        out.push(SettingAction::Mic(next.mic_id.clone()));
    }
    out.push(SettingAction::Gain(next.mic_gain));
    out.push(SettingAction::Threshold(next.mic_threshold));
    out.push(SettingAction::Volumes);
    out
}

/// The notice a mute request produces on the target (CONFERENCE-64).
pub fn muted_you_notice(by: &str) -> String {
    format!("{by} muted you. Press 🎙 Mic to unmute.")
}

/// The notice the requester sees (CONFERENCE-64).
pub fn asked_to_mute_notice(name: &str) -> String {
    format!("Asked {name} to mute.")
}

/// CONFERENCE-03: a monitor's media connects only once the roster broadcast shows our own player id
/// AND a pending monitor with the same `"col,row"` key exists; only then is
/// `meetingRoomToken {col, row, source: 'furniture'}` sent.
pub fn monitor_may_request_token(
    roster_has_me: bool,
    pending_monitor_key: Option<&str>,
    roster_key: &str,
) -> bool {
    roster_has_me && pending_monitor_key == Some(roster_key)
}

/// CONFERENCE-93.
pub const FILTER_SAVED_NOTICE: &str = "Filter saved — it applies as soon as your camera is on.";
/// The camera stopped by itself (unplugged, or it only returned errors): native only, the browser
/// ends the track and the original's tile simply froze (DEV-CONF-8).
pub const CAMERA_ENDED_NOTICE: &str = "The camera stopped working and was turned off.";

/// CONFERENCE-43, natively (DEV-CONF-7): there is no insecure-context state to explain, so the
/// notice is for the one situation that remains, a machine with no capture device at all.
pub const NO_MEDIA_DEVICES_NOTICE: &str =
    "No camera or microphone found — you can watch and listen, but not publish.";

/// Whether this machine has nothing to publish with (CONFERENCE-43): the microphone could not be
/// opened, there is no camera backend in this build and the OS lists no input device.
pub fn no_media_devices(
    camera_backend: bool,
    mic_inputs: usize,
    mic: &Result<(), CaptureError>,
) -> bool {
    mic.is_err() && !camera_backend && mic_inputs == 0
}

/// Sorts an OS error text into [`CaptureError::Denied`] (a permission refusal: V4L2's `EACCES`,
/// AVFoundation's and WASAPI's "not authorized") or [`CaptureError::Failed`] with the text. The
/// OSes give no typed answer through nokhwa and cpal, so it is the message that tells.
pub fn classify_open_error(msg: &str) -> CaptureError {
    let l = msg.to_lowercase();
    const DENIED: [&str; 6] = [
        "permission denied",
        "eacces",
        "not authorized",
        "not authorised",
        "access denied",
        "operation not permitted",
    ];
    if DENIED.iter().any(|d| l.contains(d)) {
        CaptureError::Denied
    } else {
        CaptureError::Failed(msg.to_owned())
    }
}

/// The filter that is really in force after applying `want` (CONFERENCE-92): `None` after a
/// failure, whatever was asked.
pub fn effective_filter(want: &BgFilter, failed: bool) -> BgFilter {
    if failed { BgFilter::None } else { *want }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(m: &str) -> Result<(), CaptureError> {
        Err(CaptureError::Failed(m.into()))
    }

    #[test]
    fn conference_03_a_monitor_waits_for_the_roster_and_its_pending_key() {
        assert!(monitor_may_request_token(true, Some("4,7"), "4,7"));
        assert!(
            !monitor_may_request_token(false, Some("4,7"), "4,7"),
            "not in the roster yet"
        );
        assert!(
            !monitor_may_request_token(true, None, "4,7"),
            "nothing pending"
        );
        assert!(
            !monitor_may_request_token(true, Some("4,8"), "4,7"),
            "another monitor's key"
        );
    }

    #[test]
    fn conference_42_degrades_to_what_works() {
        let o = publish_outcome(true, &Ok(()), Some(&Ok(())));
        assert_eq!((o.cam_on, o.mic_on, o.notice), (true, true, None));
        let o = publish_outcome(true, &Ok(()), Some(&e("busy")));
        assert_eq!(
            (o.cam_on, o.mic_on, o.notice.as_deref()),
            (false, true, Some("No camera: busy"))
        );
        let o = publish_outcome(true, &e("none"), Some(&e("busy")));
        assert_eq!(o.notice.as_deref(), Some("No camera or microphone: none"));
        let o = publish_outcome(true, &e(""), Some(&Ok(())));
        assert_eq!(
            o.notice.as_deref(),
            Some("No microphone: device unavailable")
        );
    }

    #[test]
    fn conference_42_denied_camera_keeps_the_original_wording() {
        let o = publish_outcome(true, &Ok(()), Some(&Err(CaptureError::Denied)));
        assert!(
            o.notice
                .unwrap()
                .starts_with("Camera blocked — joined with microphone only. ")
        );
        let o = publish_outcome(true, &e("x"), Some(&Err(CaptureError::Denied)));
        assert!(
            o.notice
                .unwrap()
                .starts_with("Camera and microphone blocked. ")
        );
        assert!(!o.cam_on && !o.mic_on);
    }

    #[test]
    fn conference_11_video_false_asks_for_no_camera() {
        let o = publish_outcome(false, &Ok(()), None);
        assert_eq!((o.cam_on, o.mic_on, o.notice), (false, true, None));
        let o = publish_outcome(false, &e("x"), None);
        assert_eq!(
            o.notice.as_deref(),
            Some("No microphone: device unavailable.")
        );
    }

    #[test]
    fn conference_45_toggle_branches() {
        assert_eq!(decide_mic_toggle(true, false), MicToggle::MutePublication);
        assert_eq!(decide_mic_toggle(true, true), MicToggle::MutePublication);
        assert_eq!(
            decide_mic_toggle(false, true),
            MicToggle::ForeignPublication
        );
        assert_eq!(decide_mic_toggle(false, false), MicToggle::Publish);
    }

    #[test]
    fn conference_80_second_read_restarts_inside_the_window() {
        let mut s = Settle::default();
        s.changed(1_000);
        assert!(!s.take_due(1_799));
        s.changed(1_500);
        assert!(!s.take_due(2_000), "restarted at 1500");
        assert!(s.take_due(2_300));
        assert!(!s.take_due(9_000), "consumed");
        s.changed(0);
        s.cancel();
        assert_eq!(s.deadline(), None);
    }

    #[test]
    fn conference_75_a_gain_change_does_not_undo_an_in_call_device_choice() {
        let a = AudioSettings {
            mic_id: "stored".into(),
            speaker_id: "spk".into(),
            ..AudioSettings::default()
        };
        let b = AudioSettings {
            mic_gain: 7.0,
            ..a.clone()
        };
        assert_eq!(
            settings_actions(&a, &b),
            vec![
                SettingAction::Gain(7.0),
                SettingAction::Threshold(0.0),
                SettingAction::Volumes
            ]
        );
        let c = AudioSettings {
            mic_id: "other".into(),
            speaker_id: String::new(),
            ..b.clone()
        };
        assert_eq!(
            settings_actions(&b, &c),
            vec![
                SettingAction::Mic("other".into()),
                SettingAction::Gain(7.0),
                SettingAction::Threshold(0.0),
                SettingAction::Volumes
            ],
            "system default does not switch a running call, a new mic does"
        );
    }

    #[test]
    fn conference_48_teardown_resets_the_flags() {
        let s = CallState {
            connected: true,
            cam_on: true,
            mic_on: true,
            screen_on: true,
            error: Some("x".into()),
        };
        assert_eq!(s.torn_down(), CallState::default());
    }

    #[test]
    fn conference_42_an_os_refusal_is_denied_and_anything_else_is_failed() {
        for m in [
            "Could not open device: Permission denied (os error 13)",
            "EACCES",
            "Camera access not authorized",
            "Access Denied",
        ] {
            assert_eq!(classify_open_error(m), CaptureError::Denied, "{m}");
        }
        assert_eq!(
            classify_open_error("Device or resource busy"),
            CaptureError::Failed("Device or resource busy".into())
        );
        // And the notice it leads to is the original's wording.
        let o = publish_outcome(
            true,
            &Ok(()),
            Some(&Err(classify_open_error("Permission denied"))),
        );
        assert!(
            o.notice
                .as_deref()
                .is_some_and(|n| n.starts_with("Camera blocked")),
            "{o:?}"
        );
    }

    #[test]
    fn conference_43_no_device_at_all_is_told_from_a_failing_one() {
        let bad = e("device unavailable");
        assert!(no_media_devices(false, 0, &bad));
        assert!(!no_media_devices(true, 0, &bad), "a camera backend exists");
        assert!(!no_media_devices(false, 1, &bad), "an input is listed");
        assert!(!no_media_devices(false, 0, &Ok(())), "the microphone works");
        assert!(NO_MEDIA_DEVICES_NOTICE.contains("watch and listen"));
    }
}
