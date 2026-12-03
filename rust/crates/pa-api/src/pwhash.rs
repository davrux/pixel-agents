//! Password hashing for every credential: accounts, locked zones, meeting rooms — a port of
//! `server/src/pwhash.ts`. One self-describing scheme, `scrypt$N$r$p$salt$hash`, so a stored hash
//! carries its own cost and verification bounds what a stored row may ask for (see
//! [`crate::auth::verify_hash`]). Both functions are slow by design: call them off the async
//! workers.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rand::RngCore;

pub use crate::auth::verify_hash;

const N_LOG2: u8 = 14; // N = 16384, ≈ 16 MB
const R: u32 = 8;
const P: u32 = 1;
const KEYLEN: usize = 32;

/// `hashPassword`.
pub fn hash_password(password: &str) -> String {
    let mut salt = [0u8; 16];
    rand::rng().fill_bytes(&mut salt);
    let params = scrypt::Params::new(N_LOG2, R, P, KEYLEN).expect("static scrypt params");
    let mut out = [0u8; KEYLEN];
    scrypt::scrypt(password.as_bytes(), &salt, &params, &mut out).expect("scrypt output length");
    format!(
        "scrypt${}${R}${P}${}${}",
        1u32 << N_LOG2,
        STANDARD.encode(salt),
        STANDARD.encode(out)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_format() {
        let h = hash_password("hunter22");
        assert!(h.starts_with("scrypt$16384$8$1$"));
        assert!(verify_hash(Some(&h), "hunter22"));
        assert!(!verify_hash(Some(&h), "hunter23"));
        assert!(!verify_hash(None, "hunter22"));
    }
}
