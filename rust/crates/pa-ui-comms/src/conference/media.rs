//! What the call UI knows about a running call, the same on both platforms: the desktop fills it
//! from the LiveKit engine in `crate::lk` (feature `calls`), the browser from livekit-client
//! (`super::web`). The UI never talks to either engine directly; it holds a [`CallBackend`].

use crate::audio_settings::AudioSettings;

/// `{connected, camOn, micOn, screenOn, error?}` (CONFERENCE-48).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CallState {
    pub connected: bool,
    pub cam_on: bool,
    pub mic_on: bool,
    pub screen_on: bool,
    pub error: Option<String>,
}

impl CallState {
    /// The popup's initial and post-leave state (CONFERENCE-135).
    pub fn idle() -> CallState {
        CallState {
            connected: false,
            cam_on: true,
            mic_on: true,
            screen_on: false,
            error: None,
        }
    }

    /// The head's status: the error, `● live` or `… connecting`.
    pub fn status(&self) -> String {
        match &self.error {
            Some(e) => e.clone(),
            None if self.connected => "● live".into(),
            None => "… connecting".into(),
        }
    }
}

/// A participant (CONFERENCE-55).
#[derive(Debug, Clone, PartialEq)]
pub struct Participant {
    pub identity: String,
    /// `You` for the local participant, the name else the identity for the rest.
    pub name: String,
    pub speaking: bool,
    pub mic_muted: bool,
    pub camera: bool,
    pub is_local: bool,
    /// 0..1 (the local participant is always 1).
    pub volume: f32,
    pub muted_locally: bool,
}

/// One tile of the stage: a participant's camera or a screen share (CONFERENCE-50, 51).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileInfo {
    /// `p:<identity>` / `local-cam`, or `s:<sid>` / `local-screen` — the key frames are read by.
    pub key: String,
    pub identity: String,
    pub screen: bool,
    pub local: bool,
}

/// One device in a picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub label: String,
}

/// The pickers' data (CONFERENCE-80..84).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Devices {
    pub cameras: Vec<Device>,
    pub mics: Vec<Device>,
    pub speakers: Vec<Device>,
    pub cam_id: Option<String>,
    pub mic_id: Option<String>,
    pub speaker_id: Option<String>,
}

/// What the engine reports.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaEvent {
    State(CallState),
    Participants(Vec<Participant>),
    Tiles(Vec<TileInfo>),
    /// Number of screen shares (an area call expands when one appears, CONFERENCE-107).
    Screens(usize),
    /// An accepted chat line (`from` is `You` for our own echo); `at` epoch ms.
    Chat {
        from: String,
        text: String,
        at: f64,
    },
    /// An accepted reaction (one of the five ids).
    Reaction {
        from: String,
        identity: String,
        id: String,
    },
    Notice(String),
    Devices(Devices),
    MicLevel(f32),
    Disconnected(String),
}

/// The latest picture of a tile, straight RGBA.
pub struct Frame<'a> {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: &'a [u8],
}

