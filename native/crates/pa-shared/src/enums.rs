//! Closed enums with tolerant decoding (SHAREDLOGIC-05, -07, -08, -09).
//! TS: `shared/src/office/types.ts`, `timetracking.ts`.
//!
//! Every string enum offers `parse(&str) -> Option<Self>`; callers map `None` to the documented
//! fallback (an unknown pose draws as idle, an unknown pet state as idle, ...). The client never
//! throws on a value it does not know (3.08).

/// Synced `dir`. Note the TS numbering: DOWN 0, LEFT 1, RIGHT 2, UP 3 (not the sheet row order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Direction {
    /// 0
    #[default]
    Down = 0,
    /// 1
    Left = 1,
    /// 2
    Right = 2,
    /// 3
    Up = 3,
}

impl Direction {
    /// Decodes a synced value; outside 0..3 gives `(Down, true)` (WIRE-12: draw as 0 and raise
    /// the mismatch flag once).
    pub fn from_synced(v: u8) -> (Direction, bool) {
        match v {
            0 => (Direction::Down, false),
            1 => (Direction::Left, false),
            2 => (Direction::Right, false),
            3 => (Direction::Up, false),
            _ => (Direction::Down, true),
        }
    }

    /// The wire number.
    pub fn as_i32(self) -> i32 {
        self as i32
    }

    /// The direction for a number in 0..=3.
    pub fn from_i32(v: i32) -> Option<Direction> {
        match v {
            0 => Some(Direction::Down),
            1 => Some(Direction::Left),
            2 => Some(Direction::Right),
            3 => Some(Direction::Up),
            _ => None,
        }
    }

    /// The message of the one-shot mismatch report for a bad synced `dir`
    /// (`"{where}.dir = {value}"`, `where` being `character` or `pet`).
    pub fn mismatch_text(place: &str, value: u8) -> String {
        format!("{place}.dir = {value}")
    }
}

macro_rules! string_enum {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $v:ident = $s:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($(#[$vm])* $v),+ }
        impl $name {
            /// Every value, in TS declaration order.
            pub const ALL: &'static [$name] = &[$($name::$v),+];
            /// The wire string.
            pub fn as_str(self) -> &'static str { match self { $($name::$v => $s),+ } }
            /// Tolerant decode: `None` for an unknown string.
            pub fn parse(s: &str) -> Option<Self> { match s { $($s => Some($name::$v),)+ _ => None } }
        }
    };
}

string_enum!(
    /// `CharacterState`.
    CharacterState { /** idle */ Idle = "idle", /** walk */ Walk = "walk", /** type */ Type = "type", /** sit */ Sit = "sit" }
);
string_enum!(
    /// `CharacterPose`.
    CharacterPose {
        /** idle */ Idle = "idle", /** walk */ Walk = "walk", /** typing */ Typing = "typing",
        /** reading */ Reading = "reading", /** coffee */ Coffee = "coffee",
        /** drink */ Drink = "drink", /** sit */ Sit = "sit"
    }
);
string_enum!(
    /// `PetState` (a synced string; new values cost no schema change).
    PetState {
        /** spawn */ Spawn = "spawn", /** wander */ Wander = "wander", /** idle */ Idle = "idle",
        /** sit */ Sit = "sit", /** drink */ Drink = "drink", /** feed */ Feed = "feed",
        /** talk */ Talk = "talk", /** scuffle */ Scuffle = "scuffle", /** win */ Win = "win",
        /** lose */ Lose = "lose", /** despawn */ Despawn = "despawn"
    }
);
string_enum!(
    /// `PetKind` (string form; the synced `PetSync.kind` is a uint8, see [`PetKind::from_synced`]).
    PetKind { /** dog */ Dog = "dog", /** cat */ Cat = "cat", /** bird */ Bird = "bird" }
);
impl PetKind {
    /// `PetSync.kind` as the client decodes it (`OfficeScene.ts:1480`): `1` is a cat, `2` a bird
    /// and every other value, including 3 and up, a dog. Unknown is not an error here.
    pub fn from_synced(v: u8) -> PetKind {
        match v {
            1 => PetKind::Cat,
            2 => PetKind::Bird,
            _ => PetKind::Dog,
        }
    }

    /// The synced number (0 dog, 1 cat, 2 bird).
    pub fn to_synced(self) -> u8 {
        match self {
            PetKind::Dog => 0,
            PetKind::Cat => 1,
            PetKind::Bird => 2,
        }
    }

    /// Who this kind hunts (`CHASES`, a ring): dog hunts cat, cat hunts bird, bird hunts dog.
    pub fn hunts(self) -> &'static [PetKind] {
        match self {
            PetKind::Dog => &[PetKind::Cat],
            PetKind::Cat => &[PetKind::Bird],
            PetKind::Bird => &[PetKind::Dog],
        }
    }

    /// `chases(hunter, quarry)`.
    pub fn chases(self, quarry: PetKind) -> bool {
        self.hunts().contains(&quarry)
    }

    /// `fleesFrom(kind)`: every kind that hunts this one and that this one does not hunt back,
    /// in table key order (SHAREDLOGIC-09).
    pub fn flees_from(self) -> Vec<PetKind> {
        PetKind::ALL
            .iter()
            .copied()
            .filter(|&other| other.chases(self) && !self.chases(other))
            .collect()
    }
}

