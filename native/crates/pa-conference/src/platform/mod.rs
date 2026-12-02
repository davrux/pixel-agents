//! What differs by operating system, behind one trait (ARCHITECTURE.md: platform code lives in
//! cfg-gated modules behind a trait). The shared modules ask [`current`]; they never test
//! `target_os` or the session environment themselves.
//!
//! Only the facts the conference needs: how a refused permission is explained to the person in
//! front of the screen, and whether sharing a screen goes through the OS's own picker.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod other;
#[cfg(target_os = "windows")]
mod windows;

/// The conference's view of the operating system.
pub trait Platform: Send + Sync {
    /// How to get a refused camera / microphone / screen permission back, worded for this OS
    /// (the browser wording of the original has no referent here, D-3).
    fn permission_hint(&self) -> &'static str;

    /// Whether the OS asks the person what to share itself (the Wayland portal, macOS's system
    /// picker). Then the capturer takes no source and the app offers one stand-in entry; otherwise
    /// the capturer lists screens and windows.
    fn screen_picker_is_os(&self) -> bool;
}

/// The platform this build runs on.
pub fn current() -> &'static dyn Platform {
    #[cfg(target_os = "linux")]
    {
        &linux::Linux
    }
    #[cfg(target_os = "macos")]
    {
        &macos::MacOs
    }
    #[cfg(target_os = "windows")]
    {
        &windows::Windows
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        &other::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hint_is_a_sentence_and_names_no_browser() {
        let h = current().permission_hint();
        assert!(h.ends_with('.') && !h.is_empty());
        assert!(!h.to_lowercase().contains("browser"), "{h}");
    }
}
