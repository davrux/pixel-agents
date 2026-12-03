//! JavaScript's `Math` as V8 computes it, so a kart driven here takes the same line, to the bit
//! where possible, as one driven by the TypeScript engine.
//!
//! Measured over 200 000 random arguments against Node 24: `atan2` from the `libm` crate (the
//! fdlibm algorithm V8 also uses) and `hypot` written as V8's builtin (normalise by the larger,
//! Kahan-sum the squares) agree on every one; Rust's own `atan2`/`hypot` (the system libm) differ
//! on 18 % and 34 %. `sin`/`cos` differ from V8's in under 1 % of cases by one ulp whichever libm
//! is used, so traces are compared with a tolerance.

/// `Math.hypot(a, b)` — V8's algorithm (`MathHypot` in `builtins/math.tq`).
#[inline]
pub fn hypot(a: f64, b: f64) -> f64 {
    if a.is_infinite() || b.is_infinite() {
        return f64::INFINITY;
    }
    if a.is_nan() || b.is_nan() {
        return f64::NAN;
    }
    let (x, y) = (a.abs(), b.abs());
    let max = x.max(y);
    if max == 0.0 {
        return 0.0;
    }
    let mut sum = 0.0f64;
    let mut compensation = 0.0f64;
    for v in [x, y] {
        let n = v / max;
        let summand = n * n - compensation;
        let preliminary = sum + summand;
        compensation = (preliminary - sum) - summand;
        sum = preliminary;
    }
    sum.sqrt() * max
}

/// `Math.atan2(y, x)` (fdlibm).
#[inline]
pub fn atan2(y: f64, x: f64) -> f64 {
    libm::atan2(y, x)
}

/// `Math.sin`.
#[inline]
pub fn sin(x: f64) -> f64 {
    libm::sin(x)
}

/// `Math.cos`.
#[inline]
pub fn cos(x: f64) -> f64 {
    libm::cos(x)
}

/// `Math.sign` for a number that is not NaN (0 stays 0).
#[inline]
pub fn sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        x
    }
}
