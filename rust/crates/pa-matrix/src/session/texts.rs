//! Every fixed string this crate owns, in one place so the panel crates draw the same words.
//!
//! Quoted exactly from matrix.md (typographic apostrophes and ellipses included). Where the
//! TypeScript speaks of a browser, a tab or a reload, which a desktop app has none of, the native
//! wording says window / restart; every such line is listed in DEV-MXS-02 of OPEN.md.
//!
//! Ported from `native/crates/pa-matrix-session/src/texts.rs`.

/// MATRIX-13: `M_FORBIDDEN`.
pub const WRONG_CREDENTIALS: &str = "Wrong user name or password.";
/// MATRIX-13: `M_LIMIT_EXCEEDED`.
pub const TOO_MANY_ATTEMPTS: &str = "Too many attempts — try again in a moment.";
/// MATRIX-13: `M_UNKNOWN_TOKEN` and soft logout.
pub const SESSION_EXPIRED: &str = "Your Matrix session expired — sign in again.";
/// MATRIX-13: the last resort.
pub const SOMETHING_WENT_WRONG: &str = "Something went wrong talking to the homeserver.";
/// DEV-MXS-01: a refused request outside login that carries no text of its own.
pub const NOT_ALLOWED: &str = "The homeserver didn't allow that.";

/// MATRIX-13: network failure, with the host as the surface derives it.
pub fn network_unreachable(host: &str) -> String {
    format!(
        "Could not reach `{host}`. Check the address — the homeserver may also be refusing requests from this app (CORS)."
    )
}

/// MATRIX-08.
pub const BAD_ADDRESS: &str = "That doesn't look like a server address.";
/// MATRIX-08 (native wording: the TypeScript says "this page is served over a secure connection").
pub const HTTPS_REQUIRED: &str = "HTTPS is required for a homeserver address.";
/// MATRIX-10.
pub const SSO_ONLY: &str = "This homeserver requires single sign-on, which this client does not support yet.";
/// MATRIX-10: the button.
pub const SSO_ONLY_BUTTON: &str = "Try a different homeserver";
/// MATRIX-09: the hint under the field.
pub fn signing_in_to(origin: &str) -> String {
    format!("Signing in to {origin}")
}

/// MATRIX-18 (native wording: window, restart).
pub const LOCKED_OUT: &str =
    "Matrix is already open in another window of this app. Close the other window and restart this one.";
/// MATRIX-19 (native wording).
pub const WIPE_PENDING: &str = "Sign-out did not finish on this device. Restart with other windows of this app closed.";
/// MATRIX-19: the button.
pub const START_FRESH: &str = "Start fresh";
/// MATRIX-19: the hint.
pub const START_FRESH_HINT: &str =
    "Start fresh — this device gets new encryption keys. Old messages need your recovery key or an exported key file.";
/// MATRIX-20 (native wording).
pub const MEMORY_ONLY_WARNING: &str =
    "Encryption keys can't be saved on this device — you'll be asked to unlock again after a restart.";
/// MATRIX-16: the sticky banner (native wording).
pub const WIPE_FAILED_BANNER: &str =
    "Some encryption data could not be deleted from this device. Close other windows of this app and restart.";
/// MATRIX-16: the confirmation.
pub const SIGN_OUT_CONFIRM: &str = "Sign out of Matrix? This deletes this device's encryption keys from this computer. Without a recovery key or an exported key file you will not be able to read old encrypted messages here again.";
/// MATRIX-16: the strip button title.
pub const SIGN_OUT_TITLE: &str = "Sign out — invalidates this session on the homeserver";
/// MATRIX-16: status after the wipe.
pub const SIGNED_OUT: &str = "Signed out";

/// MATRIX-22: connection labels.
pub const CONNECTING: &str = "Connecting…";
/// MATRIX-22.
pub const SYNCING: &str = "Syncing…";
/// MATRIX-22.
pub const CONNECTED: &str = "Connected";
/// MATRIX-22.
pub const RECONNECTING: &str = "Reconnecting…";
/// MATRIX-22.
pub const OFFLINE: &str = "Offline";
/// MATRIX-22: the boot phase label.
pub const STARTING_ENCRYPTION: &str = "Starting encryption…";
/// MATRIX-22.
pub const RETRY_NOW: &str = "Retry now";

