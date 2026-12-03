//! macOS: ScreenCaptureKit's system picker chooses what is shared; camera, microphone and screen
//! recording are consent prompts of the OS (TCC).

use super::Platform;

pub(super) struct MacOs;

impl Platform for MacOs {
    fn permission_hint(&self) -> &'static str {
        "Allow it in System Settings, under Privacy & Security."
    }

    fn screen_picker_is_os(&self) -> bool {
        true
    }
}
