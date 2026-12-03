//! Windows: the capturer lists screens and windows itself.

use super::Platform;

pub(super) struct Windows;

impl Platform for Windows {
    fn permission_hint(&self) -> &'static str {
        "Allow it in Settings, under Privacy."
    }

    fn screen_picker_is_os(&self) -> bool {
        false
    }
}
