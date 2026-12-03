//! The engine-relevant parts of `shared/src/office/types.ts`: the pawn records (`Character`,
//! `Pet`), occupancy (`InteractionPoint`), the controller enum, and the two species/appliance
//! tables (`CHASES`, `APPLIANCES`). The layout types themselves are `pa_world::layout`'s.

use std::collections::VecDeque;

pub use pa_world::Dir as Direction;
pub use pa_world::layout::{Action, ApplianceKind};

use crate::effects::WarpStyleId;

/// `TileType.VOID`.
pub const VOID: i32 = pa_race::grid::VOID;

/// One tile coordinate — a path step, a spawn tile, a candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Tile {
    pub col: i32,
    pub row: i32,
}

impl Tile {
    pub const fn new(col: i32, row: i32) -> Tile {
        Tile { col, row }
    }
}

/// A remaining walk: steps after the current tile, end included. `shift()` is `pop_front`.
pub type Path = VecDeque<Tile>;

/// `CharacterState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CharacterState {
    Idle,
    Walk,
    /// Seated at a desk (agents' working state).
    #[default]
    Type,
    /// A player's rest emote (sit in place); cleared by moving.
    Sit,
}

impl CharacterState {
    pub fn as_str(self) -> &'static str {
        match self {
            CharacterState::Idle => "idle",
            CharacterState::Walk => "walk",
            CharacterState::Type => "type",
            CharacterState::Sit => "sit",
        }
    }
}

/// `CharacterPose`: what a character is DOING, computed server-side and synced (invariant 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CharacterPose {
    #[default]
    Idle,
    Walk,
    Typing,
    Reading,
    Coffee,
    /// At a `drink` appliance; borrows the coffee art (see `POSE_FALLBACK`).
    Drink,
    Sit,
}

impl CharacterPose {
    pub fn as_str(self) -> &'static str {
        match self {
            CharacterPose::Idle => "idle",
            CharacterPose::Walk => "walk",
            CharacterPose::Typing => "typing",
            CharacterPose::Reading => "reading",
            CharacterPose::Coffee => "coffee",
            CharacterPose::Drink => "drink",
            CharacterPose::Sit => "sit",
        }
    }

    pub fn parse(s: &str) -> Option<CharacterPose> {
        Some(match s {
            "idle" => CharacterPose::Idle,
            "walk" => CharacterPose::Walk,
            "typing" => CharacterPose::Typing,
            "reading" => CharacterPose::Reading,
            "coffee" => CharacterPose::Coffee,
            "drink" => CharacterPose::Drink,
            "sit" => CharacterPose::Sit,
            _ => return None,
        })
    }
}

/// `'sit' | 'stand'` — what occupying an `InteractionPoint` means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Posture {
    Sit,
    Stand,
}

/// `InteractionPoint`: a chair or an appliance's stand tile. One occupant, players and agents
/// alike — the single slot is the whole point (invariant 4).
#[derive(Clone, Debug, PartialEq)]
pub struct InteractionPoint {
    pub uid: String,
    pub col: i32,
    pub row: i32,
    pub facing_dir: Direction,
    pub posture: Posture,
    pub occupant_id: Option<i32>,
    /// For a stand point derived from an appliance: which kind. Absent on a seat, which is what
    /// makes "only points of my kind" one condition.
    pub appliance: Option<ApplianceKind>,
}

/// `ControllerKind`: what drives a pawn. `NONE` is 0 so an unclaimed pawn is inert.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum ControllerKind {
    #[default]
    None = 0,
    Human = 1,
    Agent = 2,
    Pet = 3,
    /// A computer driver in a race — the first controller the world INVENTS.
    Racer = 4,
}

/// `PetKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PetKind {
    #[default]
    Dog,
    Cat,
    Bird,
}

impl PetKind {
    /// Every kind, in enum order (`Object.values(PetKind)`).
    pub const ALL: [PetKind; 3] = [PetKind::Dog, PetKind::Cat, PetKind::Bird];

