//! The Element "MEGOLM SESSION DATA" key file (MATRIX-28, MATRIX-29, §3.6.1).
//!
//! The cryptography is matrix-sdk's (`Encryption::export_room_keys` / `import_room_keys`, the same
//! Rust codec Element uses). What this module owns is everything around it that the TypeScript
//! decides: finding the header and footer by substring, tolerating whitespace, the rounds bound
//! of 2 000 000 (Element has none; a hostile file must not hang the import), the three error
//! kinds and their words, wrapping an export at 64 columns, and the 32 MiB cap. `keyfile.json`,
//! recorded from `client/src/matrix/keyfile.ts` itself, pins the classification of nineteen files.
//!
//! Ported from `native/crates/pa-matrix-session/src/keyfile.rs`.

use base64::Engine as _;

use crate::session::texts;

const HEADER: &str = "-----BEGIN MEGOLM SESSION DATA-----";
const FOOTER: &str = "-----END MEGOLM SESSION DATA-----";
/// PBKDF2 rounds an export uses (and what Element writes).
pub const DEFAULT_ROUNDS: u32 = 500_000;
/// The most rounds an import accepts (MATRIX-29's hostile-file bound).
pub const MAX_ROUNDS: u32 = 2_000_000;
/// version(1) + salt(16) + iv(16) + rounds(4) + hmac(32).
pub const MIN_BODY_LEN: usize = 1 + 16 + 16 + 4 + 32;
/// A file larger than this is refused before it is read (32 MiB).
pub const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// The export passphrase minimum, in UTF-16 code units.
pub const MIN_EXPORT_PASSPHRASE_UNITS: usize = 8;
/// The import passphrase maximum.
pub const MAX_IMPORT_PASSPHRASE_CHARS: usize = 256;

/// The three kinds of key-file failure the view words itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyFileErrorKind {
    /// No header and footer.
    NotAKeyFile,
    /// The HMAC did not verify.
    BadPassphrase,
    /// Structurally broken.
    Corrupt,
}

/// A key-file failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyFileError {
    /// Which one.
    pub kind: KeyFileErrorKind,
}

impl KeyFileError {
    /// The line the import view shows (`describeKeyFileError`).
    pub fn text(&self) -> &'static str {
        match self.kind {
            KeyFileErrorKind::BadPassphrase => texts::BAD_KEY_PASSPHRASE,
            KeyFileErrorKind::NotAKeyFile => texts::NOT_A_KEY_FILE,
            KeyFileErrorKind::Corrupt => texts::KEY_FILE_DAMAGED,
        }
    }
}

impl std::fmt::Display for KeyFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text())
    }
}

impl std::error::Error for KeyFileError {}

/// The structure of a file that passed the checks that need no key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspected {
    /// PBKDF2 rounds declared by the file.
    pub rounds: u32,
    /// The file rewritten the way an export writes it (header, base64 wrapped at 64 columns,
    /// footer, no trailing newline).
    pub canonical: String,
}

/// Everything `decryptKeyFile` checks before it derives a key, in the same order: header and
/// footer located by substring (the footer must follow the header), whitespace removed between
/// them, base64, minimum length, version 1, rounds within 1..=2 000 000.
pub fn inspect(text: &str) -> Result<Inspected, KeyFileError> {
    let corrupt = KeyFileError {
        kind: KeyFileErrorKind::Corrupt,
    };
    let header_at = text.find(HEADER);
    let footer_at = text.find(FOOTER);
    let (Some(h), Some(f)) = (header_at, footer_at) else {
        return Err(KeyFileError {
            kind: KeyFileErrorKind::NotAKeyFile,
        });
    };
    if f < h {
        return Err(KeyFileError {
            kind: KeyFileErrorKind::NotAKeyFile,
        });
    }
    let between = &text[h + HEADER.len()..f];
    // JS `\s`: the whole ECMAScript whitespace set, not just ASCII.
    let b64: String = between.chars().filter(|c| !crate::js::is_js_whitespace(*c)).collect();
    let body = base64::engine::general_purpose::STANDARD
        .decode(b64.as_bytes())
        .map_err(|_| corrupt)?;
    if body.len() < MIN_BODY_LEN || body[0] != 1 {
        return Err(corrupt);
    }
    let rounds = u32::from_be_bytes([body[33], body[34], body[35], body[36]]);
    if !(1..=MAX_ROUNDS).contains(&rounds) {
        return Err(corrupt);
    }
    Ok(Inspected {
        rounds,
        canonical: wrap_canonical(&b64),
    })
}

/// `-----BEGIN…-----\n<base64 wrapped at 64>\n-----END…-----` with no trailing newline.
pub fn wrap_canonical(b64: &str) -> String {
    let mut out = String::with_capacity(b64.len() + b64.len() / 64 + HEADER.len() + FOOTER.len() + 4);
    out.push_str(HEADER);
    out.push('\n');
    let bytes = b64.as_bytes();
    for (i, chunk) in bytes.chunks(64).enumerate() {
        if i > 0 {
            out.push('\n');
        }
        // base64 is ASCII.
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
    }
    out.push('\n');
    out.push_str(FOOTER);
    out
}

/// Rewrites an export as the format specifies (the SDK writes the base64 on one line).
pub fn canonical_export(sdk_text: &str) -> Result<String, KeyFileError> {
    inspect(sdk_text).map(|i| i.canonical)
}

/// MATRIX-28's validation, in its order: either field empty, then length, then mismatch.
pub fn validate_export_passphrase(pass: &str, confirm: &str) -> Result<(), &'static str> {
    if pass.is_empty() || confirm.is_empty() {
        return Err(texts::ENTER_PASSPHRASE);
    }
    if pass.encode_utf16().count() < MIN_EXPORT_PASSPHRASE_UNITS {
        return Err(texts::PASSPHRASE_TOO_SHORT);
    }
    if pass != confirm {
        return Err(texts::PASSPHRASES_DIFFER);
    }
    Ok(())
}
