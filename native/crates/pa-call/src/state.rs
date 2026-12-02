//! What views see of a call: [`CallState`] and the pieces it is made of.

use std::collections::VecDeque;

use pa_conference::{BgFilter, DeviceReport, Participant};
use pa_wire::{CallSource, Tile};

/// Which call we are in or approaching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallKey {
    /// Source.
    pub source: CallSource,
    /// Canonical address.
    pub at: Tile,
}

/// How far the active call has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    /// The token was requested, nothing has come back.
    #[default]
    AwaitingToken,
    /// The server has no LiveKit (CONFERENCE-10); the window shows the status and nothing connects.
    Unconfigured,
    /// Token applied, media connecting.
    Connecting,
    /// Connected.
    Connected,
    /// The connection ended without the viewer asking (DEV-CALL-2: the original said
    /// `… connecting` here, which is false).
    Dropped,
}

/// The status in the head of the window and of the popup (CONFERENCE-100, 135).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// `● live`.
    Live,
    /// `… connecting`.
    Connecting,
    /// `○ disconnected` (DEV-CALL-2).
    Disconnected,
    /// The error text.
    Error(String),
}

impl Status {
    /// The text as drawn.
    pub fn text(&self) -> String {
        match self {
            Status::Live => "● live".to_owned(),
            Status::Connecting => "… connecting".to_owned(),
            Status::Disconnected => "○ disconnected".to_owned(),
            Status::Error(e) => e.clone(),
        }
    }
}

/// The status text of a call the server cannot serve (CONFERENCE-10).
pub const NOT_CONFIGURED_TEXT: &str = "Video not configured on the server.";

/// One chat line (CONFERENCE-61).
#[derive(Debug, Clone, PartialEq)]
pub struct ChatLine {
    /// Sender label.
    pub from: String,
    /// Text.
    pub text: String,
    /// Epoch ms.
    pub at_ms: f64,
    /// Our own echo.
    pub local: bool,
}

/// The chat log cap (CONFERENCE-61).
pub const CHAT_LOG_CAP: usize = 200;
/// Toast visible time (CONFERENCE-105), ms.
pub const TOAST_VISIBLE_MS: u64 = 4000;
/// Toast removal time, ms (`out` class at 4000, removed at 4500).
pub const TOAST_REMOVED_MS: u64 = 4500;

/// A toast notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    /// Text.
    pub text: String,
    /// When it was raised.
    pub since_ms: u64,
}

impl Toast {
    /// `None` once removed; otherwise the opacity 1.0 -> 0.0 (fading between 4000 and 4500 ms).
    pub fn opacity(&self, now_ms: u64) -> Option<f32> {
        let age = now_ms.saturating_sub(self.since_ms);
        if age >= TOAST_REMOVED_MS {
            None
        } else if age < TOAST_VISIBLE_MS {
            Some(1.0)
        } else {
            Some(
                1.0 - (age - TOAST_VISIBLE_MS) as f32
                    / (TOAST_REMOVED_MS - TOAST_VISIBLE_MS) as f32,
            )
        }
    }
}

/// One rising emoji (CONFERENCE-63).
#[derive(Debug, Clone, PartialEq)]
pub struct Particle {
    /// The emoji.
    pub emoji: &'static str,
    /// Left position, 3..94 %.
    pub left_pct: f32,
    /// Size, 1.6..3.1 rem.
    pub size_rem: f32,
    /// Horizontal drift, -90..90 px.
    pub drift_px: f32,
    /// Rotation, -40..40 degrees.
    pub rot_deg: f32,
    /// Spawn time.
    pub born_ms: u64,
    /// Delay before it appears, 0..500 ms.
    pub delay_ms: u64,
    /// Rise duration, 2400..3400 ms.
    pub dur_ms: u64,
}

impl Particle {
    /// Lifetime including the delay, capped at 4200 ms.
    pub fn life_ms(&self) -> u64 {
        (self.delay_ms + self.dur_ms).min(PARTICLE_LIFE_CAP_MS)
    }
}

/// The hero emoji with the sender's name (shown 1700 ms at 50 % x, 44 % y).
#[derive(Debug, Clone, PartialEq)]
pub struct Hero {
    /// Emoji.
    pub emoji: &'static str,
    /// Sender label.
    pub name: String,
    /// Spawn time.
    pub born_ms: u64,
}

