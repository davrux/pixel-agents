//! What `onData` does with a packet that arrived (conference.md 3.4, CONFERENCE-60..65), as a pure
//! function so it can be proven against the TypeScript's own behaviour (`tests/oracle.rs`).

use crate::lk::packet::{self, DataPacket};
use crate::lk::throttle::ReactionThrottle;

/// A packet the call acts on.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// A chat line to show.
    Chat {
        /// `name || identity || '?'`.
        from: String,
        /// Sender identity, `?` without one.
        identity: String,
        /// The text.
        text: String,
        /// The sender's epoch ms, else the receive time.
        at: f64,
    },
    /// A reaction to play (known id, inside the sender's gap).
    Reaction {
        /// `name || identity`.
        from: String,
        /// Sender identity, `?` without one.
        identity: String,
        /// One of the five ids.
        r: String,
    },
    /// Somebody asked us to mute; `by` is the name for the notice (`Someone` without a sender).
    /// Whether the mic is on is the caller's to check (CONFERENCE-64).
    MuteMe {
        /// Who asked.
        by: String,
    },
}

/// `onData`: decodes, then the three branches. `sender` is the LiveKit participant's
/// `(name, identity)`, `None` for a packet the server wrote. Everything else is dropped.
pub fn handle_data(
    payload: &[u8],
    sender: Option<(&str, &str)>,
    own_identity: &str,
    now_ms: u64,
    throttle: &mut ReactionThrottle,
) -> Option<Incoming> {
    let packet = DataPacket::decode(payload)?;
    let (name, identity) = (sender.map(|s| s.0), sender.map(|s| s.1));
    match packet {
        DataPacket::Chat { text, at } => Some(Incoming::Chat {
            from: packet::sender_label(name, identity),
            identity: identity.unwrap_or("?").to_owned(),
            text,
            at: at.unwrap_or(now_ms as f64),
        }),
        DataPacket::Mute { target } => (target == own_identity).then(|| Incoming::MuteMe {
            by: match packet::sender_label(name, identity).as_str() {
                "?" => "Someone".to_owned(),
                label => label.to_owned(),
            },
        }),
        DataPacket::Reaction { r } => {
            let id = identity.unwrap_or("?");
            throttle.allow(id, now_ms).then(|| Incoming::Reaction {
                from: name.filter(|n| !n.is_empty()).unwrap_or(id).to_owned(),
                identity: id.to_owned(),
                r,
            })
        }
    }
}
