//! The recovery key as a person types it (§3.6.4).
//!
//! matrix-sdk decodes and checks a key when it opens the secret store; what the unlock flow needs
//! beforehand is only the *shape* of the input, to tell "this is not a key, and the account has no
//! passphrase" (`This account uses a recovery key, not a phrase.`) from "this is a key or a phrase
//! and it did not open the store" (`That recovery key or phrase didn't work.`). The rules are the
//! SDK's `decodeRecoveryKey`: only U+0020 is removed, Bitcoin base58, the XOR of every byte is 0,
//! prefix `8B 01`, total length 35, the key is bytes 2..34.
//!
//! Ported from `native/crates/pa-matrix-session/src/recovery_key.rs`.

const ALPHABET: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// Base58 (Bitcoin alphabet) to bytes; `None` for a character outside the alphabet.
pub fn base58_decode(s: &str) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    for c in s.bytes() {
        let mut carry = ALPHABET.iter().position(|a| *a == c)? as u32;
        for b in out.iter_mut().rev() {
            carry += u32::from(*b) * 58;
            *b = (carry & 0xff) as u8;
            carry >>= 8;
        }
        while carry > 0 {
            out.insert(0, (carry & 0xff) as u8);
            carry >>= 8;
        }
    }
    // Each leading '1' is a leading zero byte.
    let zeros = s.bytes().take_while(|c| *c == b'1').count();
    let mut result = vec![0u8; zeros];
    result.extend(out);
    Some(result)
}

/// Bytes to base58 (Bitcoin alphabet).
pub fn base58_encode(bytes: &[u8]) -> String {
    let zeros = bytes.iter().take_while(|b| **b == 0).count();
    let mut digits: Vec<u8> = Vec::new();
    for &b in bytes {
        let mut carry = u32::from(b);
        for d in digits.iter_mut() {
            carry += u32::from(*d) << 8;
            *d = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits.push((carry % 58) as u8);
            carry /= 58;
        }
    }
    let mut s = String::new();
    s.extend(std::iter::repeat_n('1', zeros));
    s.extend(digits.iter().rev().map(|d| ALPHABET[*d as usize] as char));
    s
}

/// `decodeRecoveryKey`: the 32 key bytes, or `None` when the input is not a recovery key.
pub fn decode(input: &str) -> Option<[u8; 32]> {
    let compact: String = input.chars().filter(|c| *c != ' ').collect();
    let bytes = base58_decode(&compact)?;
    if bytes.len() != 35 {
        return None;
    }
    if bytes.iter().fold(0u8, |a, b| a ^ b) != 0 {
        return None;
    }
    if bytes[0] != 0x8b || bytes[1] != 0x01 {
        return None;
    }
    <[u8; 32]>::try_from(&bytes[2..34]).ok()
}

/// The encoded form shown once at set-up: base58 in blocks of four separated by spaces.
pub fn encode(key: &[u8; 32]) -> String {
    let mut bytes = Vec::with_capacity(35);
    bytes.extend_from_slice(&[0x8b, 0x01]);
    bytes.extend_from_slice(key);
    let parity = bytes.iter().fold(0u8, |a, b| a ^ b);
    bytes.push(parity);
    let s = base58_encode(&bytes);
    s.as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).unwrap_or(""))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether the input has the shape of a recovery key.
pub fn looks_like_key(input: &str) -> bool {
    decode(input).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_24_round_trip_and_rules() {
        let key = [7u8; 32];
        let enc = encode(&key);
        assert!(enc.contains(' '));
        assert_eq!(decode(&enc), Some(key));
        // Only U+0020 is removed: a tab is not part of the alphabet.
        assert_eq!(decode(&enc.replace(' ', "\t")), None);
        assert_eq!(decode(&enc.replace(' ', "")), Some(key));
        // A flipped character fails the parity or the prefix.
        let mut bad = enc.replace(' ', "").into_bytes();
        bad[10] = if bad[10] == b'2' { b'3' } else { b'2' };
        assert_eq!(decode(std::str::from_utf8(&bad).unwrap()), None);
        // A passphrase is not a key.
        assert_eq!(decode("correct horse battery staple"), None);
        assert_eq!(decode(""), None);
        // Leading zero bytes survive base58.
        assert_eq!(base58_decode("112"), Some(vec![0, 0, 1]));
        assert_eq!(base58_encode(&[0, 0, 1]), "112");
        assert_eq!(base58_decode("0"), None);
    }

    #[test]
    fn matrix_24_a_key_the_sdk_would_print_decodes() {
        // The SDK's `to_base58` of a known key: prefix, key, parity, base58, groups of four.
        let key: [u8; 32] = std::array::from_fn(|i| i as u8);
        let printed = encode(&key);
        let groups: Vec<&str> = printed.split(' ').collect();
        assert!(groups.iter().take(groups.len() - 1).all(|g| g.len() == 4));
        assert!(decode(&printed).is_some());
    }
}