/// A badge over the sender's tile (2600 ms).
#[derive(Debug, Clone, PartialEq)]
pub struct Badge {
    /// Identity.
    pub identity: String,
    /// Emoji.
    pub emoji: &'static str,
    /// Spawn time.
    pub born_ms: u64,
}

/// Particles per reaction.
pub const PARTICLES_PER_REACTION: usize = 11;
/// Alive particles cap.
pub const PARTICLE_CAP: usize = 90;
/// Particle lifetime cap, ms.
pub const PARTICLE_LIFE_CAP_MS: u64 = 4200;
/// Hero lifetime, ms.
pub const HERO_MS: u64 = 1700;
/// Tile badge lifetime, ms.
pub const BADGE_MS: u64 = 2600;

/// The reaction effects in flight.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fx {
    /// Rising emoji.
    pub particles: Vec<Particle>,
    /// The hero.
    pub hero: Option<Hero>,
    /// Tile badges.
    pub badges: Vec<Badge>,
}

/// Emoji of a reaction id (CONFERENCE-62).
pub fn reaction_emoji(id: &str) -> Option<&'static str> {
    Some(match id {
        "up" => "👍",
        "heart" => "❤️",
        "laugh" => "😂",
        "clap" => "👏",
        "party" => "🎉",
        _ => return None,
    })
}

/// Label of a reaction id.
pub fn reaction_label(id: &str) -> &'static str {
    match id {
        "up" => "Thumbs up",
        "heart" => "Love it",
        "laugh" => "Funny",
        "clap" => "Applause",
        "party" => "Celebrate",
        _ => "",
    }
}

impl Fx {
    /// Starts a reaction: up to 11 particles within the global cap of 90, replaces the hero, adds
    /// the sender's badge. `rnd` yields uniform 0..1.
    pub fn spawn(
        &mut self,
        id: &str,
        from: &str,
        identity: &str,
        now_ms: u64,
        rnd: &mut dyn FnMut() -> f32,
    ) {
        let Some(emoji) = reaction_emoji(id) else {
            return;
        };
        let room = PARTICLE_CAP.saturating_sub(self.particles.len());
        for _ in 0..PARTICLES_PER_REACTION.min(room) {
            self.particles.push(Particle {
                emoji,
                left_pct: 3.0 + rnd() * 91.0,
                size_rem: 1.6 + rnd() * 1.5,
                drift_px: -90.0 + rnd() * 180.0,
                rot_deg: -40.0 + rnd() * 80.0,
                born_ms: now_ms,
                delay_ms: (rnd() * 500.0) as u64,
                dur_ms: 2400 + (rnd() * 1000.0) as u64,
            });
        }
        self.hero = Some(Hero {
            emoji,
            name: from.to_owned(),
            born_ms: now_ms,
        });
        self.badges.retain(|b| b.identity != identity);
        self.badges.push(Badge {
            identity: identity.to_owned(),
            emoji,
            born_ms: now_ms,
        });
    }

    /// Drops what has run out.
    pub fn prune(&mut self, now_ms: u64) {
        self.particles
            .retain(|p| now_ms.saturating_sub(p.born_ms) < p.life_ms());
        if self
            .hero
            .as_ref()
            .is_some_and(|h| now_ms.saturating_sub(h.born_ms) >= HERO_MS)
        {
            self.hero = None;
        }
        self.badges
            .retain(|b| now_ms.saturating_sub(b.born_ms) < BADGE_MS);
    }

    /// Nothing in flight.
    pub fn is_empty(&self) -> bool {
        self.particles.is_empty() && self.hero.is_none() && self.badges.is_empty()
    }

    /// The next moment something expires.
    pub fn next_deadline(&self) -> Option<u64> {
        let p = self.particles.iter().map(|p| p.born_ms + p.life_ms());
        let h = self.hero.iter().map(|h| h.born_ms + HERO_MS);
        let b = self.badges.iter().map(|b| b.born_ms + BADGE_MS);
        p.chain(h).chain(b).min()
    }
}

