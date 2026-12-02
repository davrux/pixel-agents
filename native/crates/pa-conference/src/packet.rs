//! The data channel (CONFERENCE-60..65, conference.md 3.4): `{t:'chat',text,at}`,
//! `{t:'react',r}`, `{t:'mute',target}` as UTF-8 JSON, reliable, no topic.
//!
//! The encoder writes the bytes `JSON.stringify` writes for the same object (key order as listed,
//! no spaces, an integral `at` without a fraction), because a peer running livekit-client compares
//! nothing but the parsed object, while a peer running THIS code and a future change of either
//! side is easier to reason about with identical bytes. `tests/oracle.rs` holds the recorded
//! `JSON.stringify` output of the TypeScript sender and the decision table of its `onData`
//! (`tests/fixtures/oracle.json`, from `tools/oracle.mts`).
//!
//! The decoder is `onData` (`LiveKitConference.ts:561`): `TextDecoder` (BOM dropped, bad bytes
//! become U+FFFD), `JSON.parse`, then the three `msg.t` branches. Everything else, including every
//! parse failure, is dropped without a trace ([`DataPacket::decode`] returns `None`).

use serde_json::Value;

/// Reaction ids (exactly five, CONFERENCE-62); unknown ids are ignored by the receiver.
pub const REACTIONS: [&str; 5] = ["up", "heart", "laugh", "clap", "party"];

/// Whether `id` is one of the five reaction ids (`reactionById`).
pub fn is_reaction(id: &str) -> bool {
    REACTIONS.contains(&id)
}

/// Data-channel packets (CONFERENCE-60..65).
#[derive(Debug, Clone, PartialEq)]
pub enum DataPacket {
    /// Chat. The UI caps what it SENDS at 500 UTF-16 units (CONFERENCE-66); the receiver imposes
    /// no limit. `at` is the sender's epoch ms; `None` when the packet carried no number (the
    /// engine then substitutes the receive time).
    Chat {
        /// Text.
        text: String,
        /// Sender's epoch ms.
        at: Option<f64>,
    },
    /// Emoji reaction by id.
    Reaction {
        /// One of [`REACTIONS`].
        r: String,
    },
    /// Mute request, sent to the target identity only.
    Mute {
        /// Target identity.
        target: String,
    },
}

impl DataPacket {
    /// Decodes; `None` for anything malformed, of an unknown `t`, or rejected by its own rule
    /// (a chat without a string `text`, a mute without a string `target`, a reaction that is not
    /// one of the five ids). The per-sender reaction gap and "the mute names me" are the
    /// engine's, because they need the sender and the clock.
    pub fn decode(bytes: &[u8]) -> Option<DataPacket> {
        let text = String::from_utf8_lossy(bytes);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let msg: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            // JSON.parse accepts a lone surrogate escape (`"\ud800"`) and the DOM then shows
            // U+FFFD for it; a Rust string cannot hold one, so it becomes U+FFFD here.
            Err(_) if text.contains("\\u") => {
                serde_json::from_str(&replace_lone_surrogates(text)).ok()?
            }
            Err(_) => return None,
        };
        let obj = msg.as_object()?;
        match obj.get("t")?.as_str()? {
            "chat" => {
                let text = obj.get("text")?.as_str()?.to_owned();
                let at = obj.get("at").and_then(Value::as_f64);
                Some(DataPacket::Chat { text, at })
            }
            "mute" => Some(DataPacket::Mute {
                target: obj.get("target")?.as_str()?.to_owned(),
            }),
            "react" => {
                let r = obj.get("r")?.as_str()?;
                is_reaction(r).then(|| DataPacket::Reaction { r: r.to_owned() })
            }
            _ => None,
        }
    }

    /// The bytes `JSON.stringify` writes for the sender's object. A chat without `at` is written
    /// without it (the TypeScript sender always has one).
    pub fn encode(&self) -> Vec<u8> {
        let s = |v: &str| serde_json::to_string(v).expect("a string always serialises");
        match self {
            DataPacket::Chat { text, at } => match at {
                Some(at) => format!(
                    r#"{{"t":"chat","text":{},"at":{}}}"#,
                    s(text),
                    js_number(*at)
                ),
                None => format!(r#"{{"t":"chat","text":{}}}"#, s(text)),
            },
            DataPacket::Reaction { r } => format!(r#"{{"t":"react","r":{}}}"#, s(r)),
            DataPacket::Mute { target } => format!(r#"{{"t":"mute","target":{}}}"#, s(target)),
        }
        .into_bytes()
    }
}

/// Replaces each `\uD800`..`\uDFFF` escape that is not half of a valid pair by `\ufffd`.
/// Backslash pairs are skipped as a unit, so `\\ud800` (an escaped backslash and the letters) stays.
fn replace_lone_surrogates(s: &str) -> String {
    let b = s.as_bytes();
    let hex4 = |i: usize| -> Option<u32> {
        let h = s.get(i..i + 4)?;
        h.bytes()
            .all(|c| c.is_ascii_hexdigit())
            .then(|| u32::from_str_radix(h, 16).ok())?
    };
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            if b[i + 1] == b'u'
                && let Some(u) = hex4(i + 2)
            {
                let high = (0xd800..0xdc00).contains(&u);
                let low = (0xdc00..0xe000).contains(&u);
                let pair = high
                    && s.get(i + 6..i + 8) == Some("\\u")
                    && hex4(i + 8).is_some_and(|v| (0xdc00..0xe000).contains(&v));
                if pair {
                    out.push_str(&s[i..i + 12]);
                    i += 12;
                    continue;
                }
                if high || low {
                    out.push_str("\\ufffd");
                    i += 6;
                    continue;
                }
            }
            // Any other escape is copied whole (the char after the backslash may be multibyte).
            let n = s[i + 1..].chars().next().map_or(0, char::len_utf8);
            out.push_str(&s[i..i + 1 + n]);
            i += 1 + n;
        } else {
            let n = s[i..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&s[i..i + n]);
            i += n;
        }
    }
    out
}

