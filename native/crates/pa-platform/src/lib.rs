//! One trait per operating-system service (wave 1), each with `cfg` modules per OS and a `Null`
//! implementation so the workspace builds and tests headless. Platform-specific code lives only
//! behind these traits (Windows must stay possible).
//!
//! What is real here, and how it was checked, is listed in `native/docs/PLAN.md` and in the
//! package result; the short version:
//!
//! * [`accelerator`], [`paths`], [`instance`], [`external`], [`import`] (with [`import::os_crypt`])
//!   are pure or file based and are tested on every run against fixtures recorded from the
//!   TypeScript original (`native/fixtures/platform`).
//! * The Linux tray, notifications, tray probe and launcher badge are tested against fake D-Bus
//!   services on a private `dbus-daemon`.
//! * Secret store, file dialog, clipboard and global hotkeys talk to the real desktop; only their
//!   failure paths and pure helpers are tested here.
//! * The macOS and Windows modules are compiled in CI only.

pub mod accelerator;
mod badge;
mod clipboard;
mod dialogs;
pub mod dock;
pub mod external;
mod hotkeys;
pub mod import;
pub mod instance;
pub mod memory;
pub mod notify;
pub mod null;
pub mod paths;
pub mod secrets;
pub mod tray;

use std::path::PathBuf;

pub use badge::{DesktopAttention, DesktopBadge};
pub use clipboard::SystemClipboard;
pub use dialogs::{DialogParent, SystemFileDialog, set_dialog_parent};
pub use external::{open_external, validate_external_url};
pub use hotkeys::{GlobalHotkeyBackend, SystemHotkeys};
pub use instance::{InstanceGuard, SingleInstance};
pub use notify::DesktopNotifier;
pub use paths::AppPaths;
pub use secrets::KeyringSecretStore;
pub use tray::{TrayEvent, TrayHost, TrayItem};

/// Platform errors.
#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    /// The service is not available on this system (e.g. no SNI host, no secret service).
    #[error("unavailable: {0}")]
    Unavailable(String),
    /// Refused (e.g. plaintext secret storage, a non-http URL).
    #[error("refused: {0}")]
    Refused(String),
    /// I/O.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Result alias.
pub type Result<T> = std::result::Result<T, PlatformError>;

/// Native app identity (D27, DEV-18).
pub mod identity {
    /// Data directory name. A constant, deliberately not derived from the display name: the
    /// directory holds the bearer token store and the trusted-certificate list, so a path that
    /// follows the app's name would sign every user out the day somebody renames the app.
    pub const DATA_DIR_NAME: &str = "pixel-agents-native";
    /// Application id (Wayland app_id, D-Bus names, Windows AppUserModelID: SHELL-51).
    pub const APP_ID: &str = "org.pixelagents.native";
    /// Name shown to the user (notification `app_name`, tray title).
    pub const DISPLAY_NAME: &str = "Pixel Agents";
    /// Service name of the entries this client keeps in the OS secret store.
    pub const KEYRING_SERVICE: &str = "org.pixelagents.native";
    /// The Electron client's data directory name, read once for import and never written.
    pub const ELECTRON_DATA_DIR_NAME: &str = "pixel-agents";
}

/// Secret storage (keyring). Refuses plaintext backends: there is no file fallback.
pub trait SecretStore: Send + Sync {
    /// Whether the store can hold a secret right now (SHELL-14 `keychainAvailable`).
    fn available(&self) -> bool;
    /// Reads a secret. `Ok(None)` when there is none.
    fn get(&self, key: &str) -> Result<Option<String>>;
    /// Writes a secret.
    fn set(&self, key: &str, value: &str) -> Result<()>;
    /// Deletes a secret (absent is not an error).
    fn delete(&self, key: &str) -> Result<()>;
}