    pub fn as_str(self) -> &'static str {
        match self {
            PetKind::Dog => "dog",
            PetKind::Cat => "cat",
            PetKind::Bird => "bird",
        }
    }

    pub fn parse(s: &str) -> Option<PetKind> {
        match s {
            "dog" => Some(PetKind::Dog),
            "cat" => Some(PetKind::Cat),
            "bird" => Some(PetKind::Bird),
            _ => None,
        }
    }

    /// The wire number (`PetSync.kind`: 0 dog, 1 cat, 2 bird).
    pub fn wire(self) -> u8 {
        self as u8
    }
}

/// The species table type: per kind, the kinds it hunts.
pub type ChaseTable = [(PetKind, &'static [PetKind]); 3];

/// `CHASES`: who hunts whom, by SPECIES — one table, and the only place the relation is stated.
/// A RING (dog → cat → bird → dog) so every kind hunts one and is hunted by one; a chain made
/// the ends lopsided by species.
pub const CHASES: ChaseTable = [
    (PetKind::Dog, &[PetKind::Cat]),
    (PetKind::Cat, &[PetKind::Bird]),
    (PetKind::Bird, &[PetKind::Dog]),
];

/// The kinds `kind` hunts in `table`.
pub fn hunts(kind: PetKind, table: &ChaseTable) -> &'static [PetKind] {
    table.iter().find(|(k, _)| *k == kind).map(|(_, v)| *v).unwrap_or(&[])
}

/// `chases`: does `hunter`'s species hunt `quarry`'s?
pub fn chases(hunter: PetKind, quarry: PetKind, table: &ChaseTable) -> bool {
    hunts(hunter, table).contains(&quarry)
}

/// `fleesFrom`: DERIVED, never stated — every kind that hunts this one and that this one does not
/// hunt back. The subtraction is what makes a mutual pairing come out as neither fleeing.
pub fn flees_from(kind: PetKind, table: &ChaseTable) -> Vec<PetKind> {
    table
        .iter()
        .map(|(k, _)| *k)
        .filter(|&other| chases(other, kind, table) && !chases(kind, other, table))
        .collect()
}

/// `PetState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PetState {
    #[default]
    Spawn,
    Wander,
    Idle,
    Sit,
    Drink,
    Feed,
    Talk,
    /// In a comic cloud with `scuffle_partner_id`.
    Scuffle,
    Win,
    Lose,
    Despawn,
}

impl PetState {
    pub fn as_str(self) -> &'static str {
        match self {
            PetState::Spawn => "spawn",
            PetState::Wander => "wander",
            PetState::Idle => "idle",
            PetState::Sit => "sit",
            PetState::Drink => "drink",
            PetState::Feed => "feed",
            PetState::Talk => "talk",
            PetState::Scuffle => "scuffle",
            PetState::Win => "win",
            PetState::Lose => "lose",
            PetState::Despawn => "despawn",
        }
    }
}

/// `APPLIANCES`: per kind, the pose adopted there and whether a character / a pet may use it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApplianceSpec {
    pub kind: ApplianceKind,
    pub pose: &'static str,
    pub character: bool,
    pub pet: bool,
}

pub const APPLIANCES: [ApplianceSpec; 3] = [
    ApplianceSpec {
        kind: ApplianceKind::Coffee,
        pose: "coffee",
        character: true,
        pet: false,
    },
    ApplianceSpec {
        kind: ApplianceKind::Drink,
        pose: "drink",
        character: true,
        pet: true,
    },
    ApplianceSpec {
        kind: ApplianceKind::PetFeed,
        pose: "feed",
        character: false,
        pet: true,
    },
];

pub fn appliance_spec(kind: ApplianceKind) -> &'static ApplianceSpec {
    APPLIANCES
        .iter()
        .find(|a| a.kind == kind)
        .expect("every kind has a row")
}

/// `APPLIANCES_FOR.character`.
pub const APPLIANCES_FOR_CHARACTER: [ApplianceKind; 2] = [ApplianceKind::Coffee, ApplianceKind::Drink];
/// `APPLIANCES_FOR.pet`.
pub const APPLIANCES_FOR_PET: [ApplianceKind; 2] = [ApplianceKind::Drink, ApplianceKind::PetFeed];