string_enum!(
    /// `ApplianceKind`.
    ApplianceKind { /** coffee */ Coffee = "coffee", /** drink */ Drink = "drink", /** pet_feed */ PetFeed = "pet_feed" }
);

impl ApplianceKind {
    /// The pose adopted at this appliance (`APPLIANCES[kind].pose`).
    pub fn pose(self) -> &'static str {
        match self {
            ApplianceKind::Coffee => "coffee",
            ApplianceKind::Drink => "drink",
            ApplianceKind::PetFeed => "feed",
        }
    }

    /// Whether a character may use it.
    pub fn character_may(self) -> bool {
        !matches!(self, ApplianceKind::PetFeed)
    }

    /// Whether a pet may use it.
    pub fn pet_may(self) -> bool {
        !matches!(self, ApplianceKind::Coffee)
    }

    /// `APPLIANCES_FOR.character` (declaration order).
    pub const FOR_CHARACTER: &'static [ApplianceKind] =
        &[ApplianceKind::Coffee, ApplianceKind::Drink];
    /// `APPLIANCES_FOR.pet` (declaration order).
    pub const FOR_PET: &'static [ApplianceKind] = &[ApplianceKind::Drink, ApplianceKind::PetFeed];
}

string_enum!(
    /// `SurfaceKind`.
    SurfaceKind { /** rough */ Rough = "rough", /** boost */ Boost = "boost", /** item */ Item = "item", /** ice */ Ice = "ice" }
);
string_enum!(
    /// `WorkStatus` (`shared/src/timetracking.ts`); `None` is the valid empty status `''`.
    WorkStatus {
        /** '' */ None = "", /** working */ Working = "working", /** break */ Break = "break",
        /** homeoffice */ HomeOffice = "homeoffice", /** trip */ Trip = "trip", /** away */ Away = "away"
    }
);