/// The tray icon (ksni on Linux, tray-icon elsewhere).
pub trait Tray: Send {
    /// Whether a tray host is known to be present (SNI probe on Linux). `false` forces
    /// close-to-tray off. `unknown` counts as present: only an outright "absent" has an effect.
    fn host_available(&self) -> bool;
    /// Replaces the menu.
    fn set_menu(&mut self, items: Vec<TrayItem>);
    /// Unread count shown on the icon (icon variant and tooltip, SHELL-21).
    fn set_unread(&mut self, n: u32);
    /// Drains pending events.
    fn events(&mut self) -> Vec<TrayEvent>;
}

/// Desktop notifications (click -> reveal).
pub trait Notifier: Send + Sync {
    /// Shows a notification; `tag` lets a later one replace it.
    fn notify(&self, title: &str, body: &str, tag: Option<&str>) -> Result<()> {
        self.notify_ext(title, body, tag, false)
    }
    /// As [`Notifier::notify`] with the `silent` flag of the contract (SHELL-23).
    fn notify_ext(&self, title: &str, body: &str, tag: Option<&str>, silent: bool) -> Result<()>;
    /// Whether a notification was clicked since the last call.
    fn take_clicked(&self) -> bool;
}

/// Global hotkeys (global-hotkey on X11/macOS/Windows; the GlobalShortcuts portal on Wayland, DEV-15).
pub trait GlobalHotkeys: Send {
    /// Registers; returns an id.
    fn register(&mut self, acc: &accelerator::Accelerator) -> Result<u32>;
    /// Unregisters.
    fn unregister(&mut self, id: u32);
    /// Drains `(id, pressed)` events.
    fn events(&mut self) -> Vec<(u32, bool)>;
}

/// File dialogs (rfd on the xdg portal; never GTK in-process).
pub trait FileDialog: Send + Sync {
    /// Picks a file to open.
    fn open(&self, title: &str, filters: &[(&str, &[&str])]) -> Option<PathBuf>;
    /// Picks a save path.
    fn save(&self, title: &str, default_name: &str) -> Option<PathBuf>;
}

/// Clipboard.
pub trait Clipboard: Send {
    /// Writes text.
    fn set_text(&mut self, s: &str) -> Result<()>;
    /// Reads text.
    fn get_text(&mut self) -> Result<Option<String>>;
    /// What the clipboard holds that is NOT text: a picture (a screenshot, `Copy image` of a
    /// browser) or files copied in a file manager. `None` when it holds neither, which is the
    /// usual answer and has to be a quick one: this is asked on a paste, before the text.
    fn get_attachment(&mut self) -> Result<Option<ClipAttachment>> {
        Ok(None)
    }
}

/// The non-text content of the clipboard ([`Clipboard::get_attachment`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipAttachment {
    /// A picture as straight RGBA, 8 bit per channel, `width * height * 4` bytes.
    Image {
        /// Width, px.
        width: u32,
        /// Height, px.
        height: u32,
        /// The pixels.
        rgba: Vec<u8>,
    },
    /// Copied files, in the order the clipboard lists them.
    Files(Vec<std::path::PathBuf>),
}

/// Dock/taskbar badge.
pub trait Badge: Send {
    /// Sets the count (0 clears).
    fn set_count(&mut self, n: u32);
}

/// Request user attention (flash / bounce).
pub trait Attention: Send {
    /// Requests attention.
    fn request(&mut self);
}

/// The bundle of services handed to the rest of the app.
pub struct Platform {
    /// Secrets.
    pub secrets: Box<dyn SecretStore>,
    /// Tray.
    pub tray: Box<dyn Tray>,
    /// Notifications.
    pub notifier: Box<dyn Notifier>,
    /// Global hotkeys.
    pub hotkeys: Box<dyn GlobalHotkeys>,
    /// File dialogs.
    pub files: Box<dyn FileDialog>,
    /// Clipboard.
    pub clipboard: Box<dyn Clipboard>,
    /// Badge.
    pub badge: Box<dyn Badge>,
    /// Attention.
    pub attention: Box<dyn Attention>,
}

