//! Boot and session chrome (wave 4): font readiness, boot routing (saved server URL, saved token),
//! the connection screen, the sign-in overlay (sign in, register, TOTP, provider pairing), the
//! change-server detour, re-auth, sign-out, status and join-failure strings, curtains, the
//! version-gate chip, the undecodable-state report and the loading overlay.
//!
//! [`BootController`] is a pure state machine: events in, intents out; pa-app performs them
//! (network through pa-net, the token through pa-platform's secret store). The views draw a
//! [`BootController`] and return [`Action`]s, which pa-app hands back as [`Event::Action`].
//!
//! Feature IDs: UI-01 .. UI-14, UI-16 .. UI-22, UI-89, HTTP-03, HTTP-04, HTTP-16 .. HTTP-18,
//! SCENE-66, SHELL-53.

mod controller;
mod gate;
mod loading;
mod screen;
pub mod strings;
pub mod views;

pub use controller::{
    Action, BootController, ConnectionState, Drafts, Event, Field, FocusRequest, Intent, PairEnd,
    Screen, SignInMode, SignInState, TokenStoreError,
};
pub use gate::{UpdateEvent, UpdateRequest, VersionChip};
pub use loading::{LoadingEvent, LoadingProgress};
pub use strings::join_failure_text;

use pa_platform::SecretStore;

/// UI-02, HTTP-03, SHELL-53 (B1, B2): the boot input from what was saved. The server is what the
/// config file holds (an unreadable value is `None`); the token is read from the secret store,
/// where a failure or an empty value counts as absent.
pub fn start_event(saved_server: Option<String>, secrets: &dyn SecretStore) -> Event {
    Event::Start {
        server: saved_server.filter(|s| !s.is_empty()),
        has_token: load_token(secrets).is_some(),
    }
}

/// The saved bearer, if any: unreadable, unavailable and empty all count as absent.
pub fn load_token(secrets: &dyn SecretStore) -> Option<String> {
    pa_platform::secrets::token::read(secrets)
}

/// UI-10: hands the bearer to the secret store. A failure is classified the way the screen
/// words it: the exchange already succeeded, so the only way storing fails is a missing keyring,
/// which the store says itself; if it claims to be available the failure is the generic one.
pub fn store_token(secrets: &dyn SecretStore, token: &str) -> Result<(), TokenStoreError> {
    match pa_platform::secrets::token::write(secrets, token) {
        Ok(()) => Ok(()),
        Err(_) if !secrets.available() => Err(TokenStoreError::NoKeychain),
        Err(_) => Err(TokenStoreError::Other),
    }
}

/// UI-12 / UI-13: clears the stored bearer; absent is fine, a failure is ignored (the screen
/// shows sign-in regardless).
pub fn clear_token(secrets: &dyn SecretStore) {
    let _ = pa_platform::secrets::token::clear(secrets);
}

/// UI-01: boot order step one. The pixel font is bundled, so "loading" it cannot fail the way
/// `document.fonts.load` could (which the TS swallowed); this installs it and the house style
/// before any screen draws. Idempotent.
pub fn install_chrome(ctx: &egui::Context) {
    pa_kit::install_fonts(ctx, pa_kit::FS_PIXEL_SANS);
    pa_kit::install_style(ctx);
}
