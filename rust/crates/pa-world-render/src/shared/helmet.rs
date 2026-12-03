//! The driver's helmet: the styles of `shared/src/office/race/helmets.ts` and the painter and
//! derived colours of `client/src/render/helmetArt.ts`. Pure, so golden-testable.

/// `SHELLS`: (id, shell, trim).
const SHELLS: [(&str, u32, u32); 12] = [
    ("cherry", 0xc51a1b, 0xf1efec),
    ("midnight", 0x26386f, 0xe7da00),
    ("sun", 0xe7da00, 0x141312),
    ("moss", 0x5aa348, 0xf1efec),
    ("amber", 0xd47a1e, 0x141312),
    ("plum", 0x8a4cc0, 0xf1efec),
    ("lagoon", 0x2fb3c0, 0x141312),
    ("blossom", 0xd6629e, 0xf1efec),
    ("chalk", 0xf1efec, 0xc51a1b),
    ("soot", 0x242220, 0xe7da00),
    ("rust", 0x7c2634, 0xd47a1e),
    ("mint", 0x7fbf6a, 0x26386f),
];

const PATTERNS: [&str; 5] = ["plain", "stripe", "twin", "halves", "spots"];

/// A helmet's colours (0xRRGGBB) and pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HelmetStyle {
    pub shell: u32,
    pub trim: u32,
    pub pattern: &'static str,
}

/// `helmetStyle`: `<shell>-<pattern>`; empty or unknown ⇒ None (the colours are then DERIVED).
pub fn helmet_style(id: &str) -> Option<HelmetStyle> {
    let (shell, pattern) = id.split_once('-')?;
    let s = SHELLS.iter().find(|s| s.0 == shell)?;
    let p = PATTERNS.iter().find(|p| **p == pattern)?;
    Some(HelmetStyle {
        shell: s.1,
        trim: s.2,
        pattern: p,
    })
}

const FALLBACK_SHELL: u32 = 0xc51a1b;
const FALLBACK_TRIM: u32 = 0xf1efec;

/// `derivedHelmet`: colours taken from the skin's down-facing first frame. `rows` are that frame's
/// pixels, `None` = transparent.
pub fn derived_helmet(rows: &[Vec<Option<u32>>]) -> HelmetStyle {
    let plain = |shell, trim| HelmetStyle {
        shell,
        trim,
        pattern: "plain",
    };
    if rows.is_empty() {
        return plain(FALLBACK_SHELL, FALLBACK_TRIM);
    }
    let pick = |row: i64| -> Option<u32> {
        let line = &rows[row.clamp(0, rows.len() as i64 - 1) as usize];
        // Most common colour; on a tie the one seen FIRST (a JS Map iterates in insertion order).
        let mut seen: Vec<(u32, u32)> = Vec::new();
        for c in line.iter().flatten() {
            match seen.iter_mut().find(|(k, _)| k == c) {
                Some((_, n)) => *n += 1,
                None => seen.push((*c, 1)),
            }
        }
        let mut best = None;
        let mut most = 0;
        for (c, n) in seen {
            if n > most {
                most = n;
                best = Some(c);
            }
        }
        best
    };
    let mut top = 0usize;
    while top < rows.len() && !rows[top].iter().any(Option::is_some) {
        top += 1;
    }
    let shell = pick(top as i64 + 1).unwrap_or(FALLBACK_SHELL);
    let trim = pick(top as i64 + (rows.len() as f64 * 0.28).round() as i64).unwrap_or(FALLBACK_TRIM);
    plain(shell, if trim == shell { FALLBACK_TRIM } else { trim })
}

/// `paint`: a `size`×`size` grid of colours (`None` = transparent).
pub fn paint(style: HelmetStyle, size: u32) -> Vec<Option<u32>> {
    let s = size as f64;
    let c = (s - 1.0) / 2.0;
    let r = s / 2.0 - 0.5;
    let mut px = vec![None; (size * size) as usize];
    for y in 0..size {
        for x in 0..size {
            let dx = x as f64 - c;
            let dy = y as f64 - c;
            let d = dx.hypot(dy);
            if d > r {
                continue;
            }
            let mut colour = style.shell;
            let spot = |sy: f64| (dx + r * 0.35).hypot(dy - sy * r * 0.4) < s * 0.13;
            let patterned = match style.pattern {
                "stripe" => dy.abs() <= s * 0.11,
                "twin" => (dy.abs() - s * 0.22).abs() <= s * 0.08,
                "halves" => dx < 0.0,
                "spots" => spot(1.0) || spot(-1.0),
                _ => false,
            };
            if patterned {
                colour = style.trim;
            }
            if dx > r * 0.18 && d < r * 0.88 {
                colour = 0x141312;
            }
            if d > r - 1.0 {
                colour = 0x0a0908;
            }
            px[(y * size + x) as usize] = Some(colour);
        }
    }
    px
}

/// RGBA8 bytes of a painted grid.
pub fn to_rgba(px: &[Option<u32>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(px.len() * 4);
    for p in px {
        match p {
            Some(c) => out.extend_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, *c as u8, 255]),
            None => out.extend_from_slice(&[0, 0, 0, 0]),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_and_derivation() {
        assert_eq!(helmet_style("sun-twin").unwrap().shell, 0xe7da00);
        assert!(helmet_style("").is_none());
        assert!(helmet_style("sun-zigzag").is_none());
        let rows = vec![
            vec![None; 4],
            vec![None, Some(1), Some(1), Some(2)],
            vec![Some(5); 4],
            vec![Some(1); 4],
        ];
        let d = derived_helmet(&rows);
        assert_eq!(d.shell, 5);
        // top = 1; trim row = 1 + round(4·0.28) = 2 → also 5 → falls back.
        assert_eq!(d.trim, FALLBACK_TRIM);
        let px = paint(helmet_style("cherry-plain").unwrap(), 14);
        assert_eq!(px[0], None);
        assert_eq!(px[7 * 14], None);
        assert_eq!(px[7 * 14 + 1], Some(0x0a0908));
    }
}
