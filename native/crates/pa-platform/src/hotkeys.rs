//! Global hotkeys (MUMBLE-47, DEV-15): `global-hotkey` on X11, macOS and Windows, the XDG
//! GlobalShortcuts portal on Wayland (where an application may not grab keys itself: the
//! accelerator becomes the *suggested* trigger and the user confirms or changes it in the
//! desktop's own dialog).
//!
//! The grammar is [`crate::accelerator`]; both backends only ever see a parsed, valid
//! [`Accelerator`]. Without any backend the Null implementation answers `Unavailable` and the
//! application keeps its in-window fallback.

use std::collections::HashMap;
use std::str::FromStr;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::accelerator::Accelerator;
use crate::{GlobalHotkeys, PlatformError, Result};

/// Which mechanism grabs keys on this session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalHotkeyBackend {
    /// `global-hotkey`: X11 key grabs, macOS event taps, Windows `RegisterHotKey`.
    GlobalHotkey,
    /// The GlobalShortcuts portal (Wayland sessions).
    Portal,
}

impl GlobalHotkeyBackend {
    /// Chooses from the session environment: a Wayland session uses the portal, because X11 grabs
    /// through XWayland only see keys while an X11 window has focus.
    pub fn detect(env: &dyn Fn(&str) -> Option<String>) -> GlobalHotkeyBackend {
        let wayland = env("XDG_SESSION_TYPE").is_some_and(|t| t.eq_ignore_ascii_case("wayland"))
            || env("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty());
        if cfg!(target_os = "linux") && wayland {
            GlobalHotkeyBackend::Portal
        } else {
            GlobalHotkeyBackend::GlobalHotkey
        }
    }
}

/// The `keyboard-types` code name of a grammar key (`A` is `KeyA`, `5` is `Digit5`, `Up` is
/// `ArrowUp`).
pub fn code_name(key: &str) -> String {
    match key {
        "Up" | "Down" | "Left" | "Right" => format!("Arrow{key}"),
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_uppercase() => format!("Key{k}"),
        k if k.len() == 1 => format!("Digit{k}"),
        k => k.to_owned(), // F1..F24, Space, Home, End, PageUp, PageDown, Insert, Delete
    }
}

fn to_hotkey(acc: &Accelerator) -> Result<HotKey> {
    let mut mods = Modifiers::empty();
    for m in &acc.modifiers {
        mods |= match m.as_str() {
            "Ctrl" => Modifiers::CONTROL,
            "Alt" => Modifiers::ALT,
            "Shift" => Modifiers::SHIFT,
            _ => Modifiers::META,
        };
    }
    let code = Code::from_str(&code_name(&acc.key))
        .map_err(|_| PlatformError::Refused(format!("key {}", acc.key)))?;
    Ok(HotKey::new((!mods.is_empty()).then_some(mods), code))
}

/// `global-hotkey`.
pub struct SystemHotkeys {
    manager: GlobalHotKeyManager,
    keys: HashMap<u32, HotKey>,
}

impl SystemHotkeys {
    /// Creates the manager; fails without a display server that allows grabs. On macOS and
    /// Windows call it on the main thread.
    pub fn new() -> Result<Self> {
        let manager = GlobalHotKeyManager::new()
            .map_err(|e| PlatformError::Unavailable(format!("hotkeys: {e}")))?;
        Ok(Self {
            manager,
            keys: HashMap::new(),
        })
    }
}

impl GlobalHotkeys for SystemHotkeys {
    fn register(&mut self, acc: &Accelerator) -> Result<u32> {
        let hk = to_hotkey(acc)?;
        self.manager.register(hk).map_err(|e| {
            PlatformError::Unavailable(format!("hotkey {}: {e}", crate::accelerator::format(acc)))
        })?;
        let id = hk.id();
        self.keys.insert(id, hk);
        Ok(id)
    }
    fn unregister(&mut self, id: u32) {
        if let Some(hk) = self.keys.remove(&id) {
            let _ = self.manager.unregister(hk);
        }
    }
    fn events(&mut self) -> Vec<(u32, bool)> {
        let mut out = Vec::new();
        while let Ok(e) = GlobalHotKeyEvent::receiver().try_recv() {
            if self.keys.contains_key(&e.id()) {
                out.push((e.id(), e.state() == HotKeyState::Pressed));
            }
        }
        out
    }
}

pub(crate) fn native_hotkeys() -> Option<Box<dyn GlobalHotkeys>> {
    let env = |k: &str| std::env::var(k).ok();
    #[cfg(target_os = "linux")]
    if GlobalHotkeyBackend::detect(&env) == GlobalHotkeyBackend::Portal {
        return portal::PortalHotkeys::new()
            .ok()
            .map(|p| Box::new(p) as Box<dyn GlobalHotkeys>);
    }
    let _ = env;
    SystemHotkeys::new()
        .ok()
        .map(|h| Box::new(h) as Box<dyn GlobalHotkeys>)
}

#[cfg(target_os = "linux")]
mod portal {
    //! The GlobalShortcuts portal (`ashpd`). **Not exercised against a real portal here**: there
    //! is none on the headless build machine. The id mapping and the trigger spelling are tested
    //! on their own.
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use ashpd::desktop::Session;
    use ashpd::desktop::global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut};
    use futures_util::StreamExt;

