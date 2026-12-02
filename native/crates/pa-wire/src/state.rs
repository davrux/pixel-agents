//! The typed mirror of the server's `RoomState` (wire.md §3.9.2) and the events that describe a
//! change to it.
//!
//! The mirror is written **by field name** (WIRE-49): the decoder knows the wire names of a type's
//! fields from the handshake and calls `set_named` with the one it decoded. A name this build does
//! not know is ignored, a field the handshake lacks stays at its zero value, and a value of the
//! wrong kind (a string where a number was expected, a number that does not fit the field) is
//! left out and reported once.

use crate::DecodeReport;
use crate::schema::value::Value;
use serde_json::{Map, Value as Json, json};
use std::collections::{BTreeMap, HashSet};

// ---------------------------------------------------------------------------------------------
// Notes: non-fatal reports, each kind once.
// ---------------------------------------------------------------------------------------------

/// Non-fatal observations of one decoder: reported once per kind, and the WIRE-12 latch.
#[derive(Debug, Default, Clone)]
pub(crate) struct Notes {
    pending: Vec<DecodeReport>,
    seen: HashSet<String>,
    /// First `dir` outside 0..=3, e.g. `character.dir = 7`.
    pub(crate) mismatch: Option<String>,
}

impl Notes {
    /// Records `what` once per `(what, key)`.
    pub(crate) fn once(&mut self, what: &str, key: &str, detail: String) {
        if self.seen.insert(format!("{what}\u{0}{key}")) {
            self.pending.push(DecodeReport {
                what: what.to_owned(),
                detail,
            });
        }
    }

    /// A value of the wrong kind for `label.field`.
    pub(crate) fn field_mismatch(&mut self, label: &str, field: &str) {
        self.once(
            "field-type",
            &format!("{label}.{field}"),
            format!("{label}.{field} arrived as a value this build cannot read; ignored"),
        );
    }

    /// WIRE-12: a synced direction outside 0..=3. Latches once for the life of the decoder.
    pub(crate) fn state_mismatch(&mut self, detail: String) {
        if self.mismatch.is_none() {
            self.once("state-mismatch", "", detail.clone());
            self.mismatch = Some(detail);
        }
    }

    pub(crate) fn take(&mut self) -> Vec<DecodeReport> {
        std::mem::take(&mut self.pending)
    }
}

// ---------------------------------------------------------------------------------------------
// Value conversion by target type.
// ---------------------------------------------------------------------------------------------

/// A decoded wire value read as a field of a native type (`None` = not representable).
pub(crate) trait FromWire: Sized {
    fn from_wire(v: &Value) -> Option<Self>;
}

fn whole(v: &Value, min: f64, max: f64) -> Option<f64> {
    match v {
        Value::Num(f) if f.fract() == 0.0 && *f >= min && *f <= max => Some(*f),
        _ => None,
    }
}

macro_rules! from_wire_int {
    ($($t:ty),*) => {$(
        impl FromWire for $t {
            fn from_wire(v: &Value) -> Option<Self> {
                whole(v, f64::from(<$t>::MIN), f64::from(<$t>::MAX)).map(|f| f as $t)
            }
        }
    )*};
}
from_wire_int!(u8, u16, u32, i16, i32);

impl FromWire for f64 {
    fn from_wire(v: &Value) -> Option<Self> {
        match v {
            Value::Num(f) => Some(*f),
            _ => None,
        }
    }
}

impl FromWire for bool {
    fn from_wire(v: &Value) -> Option<Self> {
        match v {
            Value::Bool(b) => Some(*b),
            Value::Num(f) if *f == 0.0 => Some(false),
            Value::Num(f) if *f == 1.0 => Some(true),
            _ => None,
        }
    }
}

impl FromWire for String {
    fn from_wire(v: &Value) -> Option<Self> {
        match v {
            Value::Str(s) => Some(s.clone()),
            _ => None,
        }
    }
}

