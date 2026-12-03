//! Constant-time comparison for anything a caller presents to prove it may act — a port of
//! `server/src/secretCompare.ts`. One implementation on purpose: two copies of a security
//! primitive is one copy that can quietly grow a `==` shortcut. The length check leaks only the
//! length of the expected secret.

use subtle::ConstantTimeEq;

pub fn secret_equals(provided: &str, expected: &str) -> bool {
    provided.len() == expected.len() && bool::from(provided.as_bytes().ct_eq(expected.as_bytes()))
}
