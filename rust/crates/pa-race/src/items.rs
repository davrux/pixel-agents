//! `race/items.ts`: what a kart can pick up from an item box and spend. A kart holds one item; a
//! box with nothing to give does nothing, which keeps boxes off the wire entirely.

/// `KartItem`: what a kart is holding. 0 is nothing, and the order IS the wire.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum KartItem {
    #[default]
    None = 0,
    Boost = 1,
    Shield = 2,
    Oil = 3,
}

impl KartItem {
    /// The wire number back to a kind; anything unknown is `None`.
    pub fn from_u8(v: u8) -> KartItem {
        match v {
            1 => KartItem::Boost,
            2 => KartItem::Shield,
            3 => KartItem::Oil,
            _ => KartItem::None,
        }
    }
}

/// `KartItemSpec`: what the HUD calls and draws an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KartItemSpec {
    pub kind: KartItem,
    pub label: &'static str,
    pub glyph: &'static str,
}

/// `KART_ITEMS`.
pub const KART_ITEMS: [KartItemSpec; 3] = [
    KartItemSpec {
        kind: KartItem::Boost,
        label: "Boost",
        glyph: "⏩",
    },
    KartItemSpec {
        kind: KartItem::Shield,
        label: "Shield",
        glyph: "🛡",
    },
    KartItemSpec {
        kind: KartItem::Oil,
        label: "Oil",
        glyph: "🛢",
    },
];

/// `ALL_KART_ITEMS`: every kind, for a race that switches none of them off.
pub const ALL_KART_ITEMS: [KartItem; 3] = [KartItem::Boost, KartItem::Shield, KartItem::Oil];

/// `kartItem`: the spec for a kind, or None for `None` and for anything this build does not know.
pub fn kart_item(kind: u8) -> Option<&'static KartItemSpec> {
    KART_ITEMS.iter().find(|i| i.kind as u8 == kind)
}

/// `drawItem`: what a box hands out for a roll in [0, 1), from the kinds this race allows (in
/// `KART_ITEMS` order). An empty pool hands out nothing.
pub fn draw_item(roll: f64, allowed: &[KartItem]) -> KartItem {
    let n = KART_ITEMS.iter().filter(|i| allowed.contains(&i.kind)).count();
    if n == 0 {
        return KartItem::None;
    }
    let at = ((roll * n as f64).floor().max(0.0) as usize).min(n - 1);
    KART_ITEMS
        .iter()
        .filter(|i| allowed.contains(&i.kind))
        .nth(at)
        .map_or(KartItem::None, |i| i.kind)
}