pub fn appliance_str(kind: ApplianceKind) -> &'static str {
    match kind {
        ApplianceKind::Coffee => "coffee",
        ApplianceKind::Drink => "drink",
        ApplianceKind::PetFeed => "pet_feed",
    }
}

/// A warp phase (`matrixEffect`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarpPhase {
    Spawn,
    Despawn,
}

impl WarpPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            WarpPhase::Spawn => "spawn",
            WarpPhase::Despawn => "despawn",
        }
    }
}

/// `bubbleType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bubble {
    Permission,
    Waiting,
}

impl Bubble {
    pub fn as_str(self) -> &'static str {
        match self {
            Bubble::Permission => "permission",
            Bubble::Waiting => "waiting",
        }
    }
}

/// `pendingAction`: what to tell the room on arriving at a furniture action's stand tile.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingAction {
    pub action: Action,
    pub col: i32,
    pub row: i32,
    pub facing: Direction,
}

/// `pendingAppliance`.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingAppliance {
    pub station_uid: String,
    pub facing: Direction,
}

/// `Character`: an agent, a player's avatar or a computer racer — a character pawn.
#[derive(Clone, Debug, Default)]
pub struct Character {
    pub id: i32,
    pub state: CharacterState,
    pub dir: Direction,
    pub x: f64,
    pub y: f64,
    pub tile_col: i32,
    pub tile_row: i32,
    pub path: Path,
    pub move_progress: f64,
    pub current_tool: Option<String>,
    /// Stable skin id (`char_3`, or a player avatar `pa:…`).
    pub skin: String,
    pub frame: u32,
    pub frame_timer: f64,
    pub wander_timer: f64,
    pub wander_count: i32,
    pub wander_limit: i32,
    pub is_active: bool,
    /// The sit point this agent calls its own — a reservation held even on a coffee break.
    pub home_point_id: Option<String>,
    /// The point this character occupies right now (players too).
    pub at_point_id: Option<String>,
    pub at_point_timer: f64,
    pub coffee_cooldown: f64,
    pub bubble_type: Option<Bubble>,
    pub bubble_timer: f64,
    /// Seated timer after a reassignment; -1 is the "turn just ended" sentinel.
    pub seat_timer: f64,
    /// A ROLE within the AGENT controller, not a controller of its own.
    pub is_subagent: bool,
    pub controller: ControllerKind,
    pub afk: bool,
    /// Held WASD direction (server-only intent).
    pub held_dir: Option<Direction>,
    /// Facing to adopt on arriving at a seat (click-to-sit).
    pub pending_sit_facing: Option<Direction>,
    /// Which point that walk is aimed at — claimed on ARRIVAL.
    pub pending_sit_point_id: Option<String>,
    pub pending_action: Option<PendingAction>,
    /// A kart this pawn walks towards in order to get in.
    pub pending_board: Option<i32>,
    pub pending_appliance: Option<PendingAppliance>,
    /// Right-click warp target, consumed when the despawn half finishes.
    pub pending_warp: Option<Tile>,
    pub parent_agent_id: Option<i32>,
    pub matrix_effect: Option<WarpPhase>,
    pub matrix_effect_timer: f64,
    /// The style playing — set with the phase, cleared with it.
    pub warp_style: Option<WarpStyleId>,
    /// The helmet worn while driving ('' = from my own head); empty when not in a kart.
    pub helmet: String,
    /// Owner name / display label.
    pub folder_name: Option<String>,
    /// The ACCOUNT, for anything resolved per user — never the display name.
    pub owner_id: Option<String>,
    /// A RACER's pace, 0…1 (engine state only).
    pub racer_skill: Option<f64>,
    pub team_name: Option<String>,
    pub agent_name: Option<String>,
    pub is_team_lead: Option<bool>,
    pub lead_agent_id: Option<i32>,
    pub team_uses_tmux: Option<bool>,
    pub input_tokens: u32,
    pub output_tokens: u32,
}

/// The reaction a pet is acting on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reaction {
    Chase,
    Flee,
}

/// `AffordanceKind` — what a pet's target is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AffordanceKind {
    Seat,
    Furniture,
    Station,
    Agent,
}

