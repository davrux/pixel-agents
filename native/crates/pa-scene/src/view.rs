//! The read-only view the draw list and the chrome crates read, and the types it is made of.
//!
//! Every record here is the scene's own mirror of one synced entity (SCENE-10..12): the synced
//! fields copied with the conversions of scene.md 3.5, the interpolation state of pa-motion, and
//! the animation clocks. Nothing outside [`crate::Scene`] writes them.

use crate::ordered::Ordered;
use pa_motion::anim::{CharClock, WarpClock};
use pa_motion::interp::{Kart, KartSnap, Pawn};
use pa_motion::{Camera, idle::BusyReason};
use pa_shared::enums::{
    CharacterPose, CharacterState, ControllerKind, Direction, PetKind, PetState,
};
use pa_shared::layout::{Catalog, FurnitureInstance, OfficeLayout, PlacedFurniture};
use pa_shared::race::{HudDriver, RacePhase};
use pa_shared::templates::TemplateStore;
use pa_wire::{RaceSync, ViewerIdentity, ViewerSettings};

/// A character (HUMAN, AGENT or RACER pawn) as the draw list and chrome see it (SCENE-10).
#[derive(Debug, Clone, PartialEq)]
pub struct CharacterView {
    /// Pawn id (the map key).
    pub id: i32,
    /// Drawn and synced position (`x ?? tx`, interpolated on frames that run the sync step).
    pub pawn: Pawn,
    /// Validated direction (a synced value outside 0..=3 draws as DOWN, WIRE-12).
    pub dir: Direction,
    /// Coarse state; `None` for a string this build does not know.
    pub state: Option<CharacterState>,
    /// Pose (an unknown string reads `idle`).
    pub pose: CharacterPose,
    /// Who drives it.
    pub controller: ControllerKind,
    /// Skin id (`char_<n>` or `pa:<user>`).
    pub skin: String,
    /// Agent is working.
    pub is_active: bool,
    /// `currentTool === 'Read'`.
    pub reading: bool,
    /// Bubble glyph kind (`waiting`, `permission`, ...); `''` on the wire reads `None`.
    pub bubble_type: Option<String>,
    /// Synced bubble timer.
    pub bubble_timer: f64,
    /// The matrix-effect timer (SCENE-61): effect, re-seed rule, local timer in seconds.
    pub warp: WarpClock,
    /// Warp style id while a phase runs; `''` on the wire reads `None`.
    pub warp_style: Option<String>,
    /// Helmet id (`''` = default).
    pub helmet: String,
    /// Subagent role.
    pub is_subagent: bool,
    /// AFK.
    pub afk: bool,
    /// TimeTracking status string (`''` = none).
    pub work_status: String,
    /// Mumble channel (`''` = none).
    pub voice_channel: String,
    /// Agent owner's login id / player's display name.
    pub folder_name: String,
    /// Team.
    pub team_name: String,
    /// Agent name.
    pub agent_name: String,
    /// Team lead role.
    pub is_team_lead: bool,
    /// Tokens in.
    pub input_tokens: u32,
    /// Tokens out.
    pub output_tokens: u32,
    /// Activity line.
    pub activity: String,
    /// Client animation clock (frame phase within the pose, SCENE-30).
    pub clock: CharClock,
    /// This is the viewer's own avatar.
    pub is_self: bool,
}

impl CharacterView {
    /// Drawn x (`x ?? tx`).
    pub fn x(&self) -> f64 {
        self.pawn.x
    }
    /// Drawn y.
    pub fn y(&self) -> f64 {
        self.pawn.y
    }
    /// Synced x.
    pub fn tx(&self) -> f64 {
        self.pawn.tx
    }
    /// Synced y.
    pub fn ty(&self) -> f64 {
        self.pawn.ty
    }
    /// The pose as the synced string (what the sprite resolvers take).
    pub fn pose_str(&self) -> &'static str {
        self.pose.as_str()
    }
}

/// A pet as drawn (SCENE-11). Its frame and pose come from the server.
#[derive(Debug, Clone, PartialEq)]
pub struct PetView {
    /// Id.
    pub id: i32,
    /// Position.
    pub pawn: Pawn,
    /// Validated direction.
    pub dir: Direction,
    /// Kind (1 cat, 2 bird, anything else dog).
    pub kind: PetKind,
    /// Variant.
    pub variant: u8,
    /// State (an unknown string reads idle).
    pub state: PetState,
    /// Server-advanced frame.
    pub frame: u8,
    /// Effect name; `''` reads `None`.
    pub effect: Option<String>,
    /// Effect timer.
    pub effect_timer: f64,
    /// Rest lift px.
    pub rest_lift: u16,
    /// Scuffle partner (0 reads `None`).
    pub scuffle_partner: Option<i32>,
}