/// A native field as JSON, shaped like the JS `toJSON()` of the synced schema.
pub(crate) trait ToJson {
    fn to_json(&self) -> Json;
}

fn json_f64(f: f64) -> Json {
    if f.fract() == 0.0 && f.abs() <= 9_007_199_254_740_992.0 {
        Json::from(f as i64)
    } else {
        serde_json::Number::from_f64(f).map_or(Json::Null, Json::Number)
    }
}

macro_rules! to_json_int {
    ($($t:ty),*) => {$( impl ToJson for $t { fn to_json(&self) -> Json { Json::from(*self) } } )*};
}
to_json_int!(u8, u16, u32, i16, i32, bool);
impl ToJson for f64 {
    fn to_json(&self) -> Json {
        json_f64(*self)
    }
}
impl ToJson for String {
    fn to_json(&self) -> Json {
        Json::String(self.clone())
    }
}

macro_rules! dir_slot {
    (CharacterSync, $s:ident) => {
        Some(&mut $s.dir)
    };
    (PetSync, $s:ident) => {
        Some(&mut $s.dir)
    };
    (KartSync, $s:ident) => {
        Some(&mut $s.dir)
    };
    ($other:ident, $s:ident) => {
        None
    };
}

/// Generates the by-name accessors of one synced type.
macro_rules! synced {
    ($ty:ident, $label:literal, { $( $wire:literal => $field:ident : $k:ty ),* $(,)? }) => {
        impl $ty {
            /// Wire names of the fields this build reads.
            #[allow(dead_code)]
            pub(crate) const WIRE_FIELDS: &'static [&'static str] = &[$($wire),*];

            /// The `'static` form of a wire field name, if this build reads it.
            #[allow(dead_code)]
            pub(crate) fn static_name(name: &str) -> Option<&'static str> {
                Self::WIRE_FIELDS.iter().copied().find(|n| *n == name)
            }

            /// Sets the field called `name` from a decoded value. `false` = a name this build
            /// does not know (the value is dropped).
            pub(crate) fn set_named(&mut self, name: &str, v: &Value, notes: &mut Notes) -> bool {
                match name {
                    $( $wire => {
                        match <$k as FromWire>::from_wire(v) {
                            Some(x) => self.$field = x,
                            None => notes.field_mismatch($label, $wire),
                        }
                        true
                    } )*
                    _ => false,
                }
            }

            /// Puts the field called `name` back to its zero value (a DELETE on the wire).
            pub(crate) fn reset_named(&mut self, name: &str) {
                let zero = Self::default();
                match name {
                    $( $wire => self.$field = zero.$field, )*
                    _ => {}
                }
            }

            /// The fields whose values differ from `other`'s, in wire order.
            #[allow(dead_code)]
            pub(crate) fn changed_fields(&self, other: &Self) -> Vec<&'static str> {
                let mut v = Vec::new();
                $( if self.$field != other.$field { v.push($wire); } )*
                v
            }

            /// The JSON shape the JS decoder's `toJSON()` produces.
            pub(crate) fn fields_json(&self) -> Map<String, Json> {
                let mut m = Map::new();
                $( m.insert($wire.to_owned(), ToJson::to_json(&self.$field)); )*
                m
            }
        }

        impl Synced for $ty {
            fn set_named(&mut self, name: &str, v: &Value, notes: &mut Notes) -> bool {
                $ty::set_named(self, name, v, notes)
            }
            fn reset_named(&mut self, name: &str) {
                $ty::reset_named(self, name)
            }
            fn dir_slot(&mut self) -> Option<&mut u8> {
                dir_slot!($ty, self)
            }
        }
    };
}

/// What the decoder needs of every synced type: the by-name accessors the `synced!` macro writes,
/// and the one field with a rule of its own.
pub(crate) trait Synced: Default {
    fn set_named(&mut self, name: &str, v: &Value, notes: &mut Notes) -> bool;
    #[allow(dead_code)]
    fn reset_named(&mut self, name: &str);
    /// The `dir` slot of a pawn (WIRE-12 normalises it), `None` for a type without one.
    fn dir_slot(&mut self) -> Option<&mut u8>;
}

