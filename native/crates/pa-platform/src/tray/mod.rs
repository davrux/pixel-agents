//! The tray icon (SHELL-17..21), with the menu model of shell.md 3.3 and the probe of 4.4.
//!
//! * Linux: `ksni` (StatusNotifierItem + dbusmenu over zbus). No GTK, no libappindicator.
//! * macOS and Windows: `tray-icon` (target-split in the manifest, amendment A8).
//!
//! The menu is data ([`TrayItem`]); [`standard_menu`] builds exactly the structure of
//! `desktop/src/tray.ts buildMenu()` and is tested against it (F-11). A click never flips a check
//! item by itself: the item reports [`TrayEvent::Activated`] and the owner rebuilds the menu with
//! the new state, as the TypeScript does (MUMBLE-46).

use crate::Tray;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(target_os = "linux"))]
mod other;

#[cfg(target_os = "linux")]
pub use linux::{LinuxTray, probe_tray_host, probe_tray_host_at};

/// One tray menu item (the model is built by pa-shell from [`standard_menu`], F-11).
#[derive(Debug, Clone, PartialEq)]
pub enum TrayItem {
    /// Clickable entry.
    Action {
        /// Stable id reported back in [`TrayEvent::Activated`].
        id: String,
        /// Label.
        label: String,
        /// Enabled.
        enabled: bool,
    },
    /// Checkbox entry.
    Check {
        /// Id.
        id: String,
        /// Label.
        label: String,
        /// Checked.
        checked: bool,
    },
    /// Separator.
    Separator,
}

/// Tray events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayEvent {
    /// The icon itself was activated.
    IconClicked,
    /// A menu item.
    Activated(String),
}

/// What the StatusNotifier probe found (SHELL-20). Only `Absent` has an effect: `Unknown` is never
/// treated as absence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayHost {
    /// A watcher is there and reports a host registered (or the OS has no such question).
    Present,
    /// No watcher, or a watcher with no host.
    Absent,
    /// The bus could not be asked.
    Unknown,
}

impl TrayHost {
    /// The rule that forces close-to-tray off: only outright absence.
    pub fn forces_close_to_tray_off(self) -> bool {
        self == TrayHost::Absent
    }
}

/// Item ids of [`standard_menu`].
pub mod ids {
    /// The count line (disabled).
    pub const COUNT: &str = "count";
    /// `Mute microphone`.
    pub const MUTE: &str = "mute-microphone";
    /// `Silence everyone`.
    pub const DEAFEN: &str = "silence-everyone";
    /// `Show Pixel Agents`.
    pub const SHOW: &str = "show";
    /// `Hide to tray`.
    pub const HIDE: &str = "hide";
    /// `Check for updates…`.
    pub const UPDATES: &str = "check-updates";
    /// `Close button hides to tray`.
    pub const CLOSE_TO_TRAY: &str = "close-to-tray";
    /// `Quit`.
    pub const QUIT: &str = "quit";
}

/// SHELL-21: the count crossing from the less-trusted renderer: non-finite and negative become 0,
/// fractions are floored. Values beyond `u32::MAX` saturate (the TypeScript would print them in
/// exponent form; nothing counts that many messages).
pub fn normalize_unread(count: f64) -> u32 {
    if !count.is_finite() || count <= 0.0 {
        0
    } else {
        count.floor().min(f64::from(u32::MAX)) as u32
    }
}

/// `No new messages` / `1 new message` / `<n> new messages` (`tray.ts countLabel`).
pub fn count_label(n: u32) -> String {
    match n {
        0 => "No new messages".to_owned(),
        1 => "1 new message".to_owned(),
        n => format!("{n} new messages"),
    }
}

/// The tooltip (`tray.ts render`): `Pixel Agents`, or `Pixel Agents — <label>` while unread.
pub fn tooltip(n: u32) -> String {
    if n > 0 {
        format!("Pixel Agents \u{2014} {}", count_label(n))
    } else {
        "Pixel Agents".to_owned()
    }
}

/// The voice state mirrored onto the menu (MUMBLE-46).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VoiceState {
    /// A Mumble session is up.
    pub connected: bool,
    /// The microphone is live.
    pub mic_on: bool,
    /// Everyone is silenced.
    pub deafened: bool,
}

/// The tray menu of shell.md 3.3, item for item (`tray.ts buildMenu`).
pub fn standard_menu(unread: u32, voice: VoiceState, close_to_tray: bool) -> Vec<TrayItem> {
    use TrayItem::{Action, Check, Separator};
    let action = |id: &str, label: &str| Action {
        id: id.into(),
        label: label.into(),
        enabled: true,
    };
    let mut v = vec![
        Action {
            id: ids::COUNT.into(),
            label: count_label(unread),
            enabled: false,
        },
        Separator,
    ];
    if voice.connected {
        v.push(Check {
            id: ids::MUTE.into(),
            label: "Mute microphone".into(),
            checked: !voice.mic_on,
        });
        v.push(Check {
            id: ids::DEAFEN.into(),
            label: "Silence everyone".into(),
            checked: voice.deafened,
        });
        v.push(Separator);
    }
    v.push(action(ids::SHOW, "Show Pixel Agents"));
    v.push(action(ids::HIDE, "Hide to tray"));
    v.push(Separator);
    v.push(action(ids::UPDATES, "Check for updates\u{2026}"));
    v.push(Separator);
    v.push(Check {
        id: ids::CLOSE_TO_TRAY.into(),
        label: "Close button hides to tray".into(),
        checked: close_to_tray,
    });
    v.push(action(ids::QUIT, "Quit"));
    v
}

