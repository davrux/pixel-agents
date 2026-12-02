//! Linux tray: StatusNotifierItem + dbusmenu through `ksni` over `zbus`, plus the
//! StatusNotifierWatcher probe of shell.md 4.4 (SHELL-20). No GTK, no libappindicator.
//!
//! The probe asks the bus directly (the TypeScript shells out to `gdbus`): `NameHasOwner` for the
//! watcher, then `IsStatusNotifierHostRegistered`. Each question has two seconds. `Unknown` is
//! never treated as absence.
//!
//! Click: a left click that reaches the item as `Activate` is reported as
//! [`TrayEvent::IconClicked`] and the owner reveals the window. The Electron client could not do
//! this on Linux (its click opens the menu); the item here does not set `ItemIsMenu`, so a host
//! that has a separate menu gesture (KDE: right click) keeps it, and GNOME's appindicator
//! extension, which always opens the menu on click, behaves as before (DEV-PLAT-1).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};
use zbus::zvariant::OwnedValue;

use super::{TrayEvent, TrayHost, TrayItem, tooltip, tray_images};
use crate::identity::{APP_ID, DISPLAY_NAME};
use crate::{PlatformError, Result, Tray};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
/// Pending tray events are bounded: the owner drains them every frame, but a stuck owner must not
/// grow the queue forever.
const MAX_EVENTS: usize = 64;

fn host_code(h: TrayHost) -> u8 {
    match h {
        TrayHost::Present => 0,
        TrayHost::Absent => 1,
        TrayHost::Unknown => 2,
    }
}
fn host_from(c: u8) -> TrayHost {
    match c {
        0 => TrayHost::Present,
        1 => TrayHost::Absent,
        _ => TrayHost::Unknown,
    }
}

fn probe_on(conn: &zbus::blocking::Connection) -> TrayHost {
    let owned: zbus::Result<bool> = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &(WATCHER,),
        )
        .and_then(|m| m.body().deserialize::<bool>());
    match owned {
        Err(_) => return TrayHost::Unknown,
        Ok(false) => return TrayHost::Absent,
        Ok(true) => {}
    }
    let registered = conn
        .call_method(
            Some(WATCHER),
            "/StatusNotifierWatcher",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(WATCHER, "IsStatusNotifierHostRegistered"),
        )
        .and_then(|m| m.body().deserialize::<OwnedValue>())
        .ok()
        .and_then(|v| bool::try_from(v).ok());
    match registered {
        None => TrayHost::Unknown, // a watcher that answered is evidence something is there
        Some(true) => TrayHost::Present,
        Some(false) => TrayHost::Absent,
    }
}

fn with_timeout(f: impl FnOnce() -> TrayHost + Send + 'static) -> TrayHost {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("pa-tray-probe".into())
        .spawn(move || {
            let _ = tx.send(f());
        });
    if spawned.is_err() {
        return TrayHost::Unknown;
    }
    rx.recv_timeout(PROBE_TIMEOUT).unwrap_or(TrayHost::Unknown)
}

/// Asks the session bus (`DBUS_SESSION_BUS_ADDRESS`) whether a StatusNotifier host exists.
pub fn probe_tray_host() -> TrayHost {
    with_timeout(|| match zbus::blocking::Connection::session() {
        Ok(c) => probe_on(&c),
        Err(_) => TrayHost::Unknown,
    })
}

/// [`probe_tray_host`] against an explicit bus address (tests).
pub fn probe_tray_host_at(address: &str) -> TrayHost {
    let address = address.to_owned();
    with_timeout(move || {
        let built =
            zbus::blocking::connection::Builder::address(address.as_str()).and_then(|b| b.build());
        match built {
            Ok(c) => probe_on(&c),
            Err(_) => TrayHost::Unknown,
        }
    })
}

/// ARGB32 in network byte order, the SNI pixmap format.
fn pixmaps(unread: bool) -> Vec<ksni::Icon> {
    tray_images(unread)
        .into_iter()
        .map(|im| {
            let mut data = Vec::with_capacity(im.rgba.len());
            for px in im.rgba.as_chunks::<4>().0 {
                data.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
            }
            ksni::Icon {
                width: im.width as i32,
                height: im.height as i32,
                data,
            }
        })
        .collect()
}