// ---------------------------------------------------------------------------------------------
// The synced types (wire.md §3.9.2).
// ---------------------------------------------------------------------------------------------

/// `CharacterSync`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CharacterSync {
    /// Pawn id.
    pub id: i32,
    /// x px.
    pub x: f64,
    /// y px.
    pub y: f64,
    /// Synced direction; a value outside 0..=3 is stored as 0 and raises the WIRE-12 flag once.
    pub dir: u8,
    /// State string.
    pub state: String,
    /// Controller byte.
    pub controller: u8,
    /// Pose string.
    pub pose: String,
    /// Skin id.
    pub skin: String,
    /// Active.
    pub is_active: bool,
    /// Reading tool.
    pub reading: bool,
    /// Bubble glyph.
    pub bubble: String,
    /// Bubble timer.
    pub bubble_timer: f64,
    /// Matrix effect phase.
    pub matrix_effect: String,
    /// Matrix effect timer.
    pub matrix_effect_timer: f64,
    /// Warp style during a phase.
    pub warp_style: String,
    /// Helmet.
    pub helmet: String,
    /// Subagent role.
    pub is_subagent: bool,
    /// Folder (agent owner id / player display name).
    pub folder_name: String,
    /// Team.
    pub team_name: String,
    /// Agent name.
    pub agent_name: String,
    /// Team lead role.
    pub is_team_lead: bool,
    /// Activity.
    pub activity: String,
    /// Tokens in.
    pub input_tokens: u32,
    /// Tokens out.
    pub output_tokens: u32,
    /// AFK.
    pub afk: bool,
    /// Work status.
    pub work_status: String,
    /// Voice channel.
    pub voice_channel: String,
}

synced!(CharacterSync, "character", {
    "id" => id: i32, "x" => x: f64, "y" => y: f64, "dir" => dir: u8, "state" => state: String,
    "controller" => controller: u8, "pose" => pose: String, "skin" => skin: String,
    "isActive" => is_active: bool, "reading" => reading: bool, "bubble" => bubble: String,
    "bubbleTimer" => bubble_timer: f64, "matrixEffect" => matrix_effect: String,
    "matrixEffectTimer" => matrix_effect_timer: f64, "warpStyle" => warp_style: String,
    "helmet" => helmet: String, "isSubagent" => is_subagent: bool, "folderName" => folder_name: String,
    "teamName" => team_name: String, "agentName" => agent_name: String,
    "isTeamLead" => is_team_lead: bool, "activity" => activity: String,
    "inputTokens" => input_tokens: u32, "outputTokens" => output_tokens: u32, "afk" => afk: bool,
    "workStatus" => work_status: String, "voiceChannel" => voice_channel: String,
});

/// `PetSync`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PetSync {
    /// id.
    pub id: i32,
    /// x.
    pub x: f64,
    /// y.
    pub y: f64,
    /// Synced direction (outside 0..=3 is stored as 0, WIRE-12).
    pub dir: u8,
    /// state.
    pub state: String,
    /// controller.
    pub controller: u8,
    /// 0 dog, 1 cat, 2 bird.
    pub kind: u8,
    /// Variant.
    pub variant: u8,
    /// Server-advanced frame.
    pub frame: u8,
    /// Effect.
    pub effect: String,
    /// Effect timer.
    pub effect_timer: f64,
    /// Rest lift px.
    pub rest_lift: u16,
    /// Scuffle partner.
    pub scuffle_partner_id: i32,
}

