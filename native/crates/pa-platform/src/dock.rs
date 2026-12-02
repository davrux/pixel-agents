//! macOS Dock activation (SHELL-09). winit 0.30 has no "reopen" event, so a Dock click on an
//! app whose window the shell hid (DEV-SHELL-1) reached nobody. AppKit reports it as
//! `applicationShouldHandleReopen:hasVisibleWindows:` on the application delegate; on macOS
//! [`install`] adds that method to winit's delegate class, and the method only records the
//! request ([`request`]) and wakes the loop. The loop consumes it with [`take`] and runs
//! `Shell::on_activate` (the same reveal a tray click or a second launch gives).
//!
//! The request channel is plain atomics, so it is testable on every platform; only [`install`]
//! is macOS-specific (never run: docs/MACOS-CHECKLIST.md).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

static REQUESTED: AtomicBool = AtomicBool::new(false);
static WAKER: OnceLock<Arc<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Registers what wakes the event loop (the mailbox waker). First registration wins.
pub fn set_waker(w: Arc<dyn Fn() + Send + Sync>) {
    let _ = WAKER.set(w);
}

/// Records a Dock activation and wakes the loop.
pub fn request() {
    REQUESTED.store(true, Ordering::SeqCst);
    if let Some(w) = WAKER.get() {
        w();
    }
}

/// Whether a Dock activation arrived since the last call (consumes it).
pub fn take() -> bool {
    REQUESTED.swap(false, Ordering::SeqCst)
}

/// Hooks the Dock click into the running application delegate. A no-op off macOS.
#[cfg(not(target_os = "macos"))]
pub fn install() {}

#[cfg(target_os = "macos")]
pub use mac::install;

// The Objective-C runtime is a C API: adding a method to a class cannot be said without unsafe.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod mac {
    use objc2::ffi::class_addMethod;
    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
    use objc2::{msg_send, sel};

    /// `applicationShouldHandleReopen:hasVisibleWindows:` as AppKit calls it.
    unsafe extern "C-unwind" fn should_handle_reopen(
        _this: *mut AnyObject,
        _cmd: Sel,
        _app: *mut AnyObject,
        _has_visible: Bool,
    ) -> Bool {
        super::request();
        // YES keeps AppKit's own default (unhide, deminiaturise) on top of ours.
        Bool::YES
    }

    /// Adds the reopen method to the delegate's class. Call once the delegate exists
    /// (`resumed`, i.e. after `applicationDidFinishLaunching`); idempotent.
    pub fn install() {
        static DONE: std::sync::Once = std::sync::Once::new();
        DONE.call_once(|| {
            let Some(app_cls) = AnyClass::get(c"NSApplication") else {
                return;
            };
            // SAFETY: plain Objective-C messages with the documented signatures; the delegate
            // object outlives this call and its class is only read.
            unsafe {
                let app: *mut AnyObject = msg_send![app_cls, sharedApplication];
                if app.is_null() {
                    return;
                }
                let delegate: *mut AnyObject = msg_send![app, delegate];
                if delegate.is_null() {
                    tracing::warn!("dock activation: no application delegate yet");
                    return;
                }
                let cls = (*delegate).class() as *const AnyClass as *mut AnyClass;
                let imp: Imp = std::mem::transmute::<
                    unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, Bool) -> Bool,
                    Imp,
                >(should_handle_reopen);
                let added = class_addMethod(
                    cls,
                    sel!(applicationShouldHandleReopen:hasVisibleWindows:),
                    imp,
                    c"c@:@c".as_ptr(),
                );
                if !added.as_bool() {
                    tracing::warn!("dock activation: the delegate already answers reopen");
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_consumed_once_and_wakes_the_loop() {
        let woke = Arc::new(AtomicBool::new(false));
        let w = Arc::clone(&woke);
        set_waker(Arc::new(move || w.store(true, Ordering::SeqCst)));
        assert!(!take());
        request();
        assert!(woke.load(Ordering::SeqCst));
        assert!(take());
        assert!(!take());
    }
}
