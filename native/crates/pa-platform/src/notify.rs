//! Desktop notifications (SHELL-23, SHELL-24), `notify-rust` on every OS.
//!
//! Contract (shell.md 3.4): title cut to 120 and body to 500 UTF-16 code units, both empty means
//! nothing is shown, `silent` is a flag of the contract, the text passes through untouched
//! otherwise (the body may contain newlines). A click is reported through
//! [`Notifier::take_clicked`] and the owner reveals the window (restore, show, focus).
//!
//! Click routing exists where the platform delivers it: on Linux the notification carries the
//! `default` action and a waiter thread per notification reports it. notify-rust cannot deliver a
//! click on macOS or Windows, so there `take_clicked` is always false (recorded in OPEN.md).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::{Notifier, PlatformError, Result};

/// SHELL-23: title cap, UTF-16 code units.
pub const TITLE_MAX_UNITS: usize = 120;
/// SHELL-23: body cap, UTF-16 code units.
pub const BODY_MAX_UNITS: usize = 500;
/// Notifications whose click we are still waiting for. Beyond this the notification is shown
/// without a waiter (no click routing), so a server that never closes notifications cannot pile up
/// threads.
const MAX_WAITERS: usize = 16;
/// Remembered `tag -> id` pairs; the map is cleared when it grows past this (memory contract).
const MAX_TAGS: usize = 64;

/// `String(x).slice(0, max)` for a Rust string. JavaScript counts UTF-16 units and may cut a
/// surrogate pair in half; a lone surrogate cannot cross into UTF-8, where Electron's platform
/// layer turns it into U+FFFD, so a pair cut in the middle becomes one U+FFFD here.
pub fn slice_utf16(s: &str, max_units: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for c in s.chars() {
        let w = c.len_utf16();
        if used + w <= max_units {
            out.push(c);
            used += w;
        } else {
            if used < max_units {
                out.push('\u{FFFD}');
            }
            break;
        }
    }
    out
}

/// The caps of SHELL-23. `None` when both are empty after capping (nothing is shown).
pub fn clamp_notification(title: &str, body: &str) -> Option<(String, String)> {
    let t = slice_utf16(title, TITLE_MAX_UNITS);
    let b = slice_utf16(body, BODY_MAX_UNITS);
    (!(t.is_empty() && b.is_empty())).then_some((t, b))
}

/// notify-rust on the three desktop OSes.
#[derive(Debug, Default)]
pub struct DesktopNotifier {
    clicked: Arc<AtomicBool>,
    waiters: Arc<AtomicUsize>,
    ids: Mutex<HashMap<String, u32>>,
}

impl DesktopNotifier {
    /// A notifier. Nothing connects until the first notification.
    pub fn new() -> Self {
        Self::default()
    }
}

impl Notifier for DesktopNotifier {
    fn notify_ext(&self, title: &str, body: &str, tag: Option<&str>, silent: bool) -> Result<()> {
        let Some((title, body)) = clamp_notification(title, body) else {
            return Ok(());
        };
        let mut n = notify_rust::Notification::new();
        n.appname(crate::identity::DISPLAY_NAME)
            .summary(&title)
            .body(&body);
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            n.hint(notify_rust::Hint::SuppressSound(silent));
            n.action("default", "default");
            if let Some(id) = tag.and_then(|t| self.ids.lock().ok()?.get(t).copied()) {
                n.id(id);
            }
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            let _ = (silent, tag);
        }
        // Off the caller's runtime: `show` blocks on zbus's own (see `off_runtime`).
        let handle = crate::off_runtime(|| n.show())?
            .map_err(|e| PlatformError::Unavailable(format!("notification: {e}")))?;
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let id = handle.id();
            if let (Some(t), Ok(mut ids)) = (tag, self.ids.lock()) {
                if ids.len() >= MAX_TAGS {
                    ids.clear();
                }
                ids.insert(t.to_owned(), id);
            }
            if self.waiters.fetch_add(1, Ordering::AcqRel) < MAX_WAITERS {
                let (clicked, waiters) = (self.clicked.clone(), self.waiters.clone());
                let spawned =
                    std::thread::Builder::new()
                        .name("pa-notify".into())
                        .spawn(move || {
                            handle.wait_for_action(|action| {
                                if action != "__closed" {
                                    clicked.store(true, Ordering::Release);
                                }
                            });
                            waiters.fetch_sub(1, Ordering::AcqRel);
                        });
                if spawned.is_err() {
                    self.waiters.fetch_sub(1, Ordering::AcqRel);
                }
            } else {
                self.waiters.fetch_sub(1, Ordering::AcqRel);
            }
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            let _ = (handle, &self.waiters, &self.ids, MAX_WAITERS, MAX_TAGS);
        }
        Ok(())
    }

    fn take_clicked(&self) -> bool {
        self.clicked.swap(false, Ordering::AcqRel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn shell_23_truncation_matches_the_typescript() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/platform/notify.json");
        let f: serde_json::Value = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
        let cases = f["cases"].as_array().unwrap();
        assert!(cases.len() >= 19);
        let s = |v: &serde_json::Value| -> String {
            match v {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                _ => String::new(), // undefined / null -> String(x ?? '')
            }
        };
        for (i, c) in cases.iter().enumerate() {
            let got = clamp_notification(&s(&c["title"]), &s(&c["body"]));
            if c["shown"].as_bool().unwrap() {
                let (t, b) = got.unwrap_or_else(|| panic!("case {i} must show"));
                assert_eq!(t, c["outTitle"].as_str().unwrap(), "title {i}");
                assert_eq!(b, c["outBody"].as_str().unwrap(), "body {i}");
            } else {
                assert!(got.is_none(), "case {i} must not show");
            }
        }
    }

    #[test]
    fn shell_23_caps_count_utf16_units() {
        assert_eq!(slice_utf16(&"é".repeat(130), 120).chars().count(), 120);
        // 61 pairs = 122 units; the cap of 120 keeps exactly 60.
        assert_eq!(
            slice_utf16(&"\u{1F600}".repeat(61), 120).chars().count(),
            60
        );
        // A cap landing inside a pair leaves one replacement character.
        let cut = slice_utf16(&format!("{}\u{1F600}", "x".repeat(119)), 120);
        assert_eq!(cut.encode_utf16().count(), 120);
        assert!(cut.ends_with('\u{FFFD}'));
        assert_eq!(clamp_notification("", ""), None);
        assert_eq!(
            clamp_notification("", "b"),
            Some((String::new(), "b".into()))
        );
    }
}
