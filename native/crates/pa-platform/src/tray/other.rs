//! macOS and Windows tray through `tray-icon` (SHELL-17..19). **Compiled in CI only** (OPEN.md,
//! amendment A11): nothing here has been built or run on those systems by the author.
//!
//! The tray must be created on the thread that runs the event loop, which is the main thread, so
//! [`crate::Platform::native`] has to be called there. Events are read from `tray-icon`'s global
//! channels, which the winit loop keeps alive.
//!
//! `TrayIcon` is not `Send` on macOS (it holds an `Rc`), and [`Tray`] is. The icon therefore lives
//! in a `SendWrapper`: the value may travel inside a `Platform`, but touching or dropping it on
//! any thread other than the one that made it panics instead of racing. That is the rule above,
//! enforced.

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use send_wrapper::SendWrapper;
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::{TrayEvent, TrayItem, tooltip, tray_images};
use crate::{PlatformError, Result, Tray};

/// The `tray-icon` tray.
pub struct NativeTray {
    icon: SendWrapper<TrayIcon>,
    items: Vec<TrayItem>,
    unread: u32,
}

fn icon(unread: bool) -> Option<Icon> {
    // The largest bundled image; the OS scales it.
    let im = tray_images(unread).into_iter().last()?;
    Icon::from_rgba(im.rgba, im.width, im.height).ok()
}

fn build_menu(items: &[TrayItem]) -> Menu {
    let menu = Menu::new();
    for it in items {
        let _ = match it {
            TrayItem::Separator => menu.append(&PredefinedMenuItem::separator()),
            TrayItem::Action { id, label, enabled } => {
                menu.append(&MenuItem::with_id(MenuId::new(id), label, *enabled, None))
            }
            TrayItem::Check { id, label, checked } => menu.append(&CheckMenuItem::with_id(
                MenuId::new(id),
                label,
                true,
                *checked,
                None,
            )),
        };
    }
    menu
}

impl NativeTray {
    /// Builds the tray icon; fails when the image does not decode or the OS refuses.
    pub fn new() -> Result<NativeTray> {
        let img = icon(false).ok_or_else(|| PlatformError::Unavailable("tray image".into()))?;
        let icon = TrayIconBuilder::new()
            .with_icon(img)
            .with_tooltip(tooltip(0))
            .build()
            .map_err(|e| PlatformError::Unavailable(format!("tray: {e}")))?;
        Ok(NativeTray {
            icon: SendWrapper::new(icon),
            items: Vec::new(),
            unread: 0,
        })
    }
}

impl Tray for NativeTray {
    fn host_available(&self) -> bool {
        true // no question to ask (shell.md 4.4)
    }
    fn set_menu(&mut self, items: Vec<TrayItem>) {
        if items != self.items {
            self.icon.set_menu(Some(Box::new(build_menu(&items))));
            self.items = items;
        }
    }
    fn set_unread(&mut self, n: u32) {
        if n != self.unread {
            self.unread = n;
            if let Some(i) = icon(n > 0) {
                let _ = self.icon.set_icon(Some(i));
            }
            let _ = self.icon.set_tooltip(Some(tooltip(n)));
        }
    }
    fn events(&mut self) -> Vec<TrayEvent> {
        let mut out = Vec::new();
        while let Ok(e) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                out.push(TrayEvent::IconClicked);
            }
        }
        while let Ok(e) = MenuEvent::receiver().try_recv() {
            out.push(TrayEvent::Activated(e.id.0));
        }
        out
    }
}
