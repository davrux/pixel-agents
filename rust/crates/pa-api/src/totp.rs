//! TOTP (RFC 6238, SHA-1, 6 digits, 30 s) and recovery codes — a port of `server/src/totp.ts`.

use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::Digest;
use subtle::ConstantTimeEq;

pub const TOTP_DIGITS: usize = 6;
pub const TOTP_STEP_SEC: u64 = 30;
pub const TOTP_DRIFT_STEPS: i64 = 1;
const SECRET_BYTES: usize = 20;
const B32: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
pub const RECOVERY_CODE_COUNT: usize = 10;
const RECOVERY_ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";

pub fn base32_encode(buf: &[u8]) -> String {
    let (mut bits, mut value, mut out) = (0u32, 0u32, String::new());
    for &b in buf {
        value = (value << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            out.push(B32[((value >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
    }
    if bits > 0 {
        out.push(B32[((value << (5 - bits)) & 31) as usize] as char);
    }
    out
}

pub fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let (mut bits, mut value, mut out) = (0u32, 0u32, Vec::new());
    for ch in s
        .to_uppercase()
        .bytes()
        .filter(|c| !c.is_ascii_whitespace() && *c != b'=')
    {
        let v = B32.iter().position(|&b| b == ch)? as u32;
        value = (value << 5) | v;
        bits += 5;
        if bits >= 8 {
            out.push(((value >> (bits - 8)) & 0xff) as u8);
            bits -= 8;
        }
    }
    Some(out)
}

pub fn generate_secret() -> String {
    let mut b = [0u8; SECRET_BYTES];
    rand::rng().fill_bytes(&mut b);
    base32_encode(&b)
}

pub fn hotp(key: &[u8], counter: u64) -> String {
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(key).expect("hmac takes any key length");
    mac.update(&counter.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let o = (h[h.len() - 1] & 0x0f) as usize;
    let bin = u32::from_be_bytes([h[o], h[o + 1], h[o + 2], h[o + 3]]) & 0x7fff_ffff;
    format!("{:06}", bin % 1_000_000)
}

/// `normalizeCode`: at most 64 characters, whitespace and dashes removed.
pub fn normalize_code(raw: &str) -> String {
    raw.chars()
        .take(64)
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect()
}

/// The step a code is valid for within ±1 step of now, and only after `after_step` (a step is
/// accepted once). Constant-time compare per candidate.
pub fn verify_totp(secret: &str, code: &str, now_ms: u64, after_step: i64) -> Option<i64> {
    let key = base32_decode(secret).filter(|k| !k.is_empty())?;
    if code.len() != TOTP_DIGITS || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let now = (now_ms / 1000 / TOTP_STEP_SEC) as i64;
    let mut hit = None;
    for d in -TOTP_DRIFT_STEPS..=TOTP_DRIFT_STEPS {
        let step = now + d;
        let ok: bool = hotp(&key, step as u64).as_bytes().ct_eq(code.as_bytes()).into();
        if ok && step > after_step && hit.is_none() {
            hit = Some(step);
        }
    }
    hit
}

fn uri_component(s: &str) -> String {
    // encodeURIComponent's unreserved set.
    const SET: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'\'')
        .remove(b'(')
        .remove(b')');
    percent_encoding::utf8_percent_encode(s, SET).to_string()
}

/// `otpauthUri`: what the authenticator app scans.
pub fn otpauth_uri(secret: &str, issuer: &str, account: &str) -> String {
    let label = uri_component(&format!("{issuer}:{account}"));
    let q = form_urlencoded::Serializer::new(String::new())
        .append_pair("secret", secret)
        .append_pair("issuer", issuer)
        .append_pair("algorithm", "SHA1")
        .append_pair("digits", "6")
        .append_pair("period", "30")
        .finish();
    format!("otpauth://totp/{label}?{q}")
}

/// Ten codes, `xxxxx-xxxxx`, from an alphabet without look-alikes.
pub fn generate_recovery_codes() -> Vec<String> {
    (0..RECOVERY_CODE_COUNT)
        .map(|_| {
            let mut b = [0u8; 10];
            rand::rng().fill_bytes(&mut b);
            let s: String = b
                .iter()
                .map(|x| RECOVERY_ALPHABET[*x as usize % RECOVERY_ALPHABET.len()] as char)
                .collect();
            format!("{}-{}", &s[..5], &s[5..])
        })
        .collect()
}

pub fn normalize_recovery_code(raw: &str) -> String {
    raw.chars()
        .take(64)
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect()
}

/// SHA-256 hex of the normalized code (random, ~49 bits — nothing to slow down).
pub fn hash_recovery_code(code: &str) -> String {
    crate::text::hex(&sha2::Sha256::digest(normalize_recovery_code(code).as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32_round_trip() {
        let b = b"12345678901234567890";
        assert_eq!(base32_encode(b), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert_eq!(base32_decode(&base32_encode(b)).unwrap(), b);
        assert!(base32_decode("1!").is_none());
    }

    #[test]
    fn recovery_codes_shape() {
        let c = generate_recovery_codes();
        assert_eq!(c.len(), 10);
        assert!(c.iter().all(|x| x.len() == 11 && x.as_bytes()[5] == b'-'));
        assert_eq!(
            hash_recovery_code(&c[0]),
            hash_recovery_code(&c[0].to_uppercase().replace('-', " "))
        );
    }

    #[test]
    fn otpauth_uri_like_typescript() {
        assert_eq!(
            otpauth_uri("ABC", "pixel-agents", "ann@localhost"),
            "otpauth://totp/pixel-agents%3Aann%40localhost?secret=ABC&issuer=pixel-agents&algorithm=SHA1&digits=6&period=30"
        );
    }
}