impl PetView {
    /// Drawn x.
    pub fn x(&self) -> f64 {
        self.pawn.x
    }
    /// Drawn y.
    pub fn y(&self) -> f64 {
        self.pawn.y
    }
}

/// A kart as drawn (SCENE-12): hundredths converted, snapshot time stamped on every patch.
#[derive(Debug, Clone, PartialEq)]
pub struct KartView {
    /// Id.
    pub id: i32,
    /// The latest synced statement (position, velocity, heading in radians, arrival time).
    pub snap: KartSnap,
    /// The drawn position and heading (`x`, `y`, `drawHeading`).
    pub drawn: Kart,
    /// Driver pawn (0 = nobody).
    pub driver_id: i32,
    /// Owner pawn.
    pub owner_id: i32,
    /// Lap.
    pub lap: u32,
    /// Gate.
    pub gate: u32,
    /// Finished.
    pub finished: bool,
    /// Sliding (skid marks, skid sound).
    pub sliding: bool,
    /// Place.
    pub place: u32,
    /// Last lap ms.
    pub last_lap_ms: u32,
    /// Best lap ms.
    pub best_lap_ms: u32,
    /// Total ms.
    pub total_ms: u32,
    /// Art index into `VEHICLE_ART`.
    pub art: u8,
    /// Wrong way.
    pub wrong_way: bool,
    /// Progress in laps (wire / 100).
    pub progress: f64,
    /// Held item kind (0 none).
    pub item: u8,
    /// Shield, tenths of a second.
    pub shield_tenths: u8,
    /// Just rescued.
    pub rescued: bool,
}

impl KartView {
    /// Drawn x.
    pub fn x(&self) -> f64 {
        self.drawn.x
    }
    /// Drawn y.
    pub fn y(&self) -> f64 {
        self.drawn.y
    }
    /// Drawn heading, radians (`drawHeading`).
    pub fn draw_heading(&self) -> f64 {
        self.drawn.heading
    }
    /// Synced heading, radians.
    pub fn heading(&self) -> f64 {
        self.snap.heading
    }
}

/// Where a television's glass is in the world (`tvTargets`, SCENE-14).
#[derive(Debug, Clone, PartialEq)]
pub struct TvTarget {
    /// `"col,row"` of the placement's anchor.
    pub key: String,
    /// World x of the glass.
    pub x: f64,
    /// World y.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
    /// Depth (the furniture instance's `zY`, else `y + entry.height`).
    pub depth: f64,
}

/// A television picture to show (the synced `tvScreens` entry, copied).
#[derive(Debug, Clone, PartialEq)]
pub struct TvView {
    /// Anchor `"col,row"` (the map key).
    pub key: String,
    /// Capability URL `/tv/<zone>/<col,row>/<hash>`.
    pub src: String,
    /// Frame width (`Number(v) || 1`).
    pub frame_w: u32,
    /// Frame height.
    pub frame_h: u32,
    /// Per-frame delays.
    pub delays: Vec<u32>,
    /// The glass, once a television placement for this key exists in the map.
    pub target: Option<TvTarget>,
}

/// Where a bubble hangs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BubbleAnchor {
    /// A character.
    Pawn(i32),
    /// A furniture anchor tile.
    Tile(i32, i32),
}

/// A speech bubble (chat or `furnitureSay`), keyed `c:<id>` or `f:<col>,<row>` (SCENE-36).
#[derive(Debug, Clone, PartialEq)]
pub struct BubbleView {
    /// `c:<id>` or `f:<col>,<row>`: one bubble per key.
    pub key: String,
    /// What it hangs over.
    pub over: BubbleAnchor,
    /// Text, at most 120 UTF-16 units (longer is cut to 119 + `…`).
    pub text: String,
    /// Monotonic ms at which it expires.
    pub until_ms: f64,
}

/// A bubble placed on screen by the last overlay pass.
#[derive(Debug, Clone, PartialEq)]
pub struct BubblePlaced {
    /// The bubble's key.
    pub key: String,
    /// Text.
    pub text: String,
    /// Anchor in world px.
    pub world: (f64, f64),
    /// Anchor in screen px, rounded.
    pub screen: (i32, i32),
}

