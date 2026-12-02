//! WIRE-13 .. WIRE-16: what a failed join and a closed socket mean.

use crate::JoinFailure;

/// `KICK_CLOSE_CODE` (`shared/src/commands.ts:18`): sent to every connection of an account on
/// `/kick`, `/delete`, a password change or an admin's reset, disable or delete.
pub const KICK_CLOSE_CODE: u16 = 4100;

/// `isZoneLockedError`: the lower-cased message contains `zone-locked`.
pub fn is_zone_locked(message: &str) -> bool {
    message.to_lowercase().contains("zone-locked")
}

/// `isForbiddenError`: the lower-cased message contains `forbidden`.
pub fn is_forbidden(message: &str) -> bool {
    message.to_lowercase().contains("forbidden")
}

/// `isAuthError` (`room.ts:81-88`): not zone-locked and not forbidden (they share code 526 with
/// `unauthorized`, so only the text tells them apart), and the code is 525 (`AUTH_FAILED`) or 401,
/// or the message contains `unauthorized` or `onauth`.
pub fn is_auth(code: Option<i64>, message: &str) -> bool {
    if is_zone_locked(message) || is_forbidden(message) {
        return false;
    }
    let m = message.to_lowercase();
    code == Some(525) || code == Some(401) || m.contains("unauthorized") || m.contains("onauth")
}

/// WIRE-13: the class of a rejected join. Auth first (it excludes the other two), then
/// forbidden (a private zone: fall back to the default zone), then zone-locked (status line only,
/// there is no password prompt), then everything else with its message.
pub fn classify_join_error(code: Option<i64>, message: &str) -> JoinFailure {
    if is_auth(code, message) {
        JoinFailure::Auth
    } else if is_forbidden(message) {
        JoinFailure::Forbidden
    } else if is_zone_locked(message) {
        JoinFailure::ZoneLocked
    } else {
        JoinFailure::Other(message.to_owned())
    }
}

/// What a close of an established session means (wire.md 3.13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseClass {
    /// We closed it.
    Deliberate,
    /// 4100: shown as the "Kicked" card, never reconnected.
    Kicked,
    /// 1000: the server ended it normally; nothing to show.
    Normal,
    /// 1001, 1005, 1006, 4010: the SDK would try to reconnect.
    Reconnectable,
    /// Anything else (4000, 4001, 4002, 4003, 1009, ...): WIRE-15, the overlay and the health poll.
    Gone,
}

/// WIRE-14 .. WIRE-16, WIRE-45. `code` is `None` when the socket ended without a close frame
/// (that is 1006 to a browser).
pub fn classify_close(code: Option<u16>, deliberate: bool) -> CloseClass {
    if deliberate {
        return CloseClass::Deliberate;
    }
    match code.unwrap_or(1006) {
        KICK_CLOSE_CODE => CloseClass::Kicked,
        1000 => CloseClass::Normal,
        1001 | 1005 | 1006 | 4010 => CloseClass::Reconnectable,
        _ => CloseClass::Gone,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_13_join_errors_are_classified_by_message_not_by_code_alone() {
        use JoinFailure::*;
        let cases: [(Option<i64>, &str, JoinFailure); 10] = [
            (Some(525), "", Auth),
            (Some(401), "", Auth),
            (Some(526), "unauthorized", Auth),
            (Some(526), "Unauthorized", Auth),
            (Some(526), "forbidden", Forbidden),
            (Some(526), "zone-locked", ZoneLocked),
            (Some(526), "onAuth failed", Auth),
            (Some(4002), "", Other(String::new())),
            (None, "", Other(String::new())),
            // both words: not an auth error (the exclusion), and forbidden wins over zone-locked
            (Some(526), "unauthorized forbidden", Forbidden),
        ];
        for (code, msg, want) in cases {
            assert_eq!(classify_join_error(code, msg), want, "{code:?} {msg:?}");
        }
        // 525 with a forbidden message is still forbidden
        assert_eq!(classify_join_error(Some(525), "Forbidden"), Forbidden);
        assert_eq!(classify_join_error(Some(500), "boom"), Other("boom".into()));
    }

    #[test]
    fn wire_14_to_16_close_codes() {
        use CloseClass::*;
        assert_eq!(classify_close(Some(4100), false), Kicked);
        assert_eq!(classify_close(Some(4100), true), Deliberate);
        assert_eq!(classify_close(Some(1000), false), Normal);
        for c in [1001, 1005, 1006, 4010] {
            assert_eq!(classify_close(Some(c), false), Reconnectable, "{c}");
        }
        assert_eq!(classify_close(None, false), Reconnectable);
        for c in [4000, 4001, 4002, 4003, 1009, 1011] {
            assert_eq!(classify_close(Some(c), false), Gone, "{c}");
        }
    }
}