type Events = Arc<Mutex<VecDeque<TrayEvent>>>;

fn push(events: &Events, e: TrayEvent) {
    if let Ok(mut q) = events.lock() {
        if q.len() >= MAX_EVENTS {
            q.pop_front();
        }
        q.push_back(e);
    }
}

struct Item {
    items: Vec<TrayItem>,
    unread: u32,
    events: Events,
    host: Arc<AtomicU8>,
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        APP_ID.to_owned()
    }
    fn title(&self) -> String {
        DISPLAY_NAME.to_owned()
    }
    fn category(&self) -> ksni::Category {
        ksni::Category::Communications
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        pixmaps(self.unread > 0)
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: tooltip(self.unread),
            ..Default::default()
        }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        push(&self.events, TrayEvent::IconClicked);
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.items
            .iter()
            .map(|it| match it {
                TrayItem::Separator => MenuItem::Separator,
                TrayItem::Action { id, label, enabled } => {
                    let id = id.clone();
                    StandardItem {
                        label: label.clone(),
                        enabled: *enabled,
                        activate: Box::new(move |t: &mut Self| {
                            push(&t.events, TrayEvent::Activated(id.clone()))
                        }),
                        ..Default::default()
                    }
                    .into()
                }
                TrayItem::Check { id, label, checked } => {
                    let id = id.clone();
                    CheckmarkItem {
                        label: label.clone(),
                        checked: *checked,
                        // Reports; never flips. The owner rebuilds the menu with the new state.
                        activate: Box::new(move |t: &mut Self| {
                            push(&t.events, TrayEvent::Activated(id.clone()))
                        }),
                        ..Default::default()
                    }
                    .into()
                }
            })
            .collect()
    }
    fn watcher_online(&self) {
        self.host
            .store(host_code(TrayHost::Present), Ordering::Release);
    }
    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        self.host
            .store(host_code(TrayHost::Absent), Ordering::Release);
        true // keep running: the watcher may come back
    }
}

/// The StatusNotifierItem tray.
pub struct LinuxTray {
    handle: Option<ksni::Handle<Item>>,
    events: Events,
    host: Arc<AtomicU8>,
    items: Vec<TrayItem>,
    unread: u32,
}

impl LinuxTray {
    /// Probes the session bus and, unless a host is outright absent, registers the item. Never
    /// fails the launch: a tray is an accessory to the window.
    pub fn new() -> Result<LinuxTray> {
        let probed = probe_tray_host();
        let events: Events = Arc::default();
        let host = Arc::new(AtomicU8::new(host_code(probed)));
        let items = Vec::new();
        let handle = if probed == TrayHost::Absent {
            None
        } else {
            use ksni::TrayMethods;
            let item = Item {
                items: items.clone(),
                unread: 0,
                events: events.clone(),
                host: host.clone(),
            };
            crate::block_on(async { item.spawn().await }).ok()
        };
        Ok(LinuxTray {
            handle,
            events,
            host,
            items,
            unread: 0,
        })
    }

    /// Whether an item is registered with a watcher.
    pub fn registered(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| !h.is_closed())
    }

    fn update(&self) {
        if let Some(h) = &self.handle {
            let (items, unread) = (self.items.clone(), self.unread);
            crate::block_on(async {
                let _ = h
                    .update(move |t: &mut Item| {
                        t.items = items;
                        t.unread = unread;
                    })
                    .await;
            });
        }
    }
}

impl Tray for LinuxTray {
    fn host_available(&self) -> bool {
        !host_from(self.host.load(Ordering::Acquire)).forces_close_to_tray_off()
    }
    fn set_menu(&mut self, items: Vec<TrayItem>) {
        if items != self.items {
            self.items = items;
            self.update();
        }
    }
    fn set_unread(&mut self, n: u32) {
        if n != self.unread {
            self.unread = n;
            self.update();
        }
    }
    fn events(&mut self) -> Vec<TrayEvent> {
        self.events
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default()
    }
}

impl From<ksni::Error> for PlatformError {
    fn from(e: ksni::Error) -> Self {
        PlatformError::Unavailable(format!("tray: {e}"))
    }
}
