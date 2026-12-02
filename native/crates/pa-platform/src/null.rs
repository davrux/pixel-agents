//! Null implementations: do nothing, report unavailable. Used headless and in tests.

use std::path::PathBuf;

use crate::accelerator::Accelerator;
use crate::tray::{TrayEvent, TrayItem};
use crate::{
    Attention, Badge, Clipboard, FileDialog, GlobalHotkeys, Notifier, PlatformError, Result,
    SecretStore, Tray,
};

/// Stores nothing; reads nothing.
#[derive(Debug, Default)]
pub struct NullSecretStore;
impl SecretStore for NullSecretStore {
    fn available(&self) -> bool {
        false
    }
    fn get(&self, _key: &str) -> Result<Option<String>> {
        Ok(None)
    }
    fn set(&self, _key: &str, _value: &str) -> Result<()> {
        Err(PlatformError::Unavailable("no secret store".into()))
    }
    fn delete(&self, _key: &str) -> Result<()> {
        Ok(())
    }
}

/// No tray host.
#[derive(Debug, Default)]
pub struct NullTray;
impl Tray for NullTray {
    fn host_available(&self) -> bool {
        false
    }
    fn set_menu(&mut self, _items: Vec<TrayItem>) {}
    fn set_unread(&mut self, _n: u32) {}
    fn events(&mut self) -> Vec<TrayEvent> {
        Vec::new()
    }
}

/// Drops notifications.
#[derive(Debug, Default)]
pub struct NullNotifier;
impl Notifier for NullNotifier {
    fn notify_ext(&self, _t: &str, _b: &str, _tag: Option<&str>, _silent: bool) -> Result<()> {
        Ok(())
    }
    fn take_clicked(&self) -> bool {
        false
    }
}

/// No global hotkeys.
#[derive(Debug, Default)]
pub struct NullHotkeys;
impl GlobalHotkeys for NullHotkeys {
    fn register(&mut self, _acc: &Accelerator) -> Result<u32> {
        Err(PlatformError::Unavailable("no global hotkeys".into()))
    }
    fn unregister(&mut self, _id: u32) {}
    fn events(&mut self) -> Vec<(u32, bool)> {
        Vec::new()
    }
}

/// Never picks a file.
#[derive(Debug, Default)]
pub struct NullFileDialog;
impl FileDialog for NullFileDialog {
    fn open(&self, _t: &str, _f: &[(&str, &[&str])]) -> Option<PathBuf> {
        None
    }
    fn save(&self, _t: &str, _n: &str) -> Option<PathBuf> {
        None
    }
}

/// In-memory clipboard.
#[derive(Debug, Default)]
pub struct NullClipboard(Option<String>, Option<crate::ClipAttachment>);
impl NullClipboard {
    /// A clipboard that holds `attachment` (a test's stand-in for a copied picture or file).
    pub fn holding(attachment: crate::ClipAttachment) -> Self {
        Self(None, Some(attachment))
    }
}
impl Clipboard for NullClipboard {
    fn set_text(&mut self, s: &str) -> Result<()> {
        self.0 = Some(s.to_owned());
        Ok(())
    }
    fn get_text(&mut self) -> Result<Option<String>> {
        Ok(self.0.clone())
    }
    fn get_attachment(&mut self) -> Result<Option<crate::ClipAttachment>> {
        Ok(self.1.clone())
    }
}

/// No badge.
#[derive(Debug, Default)]
pub struct NullBadge;
impl Badge for NullBadge {
    fn set_count(&mut self, _n: u32) {}
}

/// No attention.
#[derive(Debug, Default)]
pub struct NullAttention;
impl Attention for NullAttention {
    fn request(&mut self) {}
}
