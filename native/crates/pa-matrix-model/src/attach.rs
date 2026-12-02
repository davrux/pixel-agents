//! Attachments, pure half (matrix.md MATRIX-71..74, §3.2, §3.4.7, §3.4.8, §3.5.6, §3.6.2, §3.6.3):
//! image sniffing, file names and declared types, content validation, AES-256-CTR attachment
//! encryption, and the `mxc://` to HTTP resolution of `media.ts`.

use aes::Aes256;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use ctr::Ctr64BE;
use ctr::cipher::{KeyIvInit, StreamCipher};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::text::take_utf16_units;

/// Cap for a picture (send and automatic download).
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// Cap for a file upload.
pub const MAX_FILE_BYTES: usize = 50 * 1024 * 1024;
/// Cap for a clicked download (file or video).
pub const MAX_DOWNLOAD_BYTES: usize = 250 * 1024 * 1024;

/// Picture types that render (media.ts:92).
pub const RENDERABLE_TYPES: [&str; 6] = [
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/apng",
    "image/bmp",
];
/// Video types that play in place (media.ts:102).
pub const PLAYABLE_VIDEO_TYPES: [&str; 3] = ["video/mp4", "video/webm", "video/ogg"];

/// What `sniffImage` recognises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SniffedImage {
    /// `image/png`, `image/jpeg` or `image/gif`, from the bytes.
    pub mimetype: &'static str,
    /// Width.
    pub w: u32,
    /// Height.
    pub h: u32,
}

const PNG_MAGIC: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

/// PNG signature.
pub fn is_png(b: &[u8]) -> bool {
    b.len() >= 8 && b[..8] == PNG_MAGIC
}
fn is_jpeg(b: &[u8]) -> bool {
    b.len() > 3 && b[0] == 0xff && b[1] == 0xd8 && b[2] == 0xff
}
fn is_gif(b: &[u8]) -> bool {
    b.len() >= 10 && (&b[..6] == b"GIF87a" || &b[..6] == b"GIF89a")
}
fn is_webp(b: &[u8]) -> bool {
    b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP"
}

/// Type-only sniff (avatars): PNG, JPEG, GIF and WebP.
pub fn sniff_image_type(b: &[u8]) -> Option<&'static str> {
    if is_png(b) {
        Some("image/png")
    } else if is_jpeg(b) {
        Some("image/jpeg")
    } else if is_gif(b) {
        Some("image/gif")
    } else if is_webp(b) {
        Some("image/webp")
    } else {
        None
    }
}

fn be16(b: &[u8], i: usize) -> u32 {
    u32::from(u16::from_be_bytes([b[i], b[i + 1]]))
}

/// Identifies a PNG, JPEG or GIF and reads its size out of the header (§3.6.3).
pub fn sniff_image(b: &[u8]) -> Option<SniffedImage> {
    if is_png(b) {
        if b.len() < 24 || &b[12..16] != b"IHDR" {
            return None;
        }
        let w = u32::from_be_bytes([b[16], b[17], b[18], b[19]]);
        let h = u32::from_be_bytes([b[20], b[21], b[22], b[23]]);
        return (w > 0 && h > 0).then_some(SniffedImage {
            mimetype: "image/png",
            w,
            h,
        });
    }
    if is_jpeg(b) {
        let (w, h) = jpeg_size(b)?;
        return Some(SniffedImage {
            mimetype: "image/jpeg",
            w,
            h,
        });
    }
    if is_gif(b) {
        let w = u32::from(u16::from_le_bytes([b[6], b[7]]));
        let h = u32::from(u16::from_le_bytes([b[8], b[9]]));
        return (w > 0 && h > 0).then_some(SniffedImage {
            mimetype: "image/gif",
            w,
            h,
        });
    }
    None
}

fn jpeg_size(b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2usize;
    while i + 3 < b.len() {
        if b[i] != 0xff {
            i += 1;
            continue;
        }
        let marker = b[i + 1];
        if marker == 0xff {
            i += 1;
            continue;
        }
        if marker == 0x01 || (0xd0..=0xd9).contains(&marker) {
            i += 2;
            continue;
        }
        if marker == 0xda {
            return None;
        }
        let seg_len = be16(b, i + 2) as usize;
        if seg_len < 2 {
            return None;
        }
        let is_sof =
            (0xc0..=0xcf).contains(&marker) && marker != 0xc4 && marker != 0xc8 && marker != 0xcc;
        if is_sof {
            if i + 9 > b.len() {
                return None;
            }
            // `view.getUint16(i + 7)` throws a RangeError past the end in the TypeScript, which
            // surfaces as a failed pick; here it is a refusal as well.
            if i + 9 > b.len() {
                return None;
            }
            let h = be16(b, i + 5);
            let w = be16(b, i + 7);
            return (w > 0 && h > 0).then_some((w, h));
        }
        i += 2 + seg_len;
    }
    None
}