synced!(PetSync, "pet", {
    "id" => id: i32, "x" => x: f64, "y" => y: f64, "dir" => dir: u8, "state" => state: String,
    "controller" => controller: u8, "kind" => kind: u8, "variant" => variant: u8,
    "frame" => frame: u8, "effect" => effect: String, "effectTimer" => effect_timer: f64,
    "restLift" => rest_lift: u16, "scufflePartnerId" => scuffle_partner_id: i32,
});

/// `KartSync`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KartSync {
    /// id.
    pub id: i32,
    /// x.
    pub x: f64,
    /// y.
    pub y: f64,
    /// Synced direction (outside 0..=3 is stored as 0, WIRE-12).
    pub dir: u8,
    /// state.
    pub state: String,
    /// controller.
    pub controller: u8,
    /// Heading.
    pub heading: u16,
    /// Driver pawn id.
    pub driver_id: i32,
    /// Lap.
    pub lap: u8,
    /// Gate.
    pub gate: u8,
    /// Finished.
    pub finished: bool,
    /// Sliding.
    pub sliding: bool,
    /// Place.
    pub place: u8,
    /// Last lap ms.
    pub last_lap_ms: u32,
    /// Best lap ms.
    pub best_lap_ms: u32,
    /// Total ms.
    pub total_ms: u32,
    /// Art.
    pub art: u8,
    /// Progress.
    pub progress: u16,
    /// Wrong way.
    pub wrong_way: bool,
    /// Velocity x.
    pub vx: i16,
    /// Velocity y.
    pub vy: i16,
    /// Item.
    pub item: u8,
    /// Shield tenths.
    pub shield_tenths: u8,
    /// Rescued.
    pub rescued: bool,
    /// Owner pawn id.
    pub owner_id: i32,
}

synced!(KartSync, "kart", {
    "id" => id: i32, "x" => x: f64, "y" => y: f64, "dir" => dir: u8, "state" => state: String,
    "controller" => controller: u8, "heading" => heading: u16, "driverId" => driver_id: i32,
    "lap" => lap: u8, "gate" => gate: u8, "finished" => finished: bool, "sliding" => sliding: bool,
    "place" => place: u8, "lastLapMs" => last_lap_ms: u32, "bestLapMs" => best_lap_ms: u32,
    "totalMs" => total_ms: u32, "art" => art: u8, "progress" => progress: u16,
    "wrongWay" => wrong_way: bool, "vx" => vx: i16, "vy" => vy: i16, "item" => item: u8,
    "shieldTenths" => shield_tenths: u8, "rescued" => rescued: bool, "ownerId" => owner_id: i32,
});

/// `RaceSync`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RaceSync {
    /// phase.
    pub phase: u8,
    /// timer.
    pub timer_ms: u32,
    /// laps.
    pub laps: u8,
    /// sprint.
    pub sprint: bool,
    /// entries.
    pub entries: u8,
    /// final lap.
    pub final_lap: bool,
    /// record lap.
    pub record_lap_ms: u32,
    /// record race.
    pub record_race_ms: u32,
    /// record lap by.
    pub record_lap_by: String,
    /// record race by.
    pub record_race_by: String,
    /// setup laps.
    pub setup_laps: u8,
    /// setup bots.
    pub setup_bots: u8,
    /// setup countdown.
    pub setup_countdown: u8,
    /// setup difficulty.
    pub setup_difficulty: u8,
    /// grid slots.
    pub grid_slots: u8,
    /// setup gadgets bitmask.
    pub setup_gadgets: u8,
}

synced!(RaceSync, "race", {
    "phase" => phase: u8, "timerMs" => timer_ms: u32, "laps" => laps: u8, "sprint" => sprint: bool,
    "entries" => entries: u8, "finalLap" => final_lap: bool, "recordLapMs" => record_lap_ms: u32,
    "recordRaceMs" => record_race_ms: u32, "recordLapBy" => record_lap_by: String,
    "recordRaceBy" => record_race_by: String, "setupLaps" => setup_laps: u8,
    "setupBots" => setup_bots: u8, "setupCountdown" => setup_countdown: u8,
    "setupDifficulty" => setup_difficulty: u8, "gridSlots" => grid_slots: u8,
    "setupGadgets" => setup_gadgets: u8,
});