impl Platform {
    /// All Null services (headless, `--smoke`, tests).
    pub fn null() -> Platform {
        use null::*;
        Platform {
            secrets: Box::new(NullSecretStore),
            tray: Box::new(NullTray),
            notifier: Box::new(NullNotifier),
            hotkeys: Box::new(NullHotkeys),
            files: Box::new(NullFileDialog),
            clipboard: Box::new(NullClipboard::default()),
            badge: Box::new(NullBadge),
            attention: Box::new(NullAttention),
        }
    }

    /// The real services for this OS, falling back to Null per service. On macOS and Windows this
    /// must be called on the main thread (the tray icon and the hotkey manager need the event loop
    /// thread); on Linux any thread will do.
    pub fn native() -> Platform {
        use null::*;
        Platform {
            secrets: Box::new(KeyringSecretStore::new()),
            tray: tray::native_tray().unwrap_or_else(|| Box::new(NullTray)),
            notifier: Box::new(DesktopNotifier::new()),
            hotkeys: hotkeys::native_hotkeys().unwrap_or_else(|| Box::new(NullHotkeys)),
            files: Box::new(SystemFileDialog),
            clipboard: SystemClipboard::new().map_or_else(
                |_| Box::new(NullClipboard::default()) as Box<dyn Clipboard>,
                |c| Box::new(c) as Box<dyn Clipboard>,
            ),
            badge: Box::new(DesktopBadge::new()),
            attention: Box::new(DesktopAttention::default()),
        }
    }
}

/// Runs one blocking OS call on a short-lived thread and waits for it.
///
/// Two of the libraries behind these services block on a runtime of their own for every D-Bus call
/// (the Secret Service backend of `keyring`, and `notify-rust` through zbus), and tokio panics when
/// that happens on a thread that already drives a runtime: "Cannot start a runtime from within a
/// runtime". The application calls both from tasks on its I/O runtime, so the call is moved to a
/// thread that has no runtime context. A backend that panics there is an unavailable service, not a
/// dead process.
///
/// On a multi-thread tokio runtime the wait is a `block_in_place`, so the worker hands its other
/// tasks over first: a Secret Service that shows an unlock prompt can take as long as the user
/// does. A current-thread runtime has nobody to hand over to and simply waits.
pub(crate) fn off_runtime<T: Send>(call: impl FnOnce() -> T + Send) -> Result<T> {
    let run = || {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("pa-os-call".into())
                .spawn_scoped(scope, call)
                .map_err(|e| PlatformError::Unavailable(format!("os call thread: {e}")))?
                .join()
                .map_err(|_| PlatformError::Unavailable("the OS service backend panicked".into()))
        })
    };
    match tokio::runtime::Handle::try_current() {
        Ok(h) if h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(run)
        }
        _ => run(),
    }
}

/// A small process-wide tokio runtime for the D-Bus based services (tray, portal hotkeys). One
/// worker thread; created on first use. The application's own I/O runtime is not touched.
#[cfg(target_os = "linux")]
pub(crate) fn runtime() -> &'static tokio::runtime::Runtime {
    use std::sync::OnceLock;
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("pa-platform")
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

/// Runs a future to completion on [`runtime`] from synchronous code. Safe to call from inside
/// another tokio runtime's context (which `Runtime::block_on` is not: it panics), by blocking on a
/// short-lived scoped thread that has no runtime context of its own.
#[cfg(target_os = "linux")]
pub(crate) fn block_on<F>(fut: F) -> F::Output
where
    F: std::future::Future + Send,
    F::Output: Send,
{
    std::thread::scope(|s| {
        s.spawn(|| runtime().block_on(fut))
            .join()
            .unwrap_or_else(|e| std::panic::resume_unwind(e))
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn block_on_works_inside_another_runtimes_context() {
        let outer = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let got = outer.block_on(async { super::block_on(async { 7 }) });
        assert_eq!(got, 7);
        assert_eq!(super::block_on(async { 8 }), 8);
    }
}