impl WorkStatus {
    /// `WORK_STATUS_ICON[status]`.
    pub fn icon(self) -> &'static str {
        match self {
            WorkStatus::None => "",
            WorkStatus::Working => "\u{1F7E2}",
            WorkStatus::Break => "\u{23F8}",
            WorkStatus::HomeOffice => "\u{1F3E0}",
            WorkStatus::Trip => "\u{2708}",
            WorkStatus::Away => "\u{1F534}",
        }
    }

    /// `WORK_STATUS_LABEL[status]`.
    pub fn label(self) -> &'static str {
        match self {
            WorkStatus::None => "",
            WorkStatus::Working => "Working",
            WorkStatus::Break => "On a break",
            WorkStatus::HomeOffice => "Home office",
            WorkStatus::Trip => "Business trip",
            WorkStatus::Away => "Off the clock",
        }
    }

    /// The glyph the client draws for a synced status string: `WORK_STATUS_ICON[work] ?? ""`, so
    /// an unknown status renders nothing (SHAREDLOGIC-05).
    pub fn icon_for(raw: &str) -> &'static str {
        WorkStatus::parse(raw).map_or("", WorkStatus::icon)
    }
}

/// `isWorkStatus(v)`: membership in the six strings.
pub fn is_work_status(v: &str) -> bool {
    WorkStatus::parse(v).is_some()
}

/// `ControllerKind` (synced uint8). 0 is NONE, the deny-by-default zero; `RACER = 4` is a
/// computer racing driver (SHAREDLOGIC-07: the code has five kinds, CLAUDE.md lists four).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ControllerKind {
    /// 0: nobody claimed this pawn.
    #[default]
    None,
    /// 1
    Human,
    /// 2
    Agent,
    /// 3
    Pet,
    /// 4
    Racer,
    /// A value this build does not know (newer server): treated as `None` for input.
    Unknown(u8),
}

impl ControllerKind {
    /// Decodes the synced byte.
    pub fn from_synced(v: u8) -> Self {
        match v {
            0 => Self::None,
            1 => Self::Human,
            2 => Self::Agent,
            3 => Self::Pet,
            4 => Self::Racer,
            n => Self::Unknown(n),
        }
    }
}

/// `TileType.VOID`: a ground cell that is neither drawn nor walkable.
pub const TILE_VOID: i32 = -1;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_12_dir_out_of_range_is_down_with_flag() {
        assert_eq!(Direction::from_synced(7), (Direction::Down, true));
        assert_eq!(Direction::from_synced(3), (Direction::Up, false));
        assert_eq!(Direction::mismatch_text("pet", 9), "pet.dir = 9");
    }

    #[test]
    fn pet_kind_decode_is_dog_by_default() {
        assert_eq!(PetKind::from_synced(0), PetKind::Dog);
        assert_eq!(PetKind::from_synced(1), PetKind::Cat);
        assert_eq!(PetKind::from_synced(2), PetKind::Bird);
        assert_eq!(PetKind::from_synced(3), PetKind::Dog);
        assert_eq!(PetKind::from_synced(255), PetKind::Dog);
    }

    #[test]
    fn species_ring_and_flight() {
        assert_eq!(PetKind::Dog.flees_from(), vec![PetKind::Bird]);
        assert_eq!(PetKind::Cat.flees_from(), vec![PetKind::Dog]);
        assert_eq!(PetKind::Bird.flees_from(), vec![PetKind::Cat]);
        assert!(PetKind::Dog.chases(PetKind::Cat));
        assert!(!PetKind::Dog.chases(PetKind::Dog));
    }

    #[test]
    fn appliance_table() {
        assert_eq!(ApplianceKind::PetFeed.pose(), "feed");
        assert!(ApplianceKind::Drink.character_may() && ApplianceKind::Drink.pet_may());
        assert!(!ApplianceKind::Coffee.pet_may());
        assert!(!ApplianceKind::PetFeed.character_may());
    }

    #[test]
    fn work_status_glyphs() {
        assert_eq!(WorkStatus::icon_for("away"), "\u{1F534}");
        assert_eq!(WorkStatus::icon_for("nope"), "");
        assert!(is_work_status("") && !is_work_status("WORKING"));
    }

    #[test]
    fn controller_kinds() {
        assert_eq!(ControllerKind::from_synced(4), ControllerKind::Racer);
        assert_eq!(ControllerKind::from_synced(9), ControllerKind::Unknown(9));
    }
}