/// `sanitizeFilename`: the last segment after `/` or `\`, controls removed, trimmed, at most 120
/// UTF-16 units (never splitting a pair, DEV-MXM-02), `fallback` when nothing is left.
pub fn sanitize_filename(name: &str, fallback: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base
        .chars()
        .filter(|c| !matches!(*c, '\u{0}'..='\u{1f}' | '\u{7f}'))
        .collect();
    let clean = crate::text::js_trim(&clean);
    let clean = take_utf16_units(clean, 120);
    if clean.is_empty() {
        fallback.to_owned()
    } else {
        clean.to_owned()
    }
}

fn valid_mime(t: &str) -> bool {
    fn part(p: &str) -> bool {
        let mut cs = p.chars();
        let Some(first) = cs.next() else { return false };
        if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
            return false;
        }
        p.len() <= 63
            && cs.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "!#$&^_.+-".contains(c))
    }
    match t.split_once('/') {
        Some((a, b)) => part(a) && part(b),
        None => false,
    }
}

const UNSAFE_DECLARED: [&str; 7] = [
    "image/svg+xml",
    "text/html",
    "text/xml",
    "application/xml",
    "application/xhtml+xml",
    "text/javascript",
    "application/javascript",
];

/// `declaredType`: the OS type when plausible and inert, `application/octet-stream` otherwise.
pub fn declared_type(file_type: &str) -> String {
    let lower = file_type.trim().to_lowercase();
    let t = lower.split(';').next().unwrap_or("").trim();
    if !valid_mime(t) || UNSAFE_DECLARED.contains(&t) {
        "application/octet-stream".to_owned()
    } else {
        t.to_owned()
    }
}

/// The default name of a picture by its sniffed type.
pub fn default_picture_name(mimetype: &str) -> &'static str {
    match mimetype {
        "image/png" => "image.png",
        "image/jpeg" => "image.jpg",
        "image/gif" => "image.gif",
        _ => "image",
    }
}

/// `EncryptedFile` (§3.6.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedFile {
    /// `mxc://` address of the ciphertext.
    pub url: String,
    /// `key.k`.
    pub k: String,
    /// `iv`.
    pub iv: String,
    /// `hashes.sha256`.
    pub sha256: String,
    /// `v`, `v2` by default.
    pub v: String,
}

impl EncryptedFile {
    /// The wire object.
    pub fn to_json(&self) -> Value {
        json!({
            "url": self.url,
            "key": {"kty": "oct", "key_ops": ["encrypt", "decrypt"], "alg": "A256CTR", "k": self.k, "ext": true},
            "iv": self.iv,
            "hashes": {"sha256": self.sha256},
            "v": self.v,
        })
    }
}

fn as_encrypted_file(v: &Value) -> Option<EncryptedFile> {
    let f = v.as_object()?;
    let key = f.get("key")?.as_object()?;
    let url = f.get("url")?.as_str()?;
    if !url.starts_with("mxc://") {
        return None;
    }
    let k = key.get("k")?.as_str()?;
    let iv = f.get("iv")?.as_str()?;
    let sha = f.get("hashes")?.as_object()?.get("sha256")?.as_str()?;
    let v = f.get("v").and_then(Value::as_str).unwrap_or("v2");
    Some(EncryptedFile {
        url: url.to_owned(),
        k: k.to_owned(),
        iv: iv.to_owned(),
        sha256: sha.to_owned(),
        v: v.to_owned(),
    })
}

/// A validated `m.image`.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageContent {
    /// File name.
    pub body: String,
    /// `info.mimetype`, `""` when absent.
    pub mimetype: String,
    /// `info.size`, 0 when absent.
    pub size: f64,
    /// `info.w` when positive.
    pub w: Option<f64>,
    /// `info.h` when positive.
    pub h: Option<f64>,
    /// Plain address.
    pub url: Option<String>,
    /// Encrypted address.
    pub file: Option<EncryptedFile>,
}

