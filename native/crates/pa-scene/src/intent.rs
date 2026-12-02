//! What goes into the scene as input and what comes out of it as an intent.
//!
//! The scene never touches a network, a window, a dialog or the audio device: everything it
//! decides is returned as a [`SceneIntent`] and executed by pa-app (invariant "views are pure,
//! only pa-app executes").

use pa_shared::consts::{ProtocolCheck, VersionFlag};
use pa_wire::{ChatLine, ClientMsg, ServerMsg};

/// Modifier keys held with a key press. Shift does NOT block a hotkey; the other three do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    /// Control.
    pub ctrl: bool,
    /// Meta / Command / Windows.
    pub meta: bool,
    /// Alt / Option.
    pub alt: bool,
    /// Shift.
    pub shift: bool,
}

/// Pointer and keyboard input in window terms (CSS px, origin top-left of the world view).
#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    /// Pointer press at screen px.
    PointerDown {
        /// x.
        x: f64,
        /// y.
        y: f64,
        /// 0 left, 1 middle, 2 right.
        button: u8,
    },
    /// Pointer move (also while a button is held).
    PointerMove {
        /// x.
        x: f64,
        /// y.
        y: f64,
    },
    /// The cursor left the world view: hover clears (scene.md 3.8, last paragraph).
    PointerLeave,
    /// Pointer release.
    PointerUp {
        /// x.
        x: f64,
        /// y.
        y: f64,
        /// Button.
        button: u8,
        /// The platform's click count for this release (`MouseEvent.detail`); 0 when the platform
        /// gives none, in which case the 350 ms / 20 px rule decides (winit gives none).
        click_count: u32,
    },
    /// A wheel event at screen px; one step per event whatever its magnitude, by the SIGN of `dy`.
    Wheel {
        /// x.
        x: f64,
        /// y.
        y: f64,
        /// Horizontal delta.
        dx: f64,
        /// Vertical delta (positive = scroll down = zoom out).
        dy: f64,
    },
    /// Key press (`KeyboardEvent.code` names: `KeyW`, `ArrowUp`, `Space`, `F8`, ...).
    KeyDown {
        /// Physical key code.
        code: String,
        /// Auto-repeat of a held key.
        repeat: bool,
        /// Modifiers held.
        mods: Mods,
    },
    /// Key release (never gated: a held key can never stick).
    KeyUp(String),
    /// The window lost focus: every held key is released.
    Blur,
}

/// Who owns the keyboard (the inputs of `blocked()` that live outside the scene).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FocusState {
    /// A text field of the chrome has focus (`INPUT`/`TEXTAREA`/`SELECT`/contentEditable).
    pub text_field: bool,
    /// The arcade overlay is open.
    pub arcade_open: bool,
    /// The Matrix client owns focus.
    pub matrix: bool,
}

/// A sound the scene asks for. The audio engine gates by the sound setting and scales by volume.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SoundCue {
    /// "Done" chime: an agent of mine turned `waiting` (SCENE-37).
    DoneChime,
    /// Permission chime: an agent of mine needs approval.
    PermissionChime,
    /// A start-light beep (`go` = the high green note).
    LightsBeep {
        /// All three lamps green.
        go: bool,
    },
    /// The flag: winner fanfare or the plain chime.
    FinishChime {
        /// First place.
        winner: bool,
    },
    /// Engine note update (`update(speed, top, sliding)`), every frame while driving.
    EngineUpdate {
        /// Speed, px/s.
        speed: f64,
        /// Top speed, px/s.
        top: f64,
        /// Skidding.
        sliding: bool,
    },
    /// Stop the engine and the skid noise (`silenceRace`).
    EngineStop,
}

/// Which call a media intent is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallKind {
    /// A conference monitor (`meetingRoom` click action).
    Conference,
    /// A walk-in meeting area (`meetingRoom` tile action).
    MeetingArea,
}

/// The media side of the two call models of scene.md 3.25.
#[derive(Debug, Clone, PartialEq)]
pub enum CallIntent {
    /// Tear down the local call (disconnect the media, close the window, resume Mumble).
    Leave(CallKind),
    /// The server minted a token: open the window and connect.
    Connect {
        /// Which call.
        kind: CallKind,
        /// Window title (conference label / area name).
        title: String,
        /// LiveKit URL.
        url: String,
        /// Token.
        token: String,
        /// Video allowed (`video !== false`).
        video: bool,
    },
    /// `not-configured` or a token without url/token: show "Video not configured on the server."
    NotConfigured {
        /// Which call.
        kind: CallKind,
        /// Window title.
        title: String,
    },
    /// Entering a meeting area: show the ambient popup under this title.
    ShowMeetingArea {
        /// The area's `meetingRoomName`.
        title: Option<String>,
    },
    /// Members standing in another area of the same name (shown as "elsewhere").
    Elsewhere(Vec<String>),
    /// Suspend (`true`) or resume Mumble voice for a call (`conference` / `meetingArea`).
    MumbleSuspend {
        /// Which call.
        kind: CallKind,
        /// Suspend or resume.
        suspend: bool,
    },
}

/// What the chat panel is told.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatEvent {
    /// A line (`chat`, `furnitureSay`).
    Line {
        /// Sender.
        from: String,
        /// Text.
        text: String,
        /// Epoch ms, when the server sent one.
        at: Option<f64>,
        /// Ambient (a talking object: never raises unread).
        ambient: bool,
    },
    /// History replay.
    History(Vec<ChatLine>),
    /// A system line.
    System(String),
}