/// `TvScreenSync`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TvScreenSync {
    /// Capability URL `/tv/<zone>/<col,row>/<hash>`.
    pub src: String,
    /// Frame width.
    pub frame_w: u16,
    /// Frame height.
    pub frame_h: u16,
    /// Delays.
    pub delays: Vec<u16>,
}

synced!(TvScreenSync, "tvScreen", {
    "src" => src: String, "frameW" => frame_w: u16, "frameH" => frame_h: u16,
});

impl TvScreenSync {
    fn json(&self) -> Json {
        let mut m = self.fields_json();
        m.insert("delays".to_owned(), json!(self.delays));
        Json::Object(m)
    }
}

/// The typed mirror of the server's `RoomState`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RoomState {
    /// Characters by map key.
    pub characters: BTreeMap<String, CharacterSync>,
    /// Pets by key.
    pub pets: BTreeMap<String, PetSync>,
    /// Karts by key.
    pub karts: BTreeMap<String, KartSync>,
    /// Race.
    pub race: RaceSync,
    /// Placement uids switched on.
    pub furniture_on: Vec<String>,
    /// Slick cells.
    pub slicks: Vec<u32>,
    /// Televisions by anchor key.
    pub tv_screens: BTreeMap<String, TvScreenSync>,
}

impl RoomState {
    pub(crate) fn has_entry(&self, c: Collection, key: &str) -> bool {
        match c {
            Collection::Characters => self.characters.contains_key(key),
            Collection::Pets => self.pets.contains_key(key),
            Collection::Karts => self.karts.contains_key(key),
            Collection::TvScreens => self.tv_screens.contains_key(key),
        }
    }

    /// A new, zeroed entry under `key` (a re-added key is a new instance).
    pub(crate) fn new_entry(&mut self, c: Collection, key: &str) {
        let k = key.to_owned();
        match c {
            Collection::Characters => drop(self.characters.insert(k, CharacterSync::default())),
            Collection::Pets => drop(self.pets.insert(k, PetSync::default())),
            Collection::Karts => drop(self.karts.insert(k, KartSync::default())),
            Collection::TvScreens => drop(self.tv_screens.insert(k, TvScreenSync::default())),
        }
    }

    pub(crate) fn remove_entry(&mut self, c: Collection, key: &str) {
        match c {
            Collection::Characters => drop(self.characters.remove(key)),
            Collection::Pets => drop(self.pets.remove(key)),
            Collection::Karts => drop(self.karts.remove(key)),
            Collection::TvScreens => drop(self.tv_screens.remove(key)),
        }
    }

    pub(crate) fn clear_collection(&mut self, c: Collection) {
        match c {
            Collection::Characters => self.characters.clear(),
            Collection::Pets => self.pets.clear(),
            Collection::Karts => self.karts.clear(),
            Collection::TvScreens => self.tv_screens.clear(),
        }
    }

    /// The state as the JS decoder's `state.toJSON()` shapes it (camelCase wire names, maps as
    /// objects). `dir` is the normalised one (a raw 7 reads 0); NaN is not representable.
    pub fn to_json(&self) -> Json {
        let map = |it: Vec<(&String, Json)>| -> Json {
            Json::Object(it.into_iter().map(|(k, v)| (k.clone(), v)).collect())
        };
        json!({
            "characters": map(self.characters.iter().map(|(k, v)| (k, Json::Object(v.fields_json()))).collect()),
            "pets": map(self.pets.iter().map(|(k, v)| (k, Json::Object(v.fields_json()))).collect()),
            "karts": map(self.karts.iter().map(|(k, v)| (k, Json::Object(v.fields_json()))).collect()),
            "race": Json::Object(self.race.fields_json()),
            "furnitureOn": self.furniture_on,
            "slicks": self.slicks,
            "tvScreens": map(self.tv_screens.iter().map(|(k, v)| (k, v.json())).collect()),
        })
    }
}