/// The real tray for this OS, or `None` when there is none to be had (no StatusNotifier host, the
/// icon failed to build). The caller then uses the Null tray, which reports no host.
pub(crate) fn native_tray() -> Option<Box<dyn Tray>> {
    #[cfg(target_os = "linux")]
    {
        LinuxTray::new().ok().map(|t| Box::new(t) as Box<dyn Tray>)
    }
    #[cfg(not(target_os = "linux"))]
    {
        other::NativeTray::new()
            .ok()
            .map(|t| Box::new(t) as Box<dyn Tray>)
    }
}

/// The tray image: 32x32 and 64x64 RGBA of the idle and the unread variant
/// (`desktop/assets/tray*.png`, SHELL-17).
pub(crate) struct TrayImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Decodes one of the bundled tray PNGs; `None` when it does not decode (the icon is then left as
/// it was, `tray.ts:194-201`).
pub(crate) fn tray_images(unread: bool) -> Vec<TrayImage> {
    const IDLE: [&[u8]; 2] = [
        include_bytes!("../../assets/tray.png"),
        include_bytes!("../../assets/tray@2x.png"),
    ];
    const UNREAD: [&[u8]; 2] = [
        include_bytes!("../../assets/tray-unread.png"),
        include_bytes!("../../assets/tray-unread@2x.png"),
    ];
    let src = if unread { UNREAD } else { IDLE };
    src.iter().filter_map(|b| decode_png(b)).collect()
}

fn decode_png(bytes: &[u8]) -> Option<TrayImage> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    Some(TrayImage {
        width: info.width,
        height: info.height,
        rgba: buf,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn fixture() -> serde_json::Value {
        let p =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/platform/tray-menu.json");
        serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
    }

    /// The comparison form of an item, the shape the fixture generator records.
    pub(crate) fn as_json(items: &[TrayItem]) -> serde_json::Value {
        items
            .iter()
            .map(|i| match i {
                TrayItem::Separator => serde_json::json!({"type": "separator"}),
                TrayItem::Action { label, enabled, .. } => serde_json::json!({"label": label, "enabled": enabled}),
                TrayItem::Check { label, checked, .. } => {
                    serde_json::json!({"label": label, "enabled": true, "type": "checkbox", "checked": checked})
                }
            })
            .collect()
    }

    #[test]
    fn shell_18_menu_structure_equals_f11() {
        let f = fixture();
        let cases = f["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 4 * 2 * 2 * 2 * 2);
        for c in cases {
            let voice = VoiceState {
                connected: c["voice"]["connected"].as_bool().unwrap(),
                mic_on: c["voice"]["micOn"].as_bool().unwrap(),
                deafened: c["voice"]["deafened"].as_bool().unwrap(),
            };
            let m = standard_menu(
                c["unread"].as_u64().unwrap() as u32,
                voice,
                c["closeToTray"].as_bool().unwrap(),
            );
            assert_eq!(as_json(&m), c["items"], "case {c}");
        }
    }

    #[test]
    fn shell_21_unread_normalisation_tooltip_and_label() {
        let f = fixture();
        for c in f["unread"].as_array().unwrap() {
            let input: f64 = match c["input"].as_str().unwrap() {
                "NaN" => f64::NAN,
                "Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                s => s.parse().unwrap(),
            };
            let n = normalize_unread(input);
            assert_eq!(u64::from(n), c["unread"].as_u64().unwrap(), "{c}");
            assert_eq!(u64::from(n), c["badge"].as_u64().unwrap());
            assert_eq!(tooltip(n), c["tooltip"].as_str().unwrap());
            assert_eq!(count_label(n), c["label"].as_str().unwrap());
        }
    }

    #[test]
    fn shell_20_only_absent_forces_close_to_tray_off() {
        assert!(TrayHost::Absent.forces_close_to_tray_off());
        assert!(!TrayHost::Unknown.forces_close_to_tray_off());
        assert!(!TrayHost::Present.forces_close_to_tray_off());
    }

    #[test]
    fn shell_17_bundled_tray_images_decode() {
        for unread in [false, true] {
            let imgs = tray_images(unread);
            assert_eq!(imgs.len(), 2);
            assert_eq!((imgs[0].width, imgs[0].height), (32, 32));
            assert_eq!((imgs[1].width, imgs[1].height), (64, 64));
            assert_eq!(imgs[0].rgba.len(), 32 * 32 * 4);
        }
        // The unread variant differs from the idle one.
        assert_ne!(tray_images(true)[0].rgba, tray_images(false)[0].rgba);
    }
}