/// MATRIX-34 and MATRIX-23: the composer / room notice for the `unavailable` state (native wording).
pub const ENCRYPTION_UNAVAILABLE_NOTICE: &str = "Encryption isn't available in this session.";
/// MATRIX-34: the composer replacement (native wording).
pub const ENCRYPTION_UNAVAILABLE_COMPOSER: &str = "Encryption isn't available in this session — restart to try again.";
/// MATRIX-34: refusing a pasted or dropped file.
pub const SENDING_UNAVAILABLE: &str = "Sending isn't available in this session.";
/// MATRIX-26: thrown when there is no crypto machine.
pub const ENCRYPTION_NOT_AVAILABLE_ERROR: &str = "Encryption is not available in this session.";
/// MATRIX-34: priority 1.
pub const ROOM_NOW_ENCRYPTED: &str = "This room is now end-to-end encrypted.";
/// MATRIX-34: priority 2.
pub const UNLOCK_TO_READ_OLDER: &str = "Unlock encryption to read older messages.";
/// MATRIX-34: the lock's titles.
pub const E2EE_TITLE_WARN: &str = "End-to-end encrypted — this device can't read it yet";
/// MATRIX-34.
pub const E2EE_TITLE: &str = "End-to-end encrypted";

/// MATRIX-24.
pub const WRONG_KEY: &str = "That recovery key or phrase didn't work.";
/// MATRIX-24.
pub const KEY_NOT_A_PHRASE: &str = "This account uses a recovery key, not a phrase.";
/// MATRIX-24.
pub const UNLOCK_ERROR: &str = "Couldn't check that key — try again.";
/// MATRIX-24: the ready line.
pub const RECOVERY_READY: &str = "Recovery is set up and this device is unlocked.";
/// MATRIX-25: field labels.
pub const LABEL_KEY_OR_PHRASE: &str = "Recovery key or phrase";
/// MATRIX-25.
pub const LABEL_KEY: &str = "Recovery key";
/// MATRIX-26: when never set up.
pub const NEVER_SET_UP: &str = "Your account has no encryption recovery. Without it, signing in on a new device can't read your encrypted history.";
/// MATRIX-26: the UIA password prompt.
pub const CONFIRM_PASSWORD: &str = "Confirm your password to set up recovery.";
/// MATRIX-26: the warning beside the revealed key.
pub const SAVE_KEY_WARNING: &str = "Save this now. It is the only way back into your encrypted history.";
/// MATRIX-26: toast when 4S already existed.
pub const ALREADY_SET_UP: &str = "Recovery is already set up on this account — unlock it below.";
/// MATRIX-26 / §6.2: could not check.
pub const COULDNT_CHECK_RECOVERY: &str = "Couldn't check your recovery status.";

/// MATRIX-28.
pub const ENTER_PASSPHRASE: &str = "Enter a passphrase.";
/// MATRIX-28.
pub const PASSPHRASE_TOO_SHORT: &str = "Passphrase must be at least 8 characters.";
/// MATRIX-28.
pub const PASSPHRASES_DIFFER: &str = "Passphrases don't match.";
/// MATRIX-28.
pub const EXPORTED: &str = "Exported room keys.";
/// MATRIX-28: the warning line.
pub const EXPORT_WARNING: &str = "Anyone with this file and its passphrase can read your encrypted messages.";
/// MATRIX-29.
pub const KEY_FILE_TOO_LARGE: &str = "That file is too large to be a key export.";
/// MATRIX-29.
pub const CHOOSE_KEY_FILE: &str = "Choose a key file first.";
/// MATRIX-29.
pub const BAD_KEY_PASSPHRASE: &str = "That passphrase didn't open the file.";
/// MATRIX-29.
pub const NOT_A_KEY_FILE: &str = "That doesn't look like an Element room-key export.";
/// MATRIX-29.
pub const KEY_FILE_DAMAGED: &str = "That file is damaged.";
/// MATRIX-29.
pub const NO_KEYS_IN_FILE: &str = "The file contained no keys.";
/// MATRIX-29: appended to a successful import.
pub const OLDER_READABLE: &str = " Older messages should now be readable.";
/// MATRIX-29: the hint.
pub const IMPORT_HINT: &str = "Use the file Element exports with Settings → Encryption → Export room keys.";
/// MATRIX-31: toast and persistent line.
pub const VERIFICATION_REQUESTED: &str = "Another device asked to verify. This client can't do emoji verification yet — unlock with your recovery key instead.";
/// MATRIX-30.
pub const ONLY_DEVICE: &str = "This is the only device on your account.";
/// MATRIX-32.
pub const DECRYPTING: &str = "🔒 Decrypting…";
/// MATRIX-32: fallback.
pub const COULDNT_DECRYPT: &str = "🔒 Couldn't decrypt this message.";
/// DEV-MXS-01: an answer that is not a Matrix homeserver's.
pub const NOT_MATRIX: &str = "That address answered, but not like a Matrix homeserver.";
