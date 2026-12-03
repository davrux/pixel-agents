//! MATRIX-34: what an encrypted room shows about encryption, decided once and purely so the room
//! list, the room header, the timeline and the composer cannot disagree. The panel crates draw
//! the answer; they do not re-derive it from [`CryptoState`].
//!
//! Ported from `native/crates/pa-matrix-session/src/room_encryption.rs`.

use std::collections::HashMap;

use crate::session::texts;
use crate::session::types::CryptoState;

/// The notice line of a room (the three priorities of MATRIX-34, highest first).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomNotice {
    /// `This room is now end-to-end encrypted.`, one shot, for a room seen unencrypted in this run.
    NowEncrypted,
    /// `Unlock encryption to read older messages.` followed by an `Unlock` link; also the
    /// timeline's top notice.
    UnlockToReadOlder,
    /// `Encryption isn't available in this session.`
    Unavailable,
}

impl RoomNotice {
    /// The sentence.
    pub fn text(self) -> &'static str {
        match self {
            RoomNotice::NowEncrypted => texts::ROOM_NOW_ENCRYPTED,
            RoomNotice::UnlockToReadOlder => texts::UNLOCK_TO_READ_OLDER,
            RoomNotice::Unavailable => texts::ENCRYPTION_UNAVAILABLE_NOTICE,
        }
    }

    /// Whether the sentence is followed by the `Unlock` link (which opens the encryption view and
    /// focuses the unlock field).
    pub fn has_unlock_link(self) -> bool {
        matches!(self, RoomNotice::UnlockToReadOlder)
    }
}

/// The 🔒 of a room row and of the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lock {
    /// The warning variant: this device cannot read the room yet.
    pub warn: bool,
    /// The tooltip.
    pub title: &'static str,
}

/// What the composer may do. While encryption is `unavailable` nothing can be sent in ANY room: a
/// message the crypto layer cannot encrypt would otherwise go out in the clear, or fail late.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Composer {
    /// The normal composer.
    Available,
    /// Hidden entirely (text, send, attach, emoji, the reply/edit bar) and replaced by the line;
    /// reply, thread and edit menu entries are withheld; a pasted or dropped file is refused with
    /// [`texts::SENDING_UNAVAILABLE`].
    Replaced(&'static str),
}

/// The answer for one room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomEncryption {
    /// `None` for an unencrypted room.
    pub lock: Option<Lock>,
    /// The notice under the header, if any.
    pub notice: Option<RoomNotice>,
    /// The composer state.
    pub composer: Composer,
}

/// Decides MATRIX-34 for a room. `now_encrypted` is the one-shot from
/// [`EncryptionWatch::observe`].
pub fn room_encryption(encrypted: bool, now_encrypted: bool, crypto: CryptoState) -> RoomEncryption {
    let composer = if crypto == CryptoState::Unavailable {
        Composer::Replaced(texts::ENCRYPTION_UNAVAILABLE_COMPOSER)
    } else {
        Composer::Available
    };
    if !encrypted {
        return RoomEncryption {
            lock: None,
            notice: None,
            composer,
        };
    }
    let notice = if now_encrypted {
        Some(RoomNotice::NowEncrypted)
    } else if crypto == CryptoState::Locked {
        Some(RoomNotice::UnlockToReadOlder)
    } else if crypto == CryptoState::Unavailable {
        Some(RoomNotice::Unavailable)
    } else {
        None
    };
    RoomEncryption {
        lock: Some(Lock {
            warn: crypto.lock_is_warning(),
            title: crypto.lock_title(),
        }),
        notice,
        composer,
    }
}

/// Remembers which rooms were seen unencrypted in this run, so a room that turns encrypted gets
/// its one-shot notice. Entries are dropped with [`forget`](Self::forget) when a room disappears
/// from the list (the memory contract: nothing keyed by a room outlives it).
#[derive(Debug, Default)]
pub struct EncryptionWatch {
    seen: HashMap<String, bool>,
}

impl EncryptionWatch {
    /// An empty watch (a new run).
    pub fn new() -> Self {
        Self::default()
    }

    /// Reports a room's current encryption. Returns true exactly once, on the transition from a
    /// state seen unencrypted to encrypted; a room first seen encrypted never fires.
    pub fn observe(&mut self, room_id: &str, encrypted: bool) -> bool {
        match self.seen.insert(room_id.to_owned(), encrypted) {
            Some(false) => encrypted,
            _ => false,
        }
    }

    /// The room left the list.
    pub fn forget(&mut self, room_id: &str) {
        self.seen.remove(room_id);
    }

    /// How many rooms are remembered.
    pub fn len(&self) -> usize {
        self.seen.len()
    }

    /// Whether nothing is remembered.
    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_34_priorities_and_lock_titles() {
        use CryptoState::*;
        // an unencrypted room has no lock and no notice
        let r = room_encryption(false, false, Locked);
        assert_eq!((r.lock, r.notice), (None, None));
        // one-shot beats the unlock notice
        let r = room_encryption(true, true, Locked);
        assert_eq!(r.notice, Some(RoomNotice::NowEncrypted));
        // locked: warn lock + unlock notice with its link
        let r = room_encryption(true, false, Locked);
        assert_eq!(
            r.lock,
            Some(Lock {
                warn: true,
                title: texts::E2EE_TITLE_WARN
            })
        );
        assert_eq!(r.notice, Some(RoomNotice::UnlockToReadOlder));
        assert!(r.notice.unwrap().has_unlock_link());
        // unavailable: warn lock, its own notice, composer replaced (also when unencrypted)
        let r = room_encryption(true, false, Unavailable);
        assert_eq!(r.notice, Some(RoomNotice::Unavailable));
        assert_eq!(r.lock.map(|l| l.warn), Some(true));
        assert_eq!(r.composer, Composer::Replaced(texts::ENCRYPTION_UNAVAILABLE_COMPOSER));
        let r = room_encryption(false, false, Unavailable);
        assert_eq!(r.composer, Composer::Replaced(texts::ENCRYPTION_UNAVAILABLE_COMPOSER));
        // every other state: plain lock, no notice, a usable composer
        for st in [MemoryOnly, Unknown, NeverSetUp, Unlocking, WrongKey, Ready] {
            let r = room_encryption(true, false, st);
            assert_eq!(
                r.lock,
                Some(Lock {
                    warn: false,
                    title: texts::E2EE_TITLE
                }),
                "{st:?}"
            );
            assert_eq!(r.notice, None, "{st:?}");
            assert_eq!(r.composer, Composer::Available, "{st:?}");
        }
    }

    #[test]
    fn matrix_34_the_now_encrypted_notice_fires_once_per_transition() {
        let mut w = EncryptionWatch::new();
        assert!(!w.observe("!a", true), "first seen encrypted: never");
        assert!(!w.observe("!b", false));
        assert!(!w.observe("!b", false));
        assert!(w.observe("!b", true), "unencrypted then encrypted");
        assert!(!w.observe("!b", true), "only once");
        // a room that left and came back is a new room as far as this run knows
        w.forget("!b");
        assert!(!w.observe("!b", true));
        assert_eq!(w.len(), 2);
        w.forget("!a");
        w.forget("!b");
        assert!(w.is_empty());
    }
}
