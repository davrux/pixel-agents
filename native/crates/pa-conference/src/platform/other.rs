//! Any other target: no OS picker, a generic hint.

use super::Platform;

pub(super) struct Other;

impl Platform for Other {
    fn permission_hint(&self) -> &'static str {
        "Check that your system lets this app use it."
    }

    fn screen_picker_is_os(&self) -> bool {
        false
    }
}