/// The hover / selection tooltip (SCENE-33, 34).
#[derive(Debug, Clone, PartialEq)]
pub struct Tooltip {
    /// The character it describes.
    pub id: i32,
    /// Anchor in world px (bottom-centre of the box).
    pub world: (f64, f64),
    /// Anchor in screen px, rounded.
    pub screen: (i32, i32),
    /// The activity line (agents and racers only).
    pub act: Option<String>,
    /// Name line.
    pub name: String,
    /// Status dot colour (`#ffcc00` permission, `#4caf3f` active).
    pub dot: Option<&'static str>,
    /// `🎧 <channel>` line.
    pub voice: Option<String>,
    /// Work-status glyph and label.
    pub work: Option<(&'static str, &'static str)>,
    /// Fuel bar: width percent and colour.
    pub fuel: Option<(f64, &'static str)>,
}

/// A permanent name label over a HUMAN (`alwaysShowLabels`, SCENE-35).
#[derive(Debug, Clone, PartialEq)]
pub struct NameLabel {
    /// Pawn.
    pub id: i32,
    /// Text.
    pub text: String,
    /// Anchor in world px.
    pub world: (f64, f64),
    /// Anchor in screen px.
    pub screen: (i32, i32),
}

/// "E — get in" over the kart the server would pick (SCENE-40).
#[derive(Debug, Clone, PartialEq)]
pub struct KartPrompt {
    /// The kart.
    pub kart_id: i32,
    /// Label text.
    pub text: &'static str,
    /// Anchor in world px.
    pub world: (f64, f64),
    /// Anchor in screen px.
    pub screen: (i32, i32),
}

/// The open portal destination picker (SCENE-09).
#[derive(Debug, Clone, PartialEq)]
pub struct PortalPicker {
    /// `(id, label)` per destination.
    pub zones: Vec<(String, String)>,
    /// The avatar's synced tile when it opened; `None` when the avatar was not in the map.
    pub tile: Option<(i32, i32)>,
}

/// The race HUD model's own-kart block.
#[derive(Debug, Clone, PartialEq)]
pub struct RaceOwn {
    /// Lap (0-based).
    pub lap: u32,
    /// Progress in laps (wire / 100; DEV-25 divides once).
    pub progress: f64,
    /// Place.
    pub place: u32,
    /// Last lap ms.
    pub last_lap_ms: u32,
    /// Best lap ms.
    pub best_lap_ms: u32,
    /// Wrong way.
    pub wrong_way: bool,
    /// Held item.
    pub item: u8,
    /// Shield seconds.
    pub shield_sec: f64,
    /// Rescued.
    pub rescued: bool,
}

/// The race setup values.
#[derive(Debug, Clone, PartialEq)]
pub struct RaceSetupModel {
    /// Laps.
    pub laps: u32,
    /// Computer drivers.
    pub bots: u32,
    /// Countdown seconds.
    pub countdown_sec: u32,
    /// `easy`/`medium`/`hard`.
    pub difficulty: &'static str,
}

/// What the race overlay draws, assembled from synced state (SCENE-50, scene.md 3.17).
#[derive(Debug, Clone, PartialEq)]
pub struct RaceModel {
    /// Phase.
    pub phase: RacePhase,
    /// Timer ms.
    pub timer_ms: u32,
    /// Laps.
    pub laps: u32,
    /// Sprint (one stage).
    pub sprint: bool,
    /// Setup values.
    pub setup: RaceSetupModel,
    /// Grid slots.
    pub grid_slots: u32,
    /// Karts with a human driver.
    pub humans_in_karts: usize,
    /// The viewer has an avatar.
    pub here: bool,
    /// Sound setting.
    pub sound: bool,
    /// The viewer's kart spec id.
    pub kart_spec: String,
    /// Gadget bitmask.
    pub gadgets: u32,
    /// Entries.
    pub entries: u32,
    /// Lamps lit 0..=3.
    pub lit: u32,
    /// All green.
    pub go: bool,
    /// Final lap.
    pub final_lap: bool,
    /// Record lap ms.
    pub record_lap_ms: u32,
    /// Record lap holder.
    pub record_lap_by: String,
    /// Record race ms.
    pub record_race_ms: u32,
    /// Record race holder.
    pub record_race_by: String,
    /// The viewer's own kart.
    pub own: Option<RaceOwn>,
    /// One row per kart with a driver, in kart order (sort with `pa_shared::race::order`).
    pub drivers: Vec<HudDriver>,
}

/// What has arrived of the three things the loading phase waits for (SCENE-01, SCENE-16).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LoadFlags {
    /// `furnitureAssetsLoaded` arrived and gave a non-empty catalog.
    pub catalog: bool,
    /// A version-3 `layoutLoaded` arrived.
    pub layout: bool,
    /// `characterSpritesLoaded` arrived.
    pub skins: bool,
}

