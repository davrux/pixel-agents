//! The window a system file dialog belongs to (desktop only; native/ 9a3bf0bc).
//!
//! A dialog opened with no parent is a top-level window of its own, which a tiling compositor lays
//! out beside the application as if it were another program. Named as a dialog OF our window, the
//! xdg-desktop-portal (and macOS/Windows) put it over it instead. [`DialogParentPlugin`] keeps the
//! primary window's handles here while that window exists; [`parent`] hands them to `rfd`'s
//! `set_parent` from any thread.
//!
//! What is kept is the raw handles and nothing else: `rfd` only copies them out (`as_raw()`), and
//! on Linux the portal turns them into an `x11:<xid>` window identifier. A window that is gone is
//! not kept alive by a dialog — the handles are cleared with it, and a dialog then has no parent.
//! (The client runs through XWayland, `x11` only, so the X11 identifier is the one that applies;
//! a Wayland surface would additionally need rfd's `wayland` export, which rfd 0.15 lacks.)

use std::sync::RwLock;

use bevy::prelude::*;
use bevy::window::{PrimaryWindow, RawHandleWrapper};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, WindowHandle,
};

/// A window's raw handles, copied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DialogParent {
    window: RawWindowHandle,
    display: RawDisplayHandle,
}

// SAFETY: the handles are plain identifiers (an XID, an HWND, an NSView pointer) that this type
// never dereferences; it only gives them back to `rfd`, which passes them to the platform's dialog
// API. This is the same reasoning as Bevy's own `RawHandleWrapper` (Send + Sync).
unsafe impl Send for DialogParent {}
// SAFETY: as above.
unsafe impl Sync for DialogParent {}

impl HasWindowHandle for DialogParent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: the handle was the live primary window's when it was copied, and it is cleared
        // when that window goes ([`track`]); a dialog that races a closing window gets a stale XID
        // at worst, which the portal answers by opening the dialog without a parent.
        Ok(unsafe { WindowHandle::borrow_raw(self.window) })
    }
}

impl HasDisplayHandle for DialogParent {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: as for the window handle.
        Ok(unsafe { DisplayHandle::borrow_raw(self.display) })
    }
}

static PARENT: RwLock<Option<DialogParent>> = RwLock::new(None);

/// The window file dialogs open over, while it exists.
pub fn parent() -> Option<DialogParent> {
    *PARENT.read().ok()?
}

fn set(p: Option<DialogParent>) {
    if let Ok(mut g) = PARENT.write()
        && *g != p
    {
        *g = p;
    }
}

/// Keeps [`parent`] in step with the primary window.
pub struct DialogParentPlugin;

impl Plugin for DialogParentPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Last, track);
    }
}

fn track(windows: Query<&RawHandleWrapper, With<PrimaryWindow>>, mut had: Local<Option<DialogParent>>) {
    let now = windows.single().ok().map(|h| DialogParent {
        window: h.get_window_handle(),
        display: h.get_display_handle(),
    });
    if *had != now {
        *had = now;
        set(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parent_is_the_window_while_it_exists() {
        let w = DialogParent {
            window: RawWindowHandle::Xlib(raw_window_handle::XlibWindowHandle::new(42)),
            display: RawDisplayHandle::Xlib(raw_window_handle::XlibDisplayHandle::new(None, 0)),
        };
        set(Some(w));
        let p = parent().expect("a parent");
        assert_eq!(p, w);
        assert!(p.window_handle().is_ok() && p.display_handle().is_ok());
        set(None);
        assert!(parent().is_none(), "a closed window is no parent");
    }
}
