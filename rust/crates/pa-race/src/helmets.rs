//! `race/helmets.ts`: the helmet a driver wears — twelve shells in five patterns, in a fixed order
//! (APPEND ONLY: the id is what is stored per account).

/// `HelmetPattern`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HelmetPattern {
    Plain,
    Stripe,
    Twin,
    Halves,
    Spots,
}

impl HelmetPattern {
    pub fn as_str(self) -> &'static str {
        match self {
            HelmetPattern::Plain => "plain",
            HelmetPattern::Stripe => "stripe",
            HelmetPattern::Twin => "twin",
            HelmetPattern::Halves => "halves",
            HelmetPattern::Spots => "spots",
        }
    }

    pub fn parse(s: &str) -> Option<HelmetPattern> {
        PATTERNS.iter().find(|p| p.0.as_str() == s).map(|p| p.0)
    }

    fn label(self) -> &'static str {
        PATTERNS.iter().find(|p| p.0 == self).map_or("", |p| p.1)
    }
}

/// `HelmetStyle`: one helmet's colours, as the renderer needs them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelmetStyle {
    pub id: String,
    pub label: String,
    pub shell: &'static str,
    pub trim: &'static str,
    pub pattern: HelmetPattern,
}

/// `SHELLS`: (id, label, shell, trim).
const SHELLS: [(&str, &str, &str, &str); 12] = [
    ("cherry", "Cherry", "#c51a1b", "#f1efec"),
    ("midnight", "Midnight", "#26386f", "#e7da00"),
    ("sun", "Sun", "#e7da00", "#141312"),
    ("moss", "Moss", "#5aa348", "#f1efec"),
    ("amber", "Amber", "#d47a1e", "#141312"),
    ("plum", "Plum", "#8a4cc0", "#f1efec"),
    ("lagoon", "Lagoon", "#2fb3c0", "#141312"),
    ("blossom", "Blossom", "#d6629e", "#f1efec"),
    ("chalk", "Chalk", "#f1efec", "#c51a1b"),
    ("soot", "Soot", "#242220", "#e7da00"),
    ("rust", "Rust", "#7c2634", "#d47a1e"),
    ("mint", "Mint", "#7fbf6a", "#26386f"),
];

/// `PATTERNS`: (id, label).
const PATTERNS: [(HelmetPattern, &str); 5] = [
    (HelmetPattern::Plain, "plain"),
    (HelmetPattern::Stripe, "stripe"),
    (HelmetPattern::Twin, "twin stripe"),
    (HelmetPattern::Halves, "halves"),
    (HelmetPattern::Spots, "spots"),
];

/// `HELMETS`: every shell in every pattern — twelve times five, in a fixed order.
pub fn helmets() -> &'static [HelmetStyle] {
    static ALL: std::sync::OnceLock<Vec<HelmetStyle>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        SHELLS
            .iter()
            .flat_map(|&(id, label, shell, trim)| {
                PATTERNS.iter().map(move |&(p, _)| HelmetStyle {
                    id: format!("{id}-{}", p.as_str()),
                    label: format!("{label} {}", p.label()),
                    shell,
                    trim,
                    pattern: p,
                })
            })
            .collect()
    })
}

/// `DEFAULT_HELMET`: "use the colours of my own head".
pub const DEFAULT_HELMET: &str = "";

/// `isHelmetId`: the empty string counts — it is the derived default.
pub fn is_helmet_id(value: &str) -> bool {
    value == DEFAULT_HELMET || helmets().iter().any(|h| h.id == value)
}

/// `helmetStyle`: the style for an id, or None for "derive it from the driver's own sheet".
pub fn helmet_style(id: &str) -> Option<&'static HelmetStyle> {
    if id.is_empty() {
        return None;
    }
    helmets().iter().find(|h| h.id == id)
}
