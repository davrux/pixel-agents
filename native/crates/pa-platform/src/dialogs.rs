//! File dialogs through `rfd` on the xdg-desktop-portal (no GTK in the process on Linux), the
//! native dialogs on macOS and Windows. Blocking: call from a worker thread, never from the event
//! loop. Not exercised here (a dialog needs a person), only through the Null implementation.
//!
//! A dialog belongs to the application's window ([`set_dialog_parent`]): the portal is told which
//! window asked, so the chooser comes up as a dialog over it, as the Electron client's did. With
//! no parent it is a top-level window of its own, which a tiling compositor lays out beside the
//! application as if it were another program.

use std::path::PathBuf;
use std::sync::{Arc, RwLock, Weak};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::FileDialog;

/// A window a file dialog can belong to.
pub trait DialogParent: HasWindowHandle + HasDisplayHandle + Send + Sync {}
impl<T: HasWindowHandle + HasDisplayHandle + Send + Sync> DialogParent for T {}

/// The window dialogs are opened over. Weak: a dialog never keeps a closed window alive.
static PARENT: RwLock<Option<Weak<dyn DialogParent>>> = RwLock::new(None);

/// Names the window every later file dialog belongs to (the application's one window, once it
/// exists). A window that is gone again simply stops being a parent.
pub fn set_dialog_parent(window: Arc<dyn DialogParent>) {
    if let Ok(mut p) = PARENT.write() {
        *p = Some(Arc::downgrade(&window));
    }
}

/// The parent, while its window lives.
fn parent() -> Option<Arc<dyn DialogParent>> {
    PARENT.read().ok()?.as_ref()?.upgrade()
}

/// A dialog titled `title`, over the application's window when there is one.
fn dialog(title: &str) -> rfd::FileDialog {
    let d = rfd::FileDialog::new().set_title(title);
    match parent() {
        Some(p) => d.set_parent(&*p),
        None => d,
    }
}

/// `rfd::FileDialog`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemFileDialog;

impl FileDialog for SystemFileDialog {
    fn open(&self, title: &str, filters: &[(&str, &[&str])]) -> Option<PathBuf> {
        let mut d = dialog(title);
        for (name, exts) in filters {
            d = d.add_filter(*name, exts);
        }
        d.pick_file()
    }

    fn save(&self, title: &str, default_name: &str) -> Option<PathBuf> {
        dialog(title).set_file_name(default_name).save_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raw_window_handle::{DisplayHandle, HandleError, WindowHandle};

    /// A window with no handle to give (what a headless test has).
    struct NoWindow;
    impl HasWindowHandle for NoWindow {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }
    impl HasDisplayHandle for NoWindow {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }

    #[test]
    fn the_parent_is_the_named_window_for_as_long_as_it_lives() {
        let w: Arc<dyn DialogParent> = Arc::new(NoWindow);
        set_dialog_parent(w.clone());
        assert!(parent().is_some_and(|p| Arc::ptr_eq(&p, &w)));
        // Building a dialog over a window that has no handle is not an error: no parent.
        let _ = dialog("Choose a file");
        drop(w);
        assert!(parent().is_none(), "a closed window is not kept alive");
        let _ = dialog("Choose a file");
    }
}