/// `PetAction`: the vocabulary shared by the brain (decides) and the engine (executes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PetAction {
    Wander,
    Sit,
    Chase,
    Flee,
    Drink,
    Talk,
}

impl PetAction {
    pub fn as_str(self) -> &'static str {
        match self {
            PetAction::Wander => "wander",
            PetAction::Sit => "sit",
            PetAction::Chase => "chase",
            PetAction::Flee => "flee",
            PetAction::Drink => "drink",
            PetAction::Talk => "talk",
        }
    }
}

/// A spawn or despawn fade (`effect`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PetEffect {
    Spawn,
    Despawn,
}

impl PetEffect {
    pub fn as_str(self) -> &'static str {
        match self {
            PetEffect::Spawn => "spawn",
            PetEffect::Despawn => "despawn",
        }
    }
}

/// `Pet`: a dog, cat or bird, driven by the world itself (`PET`).
#[derive(Clone, Debug)]
pub struct Pet {
    pub id: i32,
    pub kind: PetKind,
    pub variant: u32,
    pub state: PetState,
    pub dir: Direction,
    pub x: f64,
    pub y: f64,
    pub tile_col: i32,
    pub tile_row: i32,
    pub path: Path,
    pub move_progress: f64,
    /// Outlives the single path, which is what lets a hunter re-aim.
    pub reaction: Option<Reaction>,
    pub reaction_timer: f64,
    /// The heading this animal flees along, kept between re-aims (and never reversed).
    pub flee_heading: Option<(i32, i32)>,
    pub scuffle_partner_id: Option<i32>,
    pub scuffle_timer: f64,
    /// Rolled ONCE for the pair, so both sides agree.
    pub scuffle_won: bool,
    pub chase_cooldown: f64,
    pub frame: u32,
    pub frame_timer: f64,
    pub wander_timer: f64,
    pub target_kind: Option<AffordanceKind>,
    pub target_action: Option<PetAction>,
    pub target_seat_id: Option<String>,
    pub target_appliance: Option<ApplianceKind>,
    pub target_station_id: Option<String>,
    pub target_agent_id: Option<i32>,
    pub target_furniture_uid: Option<String>,
    pub sit_tile_col: i32,
    pub sit_tile_row: i32,
    pub sit_facing_dir: Direction,
    pub sit_timer: f64,
    /// Render lift while resting ON a desk surface.
    pub rest_lift: f64,
    pub lifespan_timer: f64,
    pub effect: Option<PetEffect>,
    pub effect_timer: f64,
}

impl Default for Pet {
    /// An inert placeholder: DESPAWN with an id no pet has, so the scans that skip a despawning
    /// animal skip it (used while a pet is lifted out of the map for its own tick).
    fn default() -> Self {
        Pet {
            id: i32::MIN,
            kind: PetKind::Dog,
            variant: 0,
            state: PetState::Despawn,
            dir: Direction::Down,
            x: 0.0,
            y: 0.0,
            tile_col: i32::MIN / 2,
            tile_row: i32::MIN / 2,
            path: Path::new(),
            move_progress: 0.0,
            reaction: None,
            reaction_timer: 0.0,
            flee_heading: None,
            scuffle_partner_id: None,
            scuffle_timer: 0.0,
            scuffle_won: false,
            chase_cooldown: 0.0,
            frame: 0,
            frame_timer: 0.0,
            wander_timer: 0.0,
            target_kind: None,
            target_action: None,
            target_seat_id: None,
            target_appliance: None,
            target_station_id: None,
            target_agent_id: None,
            target_furniture_uid: None,
            sit_tile_col: 0,
            sit_tile_row: 0,
            sit_facing_dir: Direction::Down,
            sit_timer: 0.0,
            rest_lift: 0.0,
            lifespan_timer: 0.0,
            effect: None,
            effect_timer: 0.0,
        }
    }
}

/// `PlayerSpot`: where a player was and what they were doing — what a returning viewer resumes.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct PlayerSpot {
    pub col: i32,
    pub row: i32,
    pub dir: Direction,
    pub point_id: Option<String>,
    pub sit: bool,
    pub afk: bool,
}