    use crate::accelerator::Accelerator;
    use crate::{GlobalHotkeys, PlatformError, Result, runtime};

    const PREFIX: &str = "pa-hotkey-";
    const TIMEOUT: Duration = Duration::from_secs(10);
    /// Undelivered events are bounded.
    const MAX_EVENTS: usize = 64;

    pub(super) struct PortalHotkeys {
        portal: Arc<GlobalShortcuts>,
        session: Session<GlobalShortcuts>,
        next: u32,
        live: Arc<Mutex<Vec<u32>>>,
        events: Arc<Mutex<Vec<(u32, bool)>>>,
    }

    fn id_of(shortcut_id: &str) -> Option<u32> {
        shortcut_id.strip_prefix(PREFIX)?.parse().ok()
    }

    fn unavailable(e: impl std::fmt::Display) -> PlatformError {
        PlatformError::Unavailable(format!("shortcuts portal: {e}"))
    }

    impl PortalHotkeys {
        pub(super) fn new() -> Result<Self> {
            let events: Arc<Mutex<Vec<(u32, bool)>>> = Arc::default();
            let live: Arc<Mutex<Vec<u32>>> = Arc::default();
            let (portal, session) = crate::block_on(async {
                tokio::time::timeout(TIMEOUT, async {
                    let portal = GlobalShortcuts::new().await?;
                    let session = portal.create_session(Default::default()).await?;
                    Ok::<_, ashpd::Error>((Arc::new(portal), session))
                })
                .await
            })
            .map_err(|_| unavailable("timed out"))?
            .map_err(unavailable)?;
            let rt = runtime();
            for pressed in [true, false] {
                let (events, live) = (events.clone(), live.clone());
                let stream_portal = Arc::clone(&portal);
                rt.spawn(async move {
                    let mut stream: std::pin::Pin<
                        Box<dyn futures_util::Stream<Item = String> + Send>,
                    > = if pressed {
                        match stream_portal.receive_activated().await {
                            Ok(s) => Box::pin(s.map(|a| a.shortcut_id().to_owned())),
                            Err(_) => return,
                        }
                    } else {
                        match stream_portal.receive_deactivated().await {
                            Ok(s) => Box::pin(s.map(|a| a.shortcut_id().to_owned())),
                            Err(_) => return,
                        }
                    };
                    while let Some(sid) = stream.next().await {
                        let Some(id) = id_of(&sid) else { continue };
                        if !live.lock().map(|l| l.contains(&id)).unwrap_or(false) {
                            continue;
                        }
                        if let Ok(mut q) = events.lock() {
                            if q.len() >= MAX_EVENTS {
                                q.remove(0);
                            }
                            q.push((id, pressed));
                        }
                    }
                });
            }
            Ok(Self {
                portal,
                session,
                next: 1,
                live,
                events,
            })
        }
    }

