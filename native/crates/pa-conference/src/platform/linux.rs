//! Linux: the Wayland portal is the OS's picker, X11 enumerates.

use super::Platform;

pub(super) struct Linux;

/// Whether the session is Wayland (the portal picks), from the environment the compositor sets.
fn wayland(var: Option<std::ffi::OsString>) -> bool {
    var.is_some_and(|v| !v.is_empty())
}

impl Platform for Linux {
    fn permission_hint(&self) -> &'static str {
        "Check that your system lets this app use it."
    }

    fn screen_picker_is_os(&self) -> bool {
        wayland(std::env::var_os("WAYLAND_DISPLAY"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_is_a_non_empty_display_variable() {
        assert!(wayland(Some("wayland-0".into())));
        assert!(!wayland(Some("".into())));
        assert!(!wayland(None));
    }
}