/// Which dialog the chrome should open.
#[derive(Debug, Clone, PartialEq)]
pub enum DialogRequest {
    /// Portal destinations (also in `SceneView::portal_picker`).
    Portal(Vec<(String, String)>),
    /// Arcade cabinet at this anchor, in this zone.
    Arcade {
        /// Anchor.
        col: i32,
        /// Anchor.
        row: i32,
    },
    /// Time clock panel.
    TimeClock,
    /// "Your meeting rooms" for the remembered kiosk.
    MeetingRooms {
        /// The kiosk the create button validates against.
        kiosk: (i32, i32),
        /// The `meetingRoomList` payload.
        payload: serde_json::Value,
    },
    /// The result of `meetingRoomCreated`.
    MeetingRoomCreated(serde_json::Value),
    /// A page of the world (https only; opened by pa-arcade's helper or the system browser).
    Iframe {
        /// URL as the server sent it.
        url: String,
        /// The `iframeOverlay` setting: float over the world instead of docking.
        overlay: bool,
    },
    /// Television dialog with an upload ticket.
    Tv {
        /// Ticket.
        ticket: String,
        /// A picture is showing now.
        showing: bool,
    },
    /// Scuffle board.
    PetScores(serde_json::Value),
    /// Timing board; consumes the `raceRecords` that preceded it.
    RaceBoard {
        /// The `raceSeason` payload.
        season: serde_json::Value,
        /// The remembered `raceRecords` payload, if one arrived first.
        records: Option<serde_json::Value>,
    },
    /// "`<from>` invites you into their zone “`<label>`”. Join now?" (confirm label `Join`);
    /// answer with [`crate::Scene::respond_invite`].
    InvitePrompt {
        /// Zone slug.
        zone_id: String,
        /// Label (defaults to the id).
        zone_label: String,
        /// Inviter (defaults to `Someone`).
        from_name: String,
    },
    /// "Join the conference “`<label>`”?" (confirm label `Join`); answer with
    /// [`crate::Scene::confirm_conference`].
    ConfirmConference {
        /// Anchor column.
        col: i32,
        /// Anchor row.
        row: i32,
        /// The room name as stored.
        name: Option<String>,
        /// The label shown.
        label: String,
    },
    /// An alert (`This zone is private — ...`).
    Alert(String),
}

/// What the scene asks the app to do.
#[derive(Debug, Clone, PartialEq)]
pub enum SceneIntent {
    /// Send a room message.
    Send(ClientMsg),
    /// Open a dialog.
    Open(DialogRequest),
    /// Restart the session into another zone (replaces `reloadApp()`); `arrive` is one-shot:
    /// an active entry lands at the zone's arrival tile, a plain restart keeps the stored spot.
    Restart {
        /// Zone.
        zone: String,
        /// Active entry.
        arrive: bool,
    },
    /// Persist this zone as the last zone (`pa-last-zone`).
    RememberZone(String),
    /// A sound.
    Cue(SoundCue),
    /// A chat or system line for the chat panel.
    Chat(ChatEvent),
    /// A message the scene keeps no state for: the chrome crate that owns it interprets it
    /// (`zoneMembers`, `userList`, `onlineUsers`, `zoneInviteSent`, `arcade*`, `playerAvatar*`).
    Deliver(ServerMsg),
    /// Set the status line.
    Status(String),
    /// Version gate: the server's protocol differs; offer the update (WIRE-11).
    ProtocolMismatch {
        /// Direction.
        check: ProtocolCheck,
        /// The chip text and standing.
        flag: VersionFlag,
    },
    /// The decoder reported an undecodable synced value (WIRE-12): raise the update chip once.
    StateMismatch(String),
    /// `viewerIdentity` or `agentToken` was applied: refresh whatever shows identity.
    IdentityApplied,
    /// `settingsLoaded` was applied: refresh settings inputs, apply sound and volume.
    SettingsApplied,
    /// F8: toggle the perf overlay.
    TogglePerf,
    /// A press on the world gives the keyboard back to the world: blur the focused field.
    ReleaseFocus,
    /// A press on the world closes the open popover and is still processed as a world click.
    DismissPopovers,
    /// M with an active call: toggle the microphone.
    ToggleMic,
    /// Call media.
    Call(CallIntent),
    /// A map arrived live (after the loading phase): fetch any tileset it names that is missing,
    /// then rebuild the statics.
    LayoutChanged,
    /// The catalog arrived or changed on a map with decals: rebuild the statics now.
    RebuildStatics,
    /// Client-side `/admin-site`: open the admin overlay.
    OpenAdmin,
    /// Client-side `/reload`: reload the app (shell helper, never a bare page reload).
    Reload,
    /// Client-side `/matrix [@user:server]`.
    OpenMatrix {
        /// Direct chat target.
        dm: Option<String>,
    },
    /// An admin kicked this viewer (close code 4100): show the notice, no reconnect.
    Kicked,
    /// The connection dropped: show the reconnect overlay and poll `/health` (first probe after
    /// 1500 ms, then every 2000 ms), then restart.
    Reconnecting,
    /// Join failed with an auth error: re-authenticate (desktop) or go to login.
    ReAuthenticate,
}
