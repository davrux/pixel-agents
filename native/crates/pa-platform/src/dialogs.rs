//! File dialogs through `rfd` on the xdg-desktop-portal (no GTK in the process on Linux), the
//! native dialogs on macOS and Windows. Blocking: call from a worker thread, never from the event
//! loop. Not exercised here (a dialog needs a person), only through the Null implementation.

use std::path::PathBuf;

use crate::FileDialog;

/// `rfd::FileDialog`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemFileDialog;

impl FileDialog for SystemFileDialog {
    fn open(&self, title: &str, filters: &[(&str, &[&str])]) -> Option<PathBuf> {
        let mut d = rfd::FileDialog::new().set_title(title);
        for (name, exts) in filters {
            d = d.add_filter(*name, exts);
        }
        d.pick_file()
    }

    fn save(&self, title: &str, default_name: &str) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title(title)
            .set_file_name(default_name)
            .save_file()
    }
}
