//! The engine's one source of randomness — every `Math.random()` of the TypeScript engine is a
//! call on this, so a test can seed it (or script it) and a run is reproducible.
//!
//! The draws are not the same NUMBERS as V8's `Math.random` (nothing could make them so); what is
//! preserved is how each one is USED — `Math.floor(r * n)`, `min + r * (max - min)` — so a scripted
//! sequence makes the same decisions in both engines.

/// A boxed `() -> [0, 1)` — seeded SplitMix64 by default, or anything a test supplies.
pub struct Rng(Box<dyn FnMut() -> f64 + Send>);

impl std::fmt::Debug for Rng {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Rng")
    }
}

impl Default for Rng {
    fn default() -> Self {
        Rng::seeded(0x5eed)
    }
}

impl Rng {
    /// SplitMix64, 53 bits of mantissa per draw.
    pub fn seeded(seed: u64) -> Rng {
        let mut state = seed;
        Rng(Box::new(move || {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^= z >> 31;
            (z >> 11) as f64 / (1u64 << 53) as f64
        }))
    }

    /// Any generator — a test stubbing `Math.random`, typically.
    pub fn from_fn(f: impl FnMut() -> f64 + Send + 'static) -> Rng {
        Rng(Box::new(f))
    }

    /// Always the same value (`Math.random = () => v`).
    pub fn constant(v: f64) -> Rng {
        Rng(Box::new(move || v))
    }

    /// `Math.random()`.
    #[inline]
    pub fn random(&mut self) -> f64 {
        (self.0)()
    }

    /// `Math.floor(Math.random() * len)`, kept inside the slice even for a stub returning 1.
    #[inline]
    pub fn index(&mut self, len: usize) -> usize {
        let i = (self.random() * len as f64).floor();
        if i <= 0.0 {
            0
        } else {
            (i as usize).min(len.saturating_sub(1))
        }
    }

    /// `min + Math.random() * (max - min)` (`randomRange`).
    #[inline]
    pub fn range(&mut self, min: f64, max: f64) -> f64 {
        min + self.random() * (max - min)
    }

    /// `min + Math.floor(Math.random() * (max - min + 1))` (`randomInt`).
    #[inline]
    pub fn int(&mut self, min: i32, max: i32) -> i32 {
        min + (self.random() * (max - min + 1) as f64).floor() as i32
    }
}
