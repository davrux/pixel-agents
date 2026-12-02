//! Mumble voice (UI-77, MUMBLE-*), hosted by the application: see `real.rs`. Without the `voice`
//! feature the same entry points exist and do nothing, so the rest of the application never
//! branches on the feature.

#[cfg(feature = "voice")]
mod real;
#[cfg(feature = "voice")]
pub use real::*;

#[cfg(not(feature = "voice"))]
mod stub;
#[cfg(not(feature = "voice"))]
pub use stub::*;

/// What a voice hotkey asks for, however it arrived (the OS, or the in-window fallback while the
/// window has focus: MUMBLE-47).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    /// Toggle the microphone.
    Mic,
    /// Toggle deafen.
    Deafen,
}