/// Which collection an event is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Collection {
    /// characters
    Characters,
    /// pets
    Pets,
    /// karts
    Karts,
    /// tvScreens
    TvScreens,
}

impl Collection {
    /// The wire name of the collection.
    pub fn wire_name(self) -> &'static str {
        match self {
            Collection::Characters => "characters",
            Collection::Pets => "pets",
            Collection::Karts => "karts",
            Collection::TvScreens => "tvScreens",
        }
    }
}

/// A change to the mirror. The order is the order the JS decoder's callbacks fire in: within one
/// patch, every map change first (in wire order), then each entry's `Changed` at its first field
/// change.
#[derive(Debug, Clone, PartialEq)]
pub enum StateEvent {
    /// Entry added.
    Added(Collection, String),
    /// Entry fields changed (field names as on the wire; fields this build does not read are
    /// not named, so the list can be empty).
    Changed(Collection, String, Vec<&'static str>),
    /// Entry removed.
    Removed(Collection, String),
    /// `race` changed.
    RaceChanged,
    /// `furnitureOn` changed.
    FurnitureOnChanged,
    /// `slicks` changed.
    SlicksChanged,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_49_a_value_of_the_wrong_kind_is_left_out_and_reported_once() {
        let mut n = Notes::default();
        let mut c = CharacterSync {
            x: 5.0,
            ..Default::default()
        };
        // a string where a number is expected, a fraction for a u8, a number for a string
        assert!(c.set_named("x", &Value::Str("1".into()), &mut n));
        assert!(c.set_named("controller", &Value::Num(1.5), &mut n));
        assert!(c.set_named("controller", &Value::Num(300.0), &mut n));
        assert!(c.set_named("skin", &Value::Num(3.0), &mut n));
        assert_eq!(
            (c.x, c.controller, c.skin.as_str()),
            (5.0, 0, ""),
            "left as they were"
        );
        let reports = n.take();
        assert_eq!(
            reports.len(),
            3,
            "one per field, not one per value: {reports:?}"
        );
        // lossless conversions are accepted
        assert!(c.set_named("controller", &Value::Num(255.0), &mut n));
        assert!(c.set_named("isActive", &Value::Num(1.0), &mut n));
        assert!(c.set_named("inputTokens", &Value::Num(4_294_967_295.0), &mut n));
        assert_eq!(
            (c.controller, c.is_active, c.input_tokens),
            (255, true, u32::MAX)
        );
        assert!(n.take().is_empty());
        // a name this build does not know is not an error
        assert!(!c.set_named("mood", &Value::Str("x".into()), &mut n));
        assert!(n.take().is_empty());
    }

    #[test]
    fn a_delete_puts_a_field_back_to_zero_and_resync_names_the_difference() {
        let mut c = CharacterSync {
            skin: "char_3".into(),
            x: 9.0,
            ..Default::default()
        };
        c.reset_named("skin");
        assert_eq!(c.skin, "");
        let d = CharacterSync {
            x: 1.0,
            ..c.clone()
        };
        assert_eq!(c.changed_fields(&d), ["x"]);
        assert!(CharacterSync::static_name("voiceChannel").is_some());
        assert!(CharacterSync::static_name("mood").is_none());
    }

    #[test]
    fn the_json_shape_is_the_js_one() {
        let mut s = RoomState::default();
        s.tv_screens.insert(
            "1,2".into(),
            TvScreenSync {
                src: "u".into(),
                frame_w: 2,
                frame_h: 3,
                delays: vec![10, 20],
            },
        );
        let j = s.to_json();
        assert_eq!(j["tvScreens"]["1,2"]["delays"], json!([10, 20]));
        assert_eq!(j["race"]["phase"], 0);
        assert_eq!(j["furnitureOn"], json!([]));
    }
}
