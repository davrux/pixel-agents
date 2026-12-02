//! Dock/launcher badge and attention (SHELL-21's `app.badgeCount`, SHELL-54's neighbour).
//!
//! * Linux: the Unity LauncherEntry signal (`com.canonical.Unity.LauncherEntry.Update`), which
//!   Plasma's task manager and Unity-style docks listen for. Where nothing listens it is inert,
//!   exactly like the Electron client's `app.badgeCount` (tray.ts comment).
//! * macOS and Windows: **not implemented** (a dock badge needs `NSApp.dockTile`, the Windows
//!   overlay icon needs the taskbar COM interface; neither can be written or checked from here).
//!   `set_count` records the value and does nothing else; see OPEN.md.
//!
//! Attention (flash the taskbar, bounce the dock) is a window operation, so the window owner
//! registers the closure that does it ([`DesktopAttention::set_handler`], wired in pa-app to
//! winit's `request_user_attention`).

use crate::{Attention, Badge};

/// Application URI the launcher entry is published under. Only Linux publishes one.
#[cfg(any(target_os = "linux", test))]
pub fn launcher_uri() -> String {
    format!("application://{}.desktop", crate::identity::APP_ID)
}

/// The badge of this OS.
#[derive(Default)]
pub struct DesktopBadge {
    count: u32,
    #[cfg(target_os = "linux")]
    conn: Option<zbus::blocking::Connection>,
}

impl DesktopBadge {
    /// A badge; connects lazily.
    pub fn new() -> Self {
        Self::default()
    }

    /// The last count set.
    pub fn count(&self) -> u32 {
        self.count
    }
}

impl Badge for DesktopBadge {
    fn set_count(&mut self, n: u32) {
        self.count = n;
        #[cfg(target_os = "linux")]
        {
            use std::collections::HashMap;
            use zbus::zvariant::Value;
            if self.conn.is_none() {
                self.conn = zbus::blocking::Connection::session().ok();
            }
            if let Some(c) = &self.conn {
                let mut props: HashMap<&str, Value<'_>> = HashMap::new();
                props.insert("count", Value::I64(i64::from(n)));
                props.insert("count-visible", Value::Bool(n > 0));
                let _ = c.emit_signal(
                    None::<&str>,
                    "/com/canonical/unity/launcherentry/1",
                    "com.canonical.Unity.LauncherEntry",
                    "Update",
                    &(launcher_uri(), props),
                );
            }
        }
    }
}

/// Requests user attention through a handler the window owner provides.
#[derive(Default)]
pub struct DesktopAttention {
    handler: Option<Box<dyn Fn() + Send>>,
}

impl DesktopAttention {
    /// Sets what [`Attention::request`] does (flash / bounce the window).
    pub fn set_handler(&mut self, f: impl Fn() + Send + 'static) {
        self.handler = Some(Box::new(f));
    }
}

impl Attention for DesktopAttention {
    fn request(&mut self) {
        if let Some(h) = &self.handler {
            h();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn attention_calls_the_registered_handler_and_is_inert_without() {
        let mut a = DesktopAttention::default();
        a.request();
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        a.set_handler(move || {
            n2.fetch_add(1, Ordering::SeqCst);
        });
        a.request();
        a.request();
        assert_eq!(n.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn launcher_uri_names_the_desktop_file_of_the_app_id() {
        assert_eq!(
            launcher_uri(),
            "application://org.pixelagents.native.desktop"
        );
    }
}
