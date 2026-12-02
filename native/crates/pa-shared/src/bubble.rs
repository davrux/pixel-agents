//! The two chat-bubble sprites (SHAREDLOGIC-33). TS: `office/sprites/bubble-*.json`,
//! exported as `BUBBLE_WAITING_SPRITE` and `BUBBLE_PERMISSION_SPRITE`.
//!
//! 11 wide x 13 tall; `.` is transparent. Drawn with nearest-neighbour filtering at 1x.

/// Which bubble.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BubbleKind {
    /// A speech bubble with a green question mark.
    Waiting,
    /// A speech bubble with three amber dots.
    Permission,
}

/// `bubbleType == "permission"` draws the permission sprite, any other non-empty type the waiting
/// one, and an empty type nothing.
pub fn kind_for(bubble_type: &str) -> Option<BubbleKind> {
    match bubble_type {
        "" => None,
        "permission" => Some(BubbleKind::Permission),
        _ => Some(BubbleKind::Waiting),
    }
}

/// Sprite width in px.
pub const WIDTH: usize = 11;
/// Sprite height in px.
pub const HEIGHT: usize = 13;

const WAITING: [&str; HEIGHT] = [
    ".BBBBBBBBB.",
    "BFFFFFFFFFB",
    "BFFFGGGFFFB",
    "BFFGFFFGFFB",
    "BFFFFFFGFFB",
    "BFFFFFGFFFB",
    "BFFFFGFFFFB",
    "BFFFFFFFFFB",
    "BFFFFGFFFFB",
    ".BBBBBBBBB.",
    "....BBB....",
    ".....B.....",
    "...........",
];

const PERMISSION: [&str; HEIGHT] = [
    "BBBBBBBBBBB",
    "BFFFFFFFFFB",
    "BFFFFFFFFFB",
    "BFFFFFFFFFB",
    "BFFFFFFFFFB",
    "BFFAFAFAFFB",
    "BFFFFFFFFFB",
    "BFFFFFFFFFB",
    "BFFFFFFFFFB",
    "BBBBBBBBBBB",
    "....BBB....",
    ".....B.....",
    "...........",
];

fn colour(kind: BubbleKind, key: char) -> &'static str {
    match key {
        'B' => "#555566",
        'F' => "#EEEEFF",
        'G' if kind == BubbleKind::Waiting => "#44BB66",
        'A' if kind == BubbleKind::Permission => "#CCA700",
        _ => "",
    }
}

/// The sprite as rows of CSS hex colours (`""` = transparent), the `SpriteData` shape.
pub fn rows(kind: BubbleKind) -> Vec<Vec<&'static str>> {
    let grid = match kind {
        BubbleKind::Waiting => &WAITING,
        BubbleKind::Permission => &PERMISSION,
    };
    grid.iter()
        .map(|r| r.chars().map(|c| colour(kind, c)).collect())
        .collect()
}

/// The sprite as RGBA bytes, row-major, 11 x 13 x 4.
pub fn rgba(kind: BubbleKind) -> Vec<u8> {
    let mut out = Vec::with_capacity(WIDTH * HEIGHT * 4);
    for row in rows(kind) {
        for hex in row {
            out.extend_from_slice(&hex_to_rgba(hex));
        }
    }
    out
}

/// `#rrggbb` or `#rrggbbaa` to RGBA; the empty string is fully transparent and anything
/// malformed is transparent too.
pub fn hex_to_rgba(hex: &str) -> [u8; 4] {
    let h = hex.strip_prefix('#').unwrap_or("");
    let byte = |i: usize| h.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok());
    match h.len() {
        6 => match (byte(0), byte(2), byte(4)) {
            (Some(r), Some(g), Some(b)) => [r, g, b, 255],
            _ => [0; 4],
        },
        8 => match (byte(0), byte(2), byte(4), byte(6)) {
            (Some(r), Some(g), Some(b), Some(a)) => [r, g, b, a],
            _ => [0; 4],
        },
        _ => [0; 4],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(kind_for(""), None);
        assert_eq!(kind_for("permission"), Some(BubbleKind::Permission));
        assert_eq!(kind_for("waiting"), Some(BubbleKind::Waiting));
        assert_eq!(kind_for("whatever"), Some(BubbleKind::Waiting));
    }

    #[test]
    fn sizes_and_pixels() {
        for k in [BubbleKind::Waiting, BubbleKind::Permission] {
            let r = rows(k);
            assert_eq!((r.len(), r[0].len()), (HEIGHT, WIDTH));
            assert!(r.iter().all(|row| row.len() == WIDTH));
            assert_eq!(rgba(k).len(), WIDTH * HEIGHT * 4);
        }
        assert_eq!(hex_to_rgba("#555566"), [0x55, 0x55, 0x66, 255]);
        assert_eq!(hex_to_rgba(""), [0; 4]);
    }
}