/// The overlays the last overlay pass placed (SCENE-33..36, 40): refreshed on the 20 Hz cadence
/// and once more when motion stops.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overlays {
    /// Hover or selection tooltip.
    pub tooltip: Option<Tooltip>,
    /// Name labels.
    pub name_labels: Vec<NameLabel>,
    /// Bubbles, expired and orphaned ones already dropped.
    pub bubbles: Vec<BubblePlaced>,
    /// The kart prompt (refreshed every frame, before the idle gate).
    pub kart_prompt: Option<KartPrompt>,
}

/// Read-only view for pa-drawlist and the chrome crates.
#[derive(Debug, Clone)]
pub struct SceneView {
    /// Who we are (after `viewerIdentity`).
    pub identity: Option<ViewerIdentity>,
    /// Settings.
    pub settings: ViewerSettings,
    /// The zone this room resolved.
    pub zone: String,
    /// Known zones (replaced only by a non-empty `zoneList`).
    pub zones: Vec<pa_shared::zones::ZoneConfig>,
    /// Current layout (the default layout until `layoutLoaded`, see `loaded.layout`).
    pub layout: Option<OfficeLayout>,
    /// Bumped every time `layout` is replaced (`layoutLoaded`): the draw list rebuilds its static
    /// layer on a new number instead of comparing a map that can hold 20 000 cells every frame.
    pub layout_generation: u64,
    /// Furniture catalog.
    pub catalog: Option<Catalog>,
    /// The placements after the ON-variant overlay, in map order (what click queries scan).
    pub placements: Vec<PlacedFurniture>,
    /// Furniture instances in stack order (rebuilt from layout + `furnitureOn`).
    pub furniture: Vec<FurnitureInstance>,
    /// Characters, in insertion order.
    pub characters: Ordered<CharacterView>,
    /// Pets.
    pub pets: Ordered<PetView>,
    /// Karts.
    pub karts: Ordered<KartView>,
    /// Raw synced race state.
    pub race: RaceSync,
    /// The race HUD model, `None` in a zone with no track and no race.
    pub race_model: Option<RaceModel>,
    /// Slick cells.
    pub slicks: Vec<u32>,
    /// Televisions with a synced picture.
    pub tvs: Vec<TvView>,
    /// Every television glass the map has (with or without a picture), from the last rebuild.
    pub tv_targets: Vec<TvTarget>,
    /// Live bubbles (not yet placed on screen).
    pub bubbles: Vec<BubbleView>,
    /// Placed overlays of the last overlay pass.
    pub overlays: Overlays,
    /// The camera (the scene owns it: input moves it, the frame follows with it).
    pub camera: Camera,
    /// Hovered character.
    pub hover: Option<i32>,
    /// Selected character.
    pub selection: Option<i32>,
    /// The cursor is over a character (`pointer` instead of `default`).
    pub cursor_pointer: bool,
    /// The viewer's own pawn id (`None` = spectating).
    pub my_player_id: Option<i32>,
    /// The portal picker, when open.
    pub portal_picker: Option<PortalPicker>,
    /// A synced value was out of range at least once (WIRE-12, reported once).
    pub mismatch_flag: bool,
    /// The status line (`connected`, `connected · <version>`, ...).
    pub status: String,
    /// The "set arrival point" pick is armed.
    pub arrive_pick_active: bool,
    /// What the loading phase is waiting for.
    pub loaded: LoadFlags,
    /// Skin ids the server ships with (`characterSpritesLoaded.bundledIds`): decides Delete vs
    /// Reset in the assets panel.
    pub bundled_skin_ids: Vec<String>,
    /// Skin and pet metadata (specs, frame sizes), fed by the asset messages.
    pub templates: TemplateStore,
    /// The viewer's agent token.
    pub agent_token: String,
    /// The viewer's pinned agent skin (`characterSkin`, adopted only while none is set).
    pub my_skin: Option<String>,
    /// The viewer's own avatar skin id (`playerSkin`).
    pub my_avatar_id: Option<String>,
    /// The viewer's kart spec id.
    pub my_kart_spec: String,
    /// Sound on (the setting; the race speaker flips it).
    pub sound_on: bool,
    /// Why the scene last reported itself busy (diagnostics, `None` when idle).
    pub busy_reason: Option<BusyReason>,
}
