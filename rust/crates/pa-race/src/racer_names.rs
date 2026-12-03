//! `race/racerNames.ts`: the computer drivers' names and skills, and the difficulty setting.

/// `RACER_NAMES`.
pub const RACER_NAMES: [&str; 12] = [
    "Rocket", "Bolt", "Turbo", "Dash", "Comet", "Blaze", "Nitro", "Zip", "Ember", "Vortex", "Piston", "Quasar",
];

/// `RACER_SKILLS`: per grid position, so the field is mixed rather than sorted.
pub const RACER_SKILLS: [f64; 12] = [0.92, 0.78, 0.66, 0.55, 0.85, 0.72, 0.6, 0.48, 0.88, 0.69, 0.58, 0.5];

/// `RaceDifficulty`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RaceDifficulty {
    Easy,
    #[default]
    Medium,
    Hard,
}

impl RaceDifficulty {
    pub fn as_str(self) -> &'static str {
        match self {
            RaceDifficulty::Easy => "easy",
            RaceDifficulty::Medium => "medium",
            RaceDifficulty::Hard => "hard",
        }
    }

    /// `isDifficulty` as a parse: a typed argument from a client is checked, never cast.
    pub fn parse(s: &str) -> Option<RaceDifficulty> {
        match s {
            "easy" => Some(RaceDifficulty::Easy),
            "medium" => Some(RaceDifficulty::Medium),
            "hard" => Some(RaceDifficulty::Hard),
            _ => None,
        }
    }

    /// `DIFFICULTY[d]`: the factor on every racer's skill.
    pub fn factor(self) -> f64 {
        match self {
            RaceDifficulty::Easy => 0.72,
            RaceDifficulty::Medium => 1.0,
            RaceDifficulty::Hard => 1.16,
        }
    }

    /// Index in `RACE_DIFFICULTIES` (the wire order).
    pub fn index(self) -> u8 {
        self as u8
    }
}

/// `RACE_DIFFICULTIES`: wire order, APPEND-ONLY.
pub const RACE_DIFFICULTIES: [RaceDifficulty; 3] = [RaceDifficulty::Easy, RaceDifficulty::Medium, RaceDifficulty::Hard];

/// `DEFAULT_DIFFICULTY`.
pub const DEFAULT_DIFFICULTY: RaceDifficulty = RaceDifficulty::Medium;

/// `isDifficulty`.
pub fn is_difficulty(value: &str) -> bool {
    RaceDifficulty::parse(value).is_some()
}