/// A validated `m.file`, `m.audio` or `m.video`.
#[derive(Debug, Clone, PartialEq)]
pub struct FileContent {
    /// `m.file`, `m.audio` or `m.video`.
    pub msgtype: String,
    /// File name.
    pub body: String,
    /// `info.mimetype`, `""` when absent (remote text, shown only).
    pub mimetype: String,
    /// `info.size` when positive, else 0.
    pub size: f64,
    /// Plain address.
    pub url: Option<String>,
    /// Encrypted address.
    pub file: Option<EncryptedFile>,
}

fn mxc_of(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| s.starts_with("mxc://"))
        .map(str::to_owned)
}

/// `imageContentOf` (§3.5.6).
pub fn image_content_of(content: &Value) -> Option<ImageContent> {
    if content.get("msgtype").and_then(Value::as_str) != Some("m.image") {
        return None;
    }
    let info = content
        .get("info")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let file = content.get("file").and_then(as_encrypted_file);
    let url = content.get("url").and_then(mxc_of);
    if file.is_none() && url.is_none() {
        return None;
    }
    let pos = |k: &str| info.get(k).and_then(Value::as_f64).filter(|n| *n > 0.0);
    Some(ImageContent {
        body: content
            .get("body")
            .and_then(Value::as_str)
            .filter(|b| !b.is_empty())
            .unwrap_or("image")
            .to_owned(),
        mimetype: info
            .get("mimetype")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        size: info.get("size").and_then(Value::as_f64).unwrap_or(0.0),
        w: pos("w"),
        h: pos("h"),
        url,
        file,
    })
}

/// `fileContentOf` (§3.5.6).
pub fn file_content_of(content: &Value) -> Option<FileContent> {
    let msgtype = content.get("msgtype").and_then(Value::as_str)?;
    if !matches!(msgtype, "m.file" | "m.audio" | "m.video") {
        return None;
    }
    let info = content
        .get("info")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let file = content.get("file").and_then(as_encrypted_file);
    let url = content.get("url").and_then(mxc_of);
    if file.is_none() && url.is_none() {
        return None;
    }
    Some(FileContent {
        msgtype: msgtype.to_owned(),
        body: content
            .get("body")
            .and_then(Value::as_str)
            .filter(|b| !b.is_empty())
            .unwrap_or("file")
            .to_owned(),
        mimetype: info
            .get("mimetype")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        size: info
            .get("size")
            .and_then(Value::as_f64)
            .filter(|n| *n > 0.0)
            .unwrap_or(0.0),
        url,
        file,
    })
}

/// `isPlayableVideo`: the declared type, exactly, against an allow-list.
pub fn is_playable_video(c: &FileContent) -> bool {
    PLAYABLE_VIDEO_TYPES.contains(&c.mimetype.as_str())
}

/// `mediaKeyOf`: `file.url` else `url`, `""` for none.
pub fn media_key_of(url: Option<&str>, file: Option<&EncryptedFile>) -> String {
    file.map(|f| f.url.clone())
        .or_else(|| url.map(str::to_owned))
        .unwrap_or_default()
}

/// A user-visible attachment failure (display-ready text).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct AttachError(pub String);

/// An attachment encrypted for an encrypted room.
#[derive(Debug, Clone)]
pub struct Encrypted {
    /// The ciphertext to upload.
    pub ciphertext: Vec<u8>,
    /// The `EncryptedFile` without its address.
    pub file: EncryptedFile,
}

/// `encryptAttachment` (§3.6.2): a fresh key and an IV of 8 random bytes followed by 8 zero bytes
/// (the counter), AES-256-CTR with a 64-bit counter, SHA-256 of the ciphertext, unpadded base64.
pub fn encrypt_attachment(data: &[u8]) -> Result<Encrypted, AttachError> {
    let mut key = [0u8; 32];
    let mut iv = [0u8; 16];
    getrandom(&mut key)?;
    getrandom(&mut iv[..8])?;
    Ok(encrypt_with(data, &key, &iv))
}

fn getrandom(buf: &mut [u8]) -> Result<(), AttachError> {
    getrandom::fill(buf)
        .map_err(|_| AttachError("Couldn't get random bytes to encrypt that file.".into()))
}

/// Deterministic encryption with a given key and IV (tests, vectors).
pub fn encrypt_with(data: &[u8], key: &[u8; 32], iv: &[u8; 16]) -> Encrypted {
    let mut buf = data.to_vec();
    Ctr64BE::<Aes256>::new(key.into(), iv.into()).apply_keystream(&mut buf);
    let sha = Sha256::digest(&buf);
    Encrypted {
        file: EncryptedFile {
            url: String::new(),
            k: URL_SAFE_NO_PAD.encode(key),
            iv: STANDARD_NO_PAD.encode(iv),
            sha256: STANDARD_NO_PAD.encode(sha),
            v: "v2".to_owned(),
        },
        ciphertext: buf,
    }
}