/// A number as `JSON.stringify` writes it: integral values without ".0", non-finite as `null`.
fn js_number(v: f64) -> String {
    if !v.is_finite() {
        return "null".into();
    }
    if v.fract() == 0.0 && v.abs() < 1e21 {
        // -0 is "0" in JSON.stringify
        return format!("{}", v as i128);
    }
    serde_json::to_string(&v).unwrap_or_else(|_| "null".into())
}

/// The label a chat line carries for a sender (`p?.name || p?.identity || '?'`): the name unless
/// it is empty, else the identity unless that is empty, else `?`.
pub fn sender_label(name: Option<&str>, identity: Option<&str>) -> String {
    name.filter(|n| !n.is_empty())
        .or(identity.filter(|i| !i.is_empty()))
        .unwrap_or("?")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conference_65_malformed_and_unknown_are_ignored() {
        assert_eq!(DataPacket::decode(b"not json"), None);
        assert_eq!(DataPacket::decode(br#"{"t":"wave"}"#), None);
        assert_eq!(DataPacket::decode(br#"{"t":"react","r":"boo"}"#), None);
        assert_eq!(DataPacket::decode(br#"null"#), None);
        assert_eq!(DataPacket::decode(br#"[1]"#), None);
        assert_eq!(
            DataPacket::decode(br#"{"t":"mute","target":"a"}"#),
            Some(DataPacket::Mute { target: "a".into() })
        );
        assert!(matches!(
            DataPacket::decode(br#"{"t":"chat","text":"hi","at":1.5}"#),
            Some(DataPacket::Chat { at: Some(_), .. })
        ));
        assert!(matches!(
            DataPacket::decode(br#"{"t":"chat","text":"hi","at":"x"}"#),
            Some(DataPacket::Chat { at: None, .. })
        ));
    }

    #[test]
    fn conference_60_chat_bytes_are_json_stringify_bytes() {
        let p = DataPacket::Chat {
            text: "hi \"you\" \u{1f600}\n".into(),
            at: Some(1_700_000_000_123.0),
        };
        assert_eq!(
            String::from_utf8(p.encode()).unwrap(),
            "{\"t\":\"chat\",\"text\":\"hi \\\"you\\\" \u{1f600}\\n\",\"at\":1700000000123}"
        );
    }

    #[test]
    fn sender_label_prefers_name_then_identity() {
        assert_eq!(sender_label(Some("Ada"), Some("ada")), "Ada");
        assert_eq!(sender_label(Some(""), Some("ada")), "ada");
        assert_eq!(sender_label(None, Some("ada")), "ada");
        assert_eq!(sender_label(None, None), "?");
        assert_eq!(sender_label(Some(""), Some("")), "?");
    }
}

#[cfg(test)]
mod surrogate_tests {
    use super::*;

    #[test]
    fn a_lone_surrogate_escape_becomes_the_replacement_character() {
        let p = DataPacket::decode(
            br#"{"t":"chat","text":"a\ud800b\udc00c\\ud800d\ud83d\ude00e","at":1}"#,
        )
        .unwrap();
        assert_eq!(
            p,
            DataPacket::Chat {
                text: "a\u{fffd}b\u{fffd}c\\ud800d\u{1f600}e".into(),
                at: Some(1.0)
            }
        );
    }
}
