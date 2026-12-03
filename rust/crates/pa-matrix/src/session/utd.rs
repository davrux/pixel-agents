//! Undecryptable rows and their words (MATRIX-32, §3.7.3, §8.4 risk "UTD mapping").
//!
//! The words and the follow-up action per failure CODE are the TypeScript's table, pinned by
//! `tests/fixtures/decrypt_errors.json`. The codes themselves are matrix-js-sdk's, produced by
//! `RustCrypto.onMegolmDecryptionError` out of the Rust crypto crate's classification plus three
//! heuristics (membership at the event, "sent before this device existed", the server backup).
//! [`failure_code`] is that function ported over the Rust SDK's own
//! [`UnableToDecryptReason`], with the heuristics' inputs made explicit in [`UtdContext`].
//!
//! Ported from `native/crates/pa-matrix-session/src/utd.rs`.

use matrix_sdk::deserialized_responses::{DeviceLinkProblem, UnableToDecryptReason, VerificationLevel, WithheldCode};

use crate::session::texts;

/// What the row offers next (both open the encryption view and focus the unlock field).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UtdAction {
    /// `Unlock`.
    Unlock,
    /// `Verify`.
    Verify,
}

/// A row's undecryptable state: the code (also its tooltip), the words, the action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Utd {
    /// matrix-js-sdk's failure code (an unknown code is kept, as the row's tooltip).
    pub code: String,
    /// The line shown in the row.
    pub text: &'static str,
    /// A link, if the situation has one.
    pub action: Option<UtdAction>,
}

/// `(code, text, action)` of crypto.ts `DECRYPT_ERROR_TABLE`, in its order.
pub const TABLE: &[(&str, &str, Option<UtdAction>)] = &[
    (
        "MEGOLM_UNKNOWN_INBOUND_SESSION_ID",
        "🔒 Waiting for this message's key…",
        Some(UtdAction::Unlock),
    ),
    (
        "OLM_UNKNOWN_MESSAGE_INDEX",
        "🔒 Sent to this room before this point — your key doesn't cover it.",
        Some(UtdAction::Unlock),
    ),
    (
        "HISTORICAL_MESSAGE_BACKUP_UNCONFIGURED",
        "🔒 Sent before you signed in on this device, and you have no key backup.",
        Some(UtdAction::Unlock),
    ),
    (
        "HISTORICAL_MESSAGE_NO_KEY_BACKUP",
        "🔒 Sent before you signed in on this device — not in your key backup.",
        Some(UtdAction::Unlock),
    ),
    (
        "HISTORICAL_MESSAGE_WORKING_BACKUP",
        "🔒 Fetching this message's key from your backup…",
        None,
    ),
    (
        "HISTORICAL_MESSAGE_USER_NOT_JOINED",
        "🔒 Sent before you joined this room.",
        None,
    ),
    (
        "MEGOLM_KEY_WITHHELD",
        "🔒 The sender chose not to share this message's key.",
        None,
    ),
    (
        "MEGOLM_KEY_WITHHELD_FOR_UNVERIFIED_DEVICE",
        "🔒 The sender only shares keys with verified devices.",
        Some(UtdAction::Verify),
    ),
    (
        "SENDER_IDENTITY_PREVIOUSLY_VERIFIED",
        "🔒 The sender's identity changed — this message can't be trusted.",
        None,
    ),
    (
        "UNSIGNED_SENDER_DEVICE",
        "🔒 Can't confirm which device sent this.",
        None,
    ),
    (
        "UNKNOWN_SENDER_DEVICE",
        "🔒 Can't confirm which device sent this.",
        None,
    ),
];

/// `decryptErrorFor`: the table entry for a code; any other or no code reads as the generic line
/// with the code `UNKNOWN_ERROR` when none was given.
pub fn describe_code(code: Option<&str>) -> Utd {
    if let Some(c) = code
        && let Some((code, text, action)) = TABLE.iter().find(|(k, _, _)| *k == c)
    {
        return Utd {
            code: (*code).to_owned(),
            text,
            action: *action,
        };
    }
    Utd {
        code: code.map_or_else(|| UNKNOWN_ERROR.to_owned(), str::to_owned),
        text: texts::COULDNT_DECRYPT,
        action: None,
    }
}