/// Controller state as views see it.
#[derive(Debug, Clone, Default)]
pub struct CallState {
    /// The active call.
    pub active: Option<CallKey>,
    /// How far it has got.
    pub phase: Phase,
    /// Title from the layout (monitor label or area name; may be empty for an unnamed area).
    pub title: String,
    /// The engine's own state (connected, mic/cam/screen, connect error).
    pub engine: pa_conference::decide::CallState,
    /// Participants.
    pub participants: Vec<Participant>,
    /// Stage tiles (cameras and screen shares).
    pub tiles: Vec<pa_conference::Tile>,
    /// Number of screen shares.
    pub screens: usize,
    /// Video allowed (token reply).
    pub video: bool,
    /// Members of a walk-in area elsewhere on the map (CONFERENCE-12, 135).
    pub elsewhere: Vec<String>,
    /// Device lists.
    pub devices: DeviceReport,
    /// The filter in force.
    pub filter: BgFilter,
    /// Live microphone level 0..1.
    pub mic_level: f32,
    /// Chat log.
    pub chat: VecDeque<ChatLine>,
    /// The toast.
    pub toast: Option<Toast>,
    /// Reaction effects.
    pub fx: Fx,
    /// An area call shown in the full window instead of the popup (CONFERENCE-106).
    pub expanded: bool,
    /// The popup is minimised to its header.
    pub minimised: bool,
    /// Mumble is suspended on our behalf.
    pub mumble_suspended: bool,
    /// Bumps whenever the window is opened or closed, so a view can reset its own state
    /// (`resetStage`, CONFERENCE-108's useful half).
    pub window_epoch: u32,
    /// The clock, ms (set by the controller).
    pub now_ms: u64,
}

impl CallState {
    /// The status shown in the head.
    pub fn status(&self) -> Status {
        match self.phase {
            Phase::Unconfigured => Status::Error(NOT_CONFIGURED_TEXT.to_owned()),
            Phase::Connected => Status::Live,
            Phase::Dropped => Status::Disconnected,
            Phase::AwaitingToken | Phase::Connecting => match &self.engine.error {
                Some(e) => Status::Error(e.clone()),
                None => Status::Connecting,
            },
        }
    }

    /// Whether the full window is up: a monitor call always, an area call once expanded.
    pub fn window_open(&self) -> bool {
        match self.active {
            Some(k) => k.source == CallSource::Furniture || self.expanded,
            None => false,
        }
    }

    /// Whether the mini popup is up (an area call that is not expanded).
    pub fn popup_open(&self) -> bool {
        matches!(self.active, Some(k) if k.source == CallSource::Tile) && !self.expanded
    }

    /// The window title, `📹 <label>` (CONFERENCE-13).
    pub fn window_title(&self) -> String {
        match self.active {
            Some(k) if k.source == CallSource::Furniture => {
                format!("📹 {}", conference_label(&self.title, k.at.col, k.at.row))
            }
            Some(_) => format!(
                "📹 {}",
                if self.title.is_empty() {
                    "Meeting area"
                } else {
                    &self.title
                }
            ),
            None => String::new(),
        }
    }

    /// The popup title, `🤝 <name>` or `🤝 Meeting area`.
    pub fn popup_title(&self) -> String {
        if self.title.is_empty() {
            "🤝 Meeting area".to_owned()
        } else {
            format!("🤝 {}", self.title)
        }
    }

    /// The `· N person|people` subtitle (CONFERENCE-57); empty with nobody listed.
    pub fn subtitle(&self) -> String {
        match self.participants.len() {
            0 => String::new(),
            1 => "· 1 person".to_owned(),
            n => format!("· {n} people"),
        }
    }

    /// Whether the call is connected and the mic is on.
    pub fn mic_on(&self) -> bool {
        self.engine.mic_on
    }

    /// The "elsewhere" line of the popup (CONFERENCE-135): empty when nobody; the first 3 names
    /// plus ` +<rest>`.
    pub fn elsewhere_line(&self) -> Option<String> {
        if self.elsewhere.is_empty() {
            return None;
        }
        let shown = self
            .elsewhere
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let rest = self.elsewhere.len().saturating_sub(3);
        Some(if rest > 0 {
            format!("📍 elsewhere in this room: {shown} +{rest}")
        } else {
            format!("📍 elsewhere in this room: {shown}")
        })
    }
}

/// `conferenceLabel(name, col, row)`: the trimmed name, else `Monitor (<col>, <row>)`.
pub fn conference_label(name: &str, col: i32, row: i32) -> String {
    let t = pa_shared::js::trim(name);
    if t.is_empty() {
        format!("Monitor ({col}, {row})")
    } else {
        t.to_owned()
    }
}