/// Tolerant base64 (`fromBase64`): either alphabet, padding dropped before re-padding.
fn from_base64(s: &str) -> Result<Vec<u8>, AttachError> {
    let norm: String = s
        .trim_end_matches('=')
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .collect();
    STANDARD_NO_PAD
        .decode(norm.as_bytes())
        .map_err(|_| AttachError("The string to be decoded is not correctly encoded.".into()))
}

/// `decryptAttachment` (§3.6.2): version check, integrity hash compared as bytes, then decrypt.
pub fn decrypt_attachment(ciphertext: &[u8], file: &EncryptedFile) -> Result<Vec<u8>, AttachError> {
    if file.v != "v2" && file.v != "v1" {
        return Err(AttachError(format!(
            "Unsupported encrypted-file version \"{}\".",
            file.v
        )));
    }
    if file.sha256.is_empty() {
        return Err(AttachError(
            "This picture is missing its integrity hash.".into(),
        ));
    }
    let digest = Sha256::digest(ciphertext);
    let want = from_base64(&file.sha256)?;
    if digest.as_slice() != want.as_slice() {
        return Err(AttachError(
            "This picture failed its integrity check and was not opened.".into(),
        ));
    }
    let key = from_base64(&file.k)?;
    let iv = from_base64(&file.iv)?;
    let key: [u8; 32] = key
        .try_into()
        .map_err(|_| AttachError("The encryption key has the wrong length.".into()))?;
    let iv: [u8; 16] = iv
        .try_into()
        .map_err(|_| AttachError("The encryption IV has the wrong length.".into()))?;
    let mut buf = ciphertext.to_vec();
    Ctr64BE::<Aes256>::new((&key).into(), (&iv).into()).apply_keystream(&mut buf);
    Ok(buf)
}

/// Which route of the media API a request takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaRoute {
    /// `/_matrix/client/v1/media` with the bearer token.
    Authenticated,
    /// `/_matrix/media/v3`, no authorisation.
    Legacy,
}

/// A thumbnail request: `width`, `height` and `method=crop`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thumb {
    /// Width px (rounded).
    pub width: f64,
    /// Height px (rounded).
    pub height: f64,
}

fn valid_server(s: &str) -> bool {
    let (host, port) = if s.starts_with('[') {
        let Some(end) = s.find(']') else { return false };
        let rest = &s[end + 1..];
        let port = if rest.is_empty() {
            None
        } else if let Some(p) = rest.strip_prefix(':') {
            Some(p)
        } else {
            return false;
        };
        (&s[..=end], port)
    } else {
        match s.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (s, None),
        }
    };
    if let Some(p) = port
        && !((1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return (2..=45).contains(&inner.len())
            && inner
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.');
    }
    let ipv4 = {
        let parts: Vec<&str> = host.split('.').collect();
        parts.len() == 4
            && parts
                .iter()
                .all(|p| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
    };
    ipv4 || ((1..=255).contains(&host.len())
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.'))
}

/// Resolves `mxc://<server>/<mediaId>` against the homeserver origin (§3.2); `None` when the
/// address has a shape this client does not read.
pub fn mxc_to_http(
    base_origin: &str,
    mxc: &str,
    thumb: Option<Thumb>,
    route: MediaRoute,
) -> Option<String> {
    let rest = mxc.strip_prefix("mxc://")?;
    let (server, media_id) = rest.split_once('/')?;
    if !valid_server(server) {
        return None;
    }
    if media_id.is_empty()
        || !media_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    let origin = base_origin.trim_end_matches('/');
    let prefix = match route {
        MediaRoute::Authenticated => "/_matrix/client/v1/media",
        MediaRoute::Legacy => "/_matrix/media/v3",
    };
    Some(match thumb {
        None => format!("{origin}{prefix}/download/{server}/{media_id}?allow_redirect=true"),
        Some(t) => format!(
            "{origin}{prefix}/thumbnail/{server}/{media_id}?width={}&height={}&method=crop&allow_redirect=true",
            js_round(t.width),
            js_round(t.height)
        ),
    })
}

/// `Math.round`: halves go up.
fn js_round(n: f64) -> i64 {
    (n + 0.5).floor() as i64
}