    impl GlobalHotkeys for PortalHotkeys {
        fn register(&mut self, acc: &Accelerator) -> Result<u32> {
            let id = self.next;
            let trigger = acc.portal_trigger();
            let description = format!("Pixel Agents hotkey {}", crate::accelerator::format(acc));
            let shortcut = NewShortcut::new(format!("{PREFIX}{id}"), description)
                .preferred_trigger(trigger.as_str());
            crate::block_on(async {
                tokio::time::timeout(TIMEOUT, async {
                    self.portal
                        .bind_shortcuts(
                            &self.session,
                            &[shortcut],
                            None,
                            BindShortcutsOptions::default(),
                        )
                        .await?
                        .response()
                })
                .await
            })
            .map_err(|_| unavailable("timed out"))?
            .map_err(unavailable)?;
            self.next += 1;
            if let Ok(mut l) = self.live.lock() {
                l.push(id);
            }
            Ok(id)
        }
        fn unregister(&mut self, id: u32) {
            // The portal has no per-shortcut unbind; the id simply stops being delivered.
            if let Ok(mut l) = self.live.lock() {
                l.retain(|x| *x != id);
            }
        }
        fn events(&mut self) -> Vec<(u32, bool)> {
            self.events
                .lock()
                .map(|mut q| std::mem::take(&mut *q))
                .unwrap_or_default()
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn shortcut_ids_round_trip() {
            assert_eq!(super::id_of("pa-hotkey-7"), Some(7));
            assert_eq!(super::id_of("other-7"), None);
            assert_eq!(super::id_of("pa-hotkey-x"), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accelerator::parse;

    #[test]
    fn mumble_47_every_grammar_key_maps_to_a_hotkey_code() {
        let mut keys: Vec<String> = ('A'..='Z').map(String::from).collect();
        keys.extend(('0'..='9').map(String::from));
        keys.extend((1..=24).map(|n| format!("F{n}")));
        keys.extend(
            [
                "Space", "Up", "Down", "Left", "Right", "Home", "End", "PageUp", "PageDown",
                "Insert", "Delete",
            ]
            .map(String::from),
        );
        for k in keys {
            let a = parse(&format!("Ctrl+{k}")).unwrap_or_else(|| panic!("{k}"));
            assert!(to_hotkey(&a).is_ok(), "{k} -> {}", code_name(&k));
        }
        // A bare F-key is legal and carries no modifier.
        assert!(to_hotkey(&parse("F5").unwrap()).is_ok());
    }

    #[test]
    fn mumble_47_equal_accelerators_have_equal_ids_and_different_ones_do_not() {
        let id = |s: &str| to_hotkey(&parse(s).unwrap()).unwrap().id();
        assert_eq!(id("Shift+Ctrl+M"), id("Ctrl+Shift+M"));
        assert_ne!(id("Ctrl+M"), id("Ctrl+N"));
        assert_ne!(id("Ctrl+M"), id("Alt+M"));
    }

    #[test]
    fn dev_15_wayland_sessions_use_the_portal() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        let w = GlobalHotkeyBackend::detect(&env(&[("XDG_SESSION_TYPE", "wayland")]));
        let x =
            GlobalHotkeyBackend::detect(&env(&[("XDG_SESSION_TYPE", "x11"), ("DISPLAY", ":0")]));
        if cfg!(target_os = "linux") {
            assert_eq!(w, GlobalHotkeyBackend::Portal);
            assert_eq!(
                GlobalHotkeyBackend::detect(&env(&[("WAYLAND_DISPLAY", "wayland-1")])),
                GlobalHotkeyBackend::Portal
            );
        }
        assert_eq!(x, GlobalHotkeyBackend::GlobalHotkey);
    }
}