/// A running call, as the UI drives it.
pub trait CallBackend {
    /// Drain what happened since the last frame.
    fn poll(&mut self) -> Vec<MediaEvent>;
    fn set_mic(&mut self, on: bool);
    fn set_camera(&mut self, on: bool);
    fn set_screen(&mut self, on: bool);
    fn send_chat(&mut self, text: &str);
    fn send_reaction(&mut self, id: &str);
    /// Ask a participant to mute (CONFERENCE-64).
    fn request_mute(&mut self, identity: &str);
    fn set_volume(&mut self, identity: &str, v: f32);
    fn set_muted(&mut self, identity: &str, muted: bool);
    /// The call window's own pickers: the running call only (CONFERENCE-75).
    fn switch_camera(&mut self, id: &str);
    fn switch_mic(&mut self, id: &str);
    fn switch_speaker(&mut self, id: &str);
    /// The shared settings changed (CONFERENCE-72).
    fn apply_audio(&mut self, s: &AudioSettings);
    /// The latest frame of a tile, if it has a picture; `f` runs only when `seq` differs from
    /// `known` (so an unchanged picture is never copied).
    fn with_frame(&mut self, key: &str, known: u64, f: &mut dyn FnMut(Frame<'_>));
    /// Whether anything shows a tile right now, and how big (adaptive stream, CONFERENCE-135).
    fn show_tile(&mut self, key: &str, visible: bool, size: (u32, u32));
    /// Leave and release everything (CONFERENCE-49).
    fn leave(&mut self);
}

/// A call that cannot run here: it reports one state with `error` and does nothing else.
pub struct Unavailable {
    reason: Option<String>,
}

impl Unavailable {
    pub fn new(reason: impl Into<String>) -> Unavailable {
        Unavailable {
            reason: Some(reason.into()),
        }
    }
}

impl CallBackend for Unavailable {
    fn poll(&mut self) -> Vec<MediaEvent> {
        self.reason
            .take()
            .map(|r| {
                vec![MediaEvent::State(CallState {
                    error: Some(r),
                    ..CallState::idle()
                })]
            })
            .unwrap_or_default()
    }
    fn set_mic(&mut self, _: bool) {}
    fn set_camera(&mut self, _: bool) {}
    fn set_screen(&mut self, _: bool) {}
    fn send_chat(&mut self, _: &str) {}
    fn send_reaction(&mut self, _: &str) {}
    fn request_mute(&mut self, _: &str) {}
    fn set_volume(&mut self, _: &str, _: f32) {}
    fn set_muted(&mut self, _: &str, _: bool) {}
    fn switch_camera(&mut self, _: &str) {}
    fn switch_mic(&mut self, _: &str) {}
    fn switch_speaker(&mut self, _: &str) {}
    fn apply_audio(&mut self, _: &AudioSettings) {}
    fn with_frame(&mut self, _: &str, _: u64, _: &mut dyn FnMut(Frame<'_>)) {}
    fn show_tile(&mut self, _: &str, _: bool, _: (u32, u32)) {}
    fn leave(&mut self) {}
}

/// `initials` (CONFERENCE-50): one word → its first two letters uppercased, two or more → the
/// first letter of the first and the last, none → `?`.
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    match words.as_slice() {
        [] => "?".into(),
        [one] => one.chars().take(2).collect::<String>().to_uppercase(),
        [first, .., last] => {
            let mut s: String = first.chars().take(1).collect();
            s.extend(last.chars().take(1));
            s.to_uppercase()
        }
    }
}

/// The five reactions (CONFERENCE-62): wire id, emoji, label. Nothing renders an emoji that came
/// off the network; a peer can only name one of these ids.
pub const REACTIONS: [(&str, &str, &str); 5] = [
    ("up", "👍", "Thumbs up"),
    ("heart", "❤️", "Love it"),
    ("laugh", "😂", "Funny"),
    ("clap", "👏", "Applause"),
    ("party", "🎉", "Celebrate"),
];

pub fn reaction_emoji(id: &str) -> Option<&'static str> {
    REACTIONS.iter().find(|r| r.0 == id).map(|r| r.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conference_50_initials() {
        assert_eq!(initials("ann"), "AN");
        assert_eq!(initials("Ann Lee Smith"), "AS");
        assert_eq!(initials("  "), "?");
        assert_eq!(initials("é"), "É");
    }

    #[test]
    fn conference_48_status() {
        assert_eq!(CallState::idle().status(), "… connecting");
        assert_eq!(
            CallState {
                connected: true,
                ..CallState::idle()
            }
            .status(),
            "● live"
        );
        assert_eq!(
            CallState {
                error: Some("x".into()),
                ..CallState::idle()
            }
            .status(),
            "x"
        );
    }

    #[test]
    fn unavailable_reports_once() {
        let mut u = Unavailable::new("nope");
        assert_eq!(u.poll().len(), 1);
        assert!(u.poll().is_empty());
    }
}