/// The code of an unclassified failure.
pub const UNKNOWN_ERROR: &str = "UNKNOWN_ERROR";

/// Our membership when the event was sent, as the server reports it (`getMembershipAtEvent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MembershipAtEvent {
    /// Not reported.
    Unknown,
    /// `join`.
    Join,
    /// `invite`.
    Invite,
    /// Anything else: `leave`, `ban`, `knock`.
    Other,
}

/// What the server holds as backup, as far as we could find out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerBackup {
    /// There is no backup version.
    None,
    /// There is one.
    Exists,
    /// The check failed (JS: `undefined`).
    Unknown,
}

/// The inputs of the three heuristics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UtdContext {
    /// Membership at the event.
    pub membership: MembershipAtEvent,
    /// The event's `origin_server_ts`, ms.
    pub event_ts_ms: u64,
    /// When this device was created, ms (the Olm account's creation time).
    pub device_created_ms: u64,
    /// The server's backup.
    pub backup: ServerBackup,
    /// Whether backup download is configured on this device.
    pub backup_download_configured: bool,
}

/// `onMegolmDecryptionError` over the Rust SDK's reason. Returns the JS failure code.
pub fn failure_code(reason: &UnableToDecryptReason, ctx: &UtdContext) -> &'static str {
    let missing_key = matches!(
        reason,
        UnableToDecryptReason::MissingMegolmSession { .. } | UnableToDecryptReason::UnknownMegolmMessageIndex
    );
    if missing_key {
        if matches!(ctx.membership, MembershipAtEvent::Other) {
            return "HISTORICAL_MESSAGE_USER_NOT_JOINED";
        }
        if ctx.event_ts_ms <= ctx.device_created_ms {
            match ctx.backup {
                ServerBackup::None => return "HISTORICAL_MESSAGE_NO_KEY_BACKUP",
                _ if !ctx.backup_download_configured => {
                    return "HISTORICAL_MESSAGE_BACKUP_UNCONFIGURED";
                }
                _ => return "HISTORICAL_MESSAGE_WORKING_BACKUP",
            }
        }
    }
    if let UnableToDecryptReason::MissingMegolmSession {
        withheld_code: Some(code),
    } = reason
    {
        // The Rust SDK does let us tell the cases apart; matrix-js-sdk string-matched the one
        // description, which is `m.unverified`.
        return if matches!(code, WithheldCode::Unverified) {
            "MEGOLM_KEY_WITHHELD_FOR_UNVERIFIED_DEVICE"
        } else {
            "MEGOLM_KEY_WITHHELD"
        };
    }
    match reason {
        UnableToDecryptReason::MissingMegolmSession { .. } => "MEGOLM_UNKNOWN_INBOUND_SESSION_ID",
        UnableToDecryptReason::UnknownMegolmMessageIndex => "OLM_UNKNOWN_MESSAGE_INDEX",
        UnableToDecryptReason::SenderIdentityNotTrusted(level) => match level {
            VerificationLevel::VerificationViolation => "SENDER_IDENTITY_PREVIOUSLY_VERIFIED",
            VerificationLevel::None(DeviceLinkProblem::MissingDevice) => "UNKNOWN_SENDER_DEVICE",
            VerificationLevel::UnsignedDevice => "UNSIGNED_SENDER_DEVICE",
            // matrix-js-sdk has no code for these and files them under UNKNOWN_ERROR.
            _ => UNKNOWN_ERROR,
        },
        // `MismatchedIdentityKeys` is deliberately unmapped in matrix-js-sdk too ("no equivalent
        // in legacy"), as is everything that is not about keys.
        _ => UNKNOWN_ERROR,
    }
}

/// `msgtype: "m.bad.encrypted"` content reads as an undecryptable row with the generic line.
pub fn bad_encrypted() -> Utd {
    describe_code(None)
}
