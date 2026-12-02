//! The hotkey recorder (MUMBLE-58, mumble.md 3.11): a read-only field that, while focused, swallows
//! every key. `Escape` leaves and keeps the value, a key that forms a valid accelerator stores it
//! and leaves, unmodified `Backspace`/`Delete` clear it, anything else is a half-pressed combo and
//! is ignored.
//!
//! The key is the PHYSICAL one (`KeyboardEvent.code` in the original; egui's keys are physical
//! too, the logical key is only used for text). `Super` is `mac_cmd` on macOS. Elsewhere egui does
//! not report the Windows/Super key at all, so there it is passed in by the caller from the
//! platform layer ([`RecorderMods::sup`]) or cannot be recorded (see the crate notes).

use egui::{Color32, Event, Key, Modifiers, Response, Role, Sense, Ui, WidgetInfo};
use pa_kit::{TextHost, tokens::*};
use pa_platform::accelerator::{self, Accelerator};

/// The modifiers held when a key goes down.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecorderMods {
    /// Control.
    pub ctrl: bool,
    /// Alt / Option.
    pub alt: bool,
    /// Shift.
    pub shift: bool,
    /// Super: Cmd on macOS, the Windows key elsewhere.
    pub sup: bool,
}

impl RecorderMods {
    /// From egui. `Super` can only be seen where egui reports it (macOS' command key).
    pub fn from_egui(m: Modifiers) -> Self {
        Self {
            ctrl: m.ctrl,
            alt: m.alt,
            shift: m.shift,
            sup: m.mac_cmd,
        }
    }

    fn none(self) -> bool {
        !(self.ctrl || self.alt || self.shift || self.sup)
    }
}

/// What a key did to the recorder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecorderOutcome {
    /// Nothing: not recording, or a half-pressed combo.
    Ignored,
    /// `Escape`: stop recording, keep the value.
    Cancelled,
    /// A valid accelerator, canonical form: store it and stop.
    Set(String),
    /// `Backspace`/`Delete`: clear the value (recording goes on until the field blurs).
    Cleared,
}

/// Records a key combination into an accelerator string.
#[derive(Debug, Clone, Default)]
pub struct HotkeyRecorder {
    /// Recording (the field is focused).
    pub active: bool,
    /// Take the keyboard focus, as a click on the field does; cleared once the field has it.
    pub focus_next: bool,
}

/// The grammar's name of an egui key (`rhk:31-53`): `A`..`Z`, `0`..`9`, `F1`..`F24`, `Space`,
/// `Home`, `End`, `PageUp`, `PageDown`, `Insert`, `Delete`, `ArrowUp` -> `Up`...
pub fn key_name(key: Key) -> Option<String> {
    let n = key.name();
    let name = match n {
        "Up" | "ArrowUp" => "Up",
        "Down" | "ArrowDown" => "Down",
        "Left" | "ArrowLeft" => "Left",
        "Right" | "ArrowRight" => "Right",
        other => other,
    };
    // Only what the grammar accepts survives; the rest (F25.., punctuation, Tab) is not a key.
    accelerator::parse(&format!("Ctrl+{name}")).map(|a| a.key)
}

/// Builds the accelerator a key event stands for, in canonical order, if it is a valid one.
pub fn accelerator_from_key(key: Key, mods: RecorderMods) -> Option<Accelerator> {
    let name = key_name(key)?;
    let mut s = String::new();
    for (on, m) in [
        (mods.ctrl, "Ctrl"),
        (mods.alt, "Alt"),
        (mods.shift, "Shift"),
        (mods.sup, "Super"),
    ] {
        if on {
            s.push_str(m);
            s.push('+');
        }
    }
    s.push_str(&name);
    accelerator::parse(&s)
}

impl HotkeyRecorder {
    /// Feeds a key-down while recording.
    pub fn on_key(&mut self, key: Key, mods: RecorderMods) -> RecorderOutcome {
        if !self.active {
            return RecorderOutcome::Ignored;
        }
        if key == Key::Escape {
            self.active = false;
            return RecorderOutcome::Cancelled;
        }
        if mods.none() && matches!(key, Key::Backspace | Key::Delete) {
            return RecorderOutcome::Cleared;
        }
        match accelerator_from_key(key, mods) {
            Some(a) => {
                self.active = false;
                RecorderOutcome::Set(accelerator::format(&a))
            }
            None => RecorderOutcome::Ignored,
        }
    }

    /// The field. While it has focus every key-down is taken from the frame's events, so nothing
    /// else (the in-window hotkeys, page shortcuts) sees it. `sup_held` is the platform layer's
    /// answer for the Super key where egui cannot tell. Returns the outcome of this frame's keys.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        label: &str,
        value: &mut String,
        placeholder: &str,
        sup_held: bool,
    ) -> Response {
        let id = ui.make_persistent_id(("pa-voice-ui/hotkey", label));
        // Asked again until the field is seen holding it: a pass egui discards and redoes (a
        // scroll area sizing itself) forgets a request made inside it.
        if self.focus_next {
            if ui.memory(|m| m.has_focus(id)) {
                self.focus_next = false;
            } else {
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        let focused = ui.memory(|m| m.has_focus(id));
        if focused && !self.active {
            self.active = true;
        } else if !focused && self.active {
            self.active = false;
        }
        if self.active {
            let events = ui.input_mut(|i| {
                let mut keys = Vec::new();
                i.events.retain(|e| {
                    if let Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } = e
                    {
                        keys.push((*key, *modifiers));
                        false
                    } else {
                        true
                    }
                });
                keys
            });
            for (key, m) in events {
                let mut mods = RecorderMods::from_egui(m);
                mods.sup |= sup_held;
                match self.on_key(key, mods) {
                    RecorderOutcome::Set(s) => {
                        *value = s;
                        ui.memory_mut(|m| m.surrender_focus(id));
                    }
                    RecorderOutcome::Cleared => value.clear(),
                    RecorderOutcome::Cancelled => ui.memory_mut(|m| m.surrender_focus(id)),
                    RecorderOutcome::Ignored => {}
                }
            }
        }
        let host = TextHost::of(ui.ctx());
        let w = ui.available_width();
        // `.pa-input.hk`: a form field like its neighbours, 39 px tall.
        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 39.0), Sense::hover());
        let resp = ui.interact(rect, id, Sense::click());
        if resp.clicked() {
            ui.memory_mut(|m| m.request_focus(id));
        }
        resp.widget_info(|| {
            let mut i = WidgetInfo::labeled(Role::TextInput, true, label);
            i.current_text_value = Some(value.clone());
            i
        });
        let active = self.active;
        if ui.is_rect_visible(rect) {
            let p = ui.painter();
            pa_kit::input_box(p, rect, active);
            // The field says the same while recording as before: only the focus ring changes.
            // The placeholder is Chromium's own grey, `#757575`, not a skin token.
            let (text, color) = if value.is_empty() {
                (placeholder, Color32::from_rgb(0x75, 0x75, 0x75))
            } else {
                (value.as_str(), TEXT)
            };
            let layout = host.layout(
                ui.ctx(),
                &pa_kit::RichText::plain(text),
                19.0,
                19.0,
                color,
                None,
                pa_text::Align::Start,
            );
            let (_, th) = layout.size();
            host.paint(
                p,
                egui::pos2(rect.left() + 13.0, rect.center().y - th / 2.0),
                &layout,
                None,
            );
        }
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn rec() -> HotkeyRecorder {
        HotkeyRecorder {
            active: true,
            ..HotkeyRecorder::default()
        }
    }

    fn mods(s: &str) -> RecorderMods {
        RecorderMods {
            ctrl: s.contains('C'),
            alt: s.contains('A'),
            shift: s.contains('S'),
            sup: s.contains('U'),
        }
    }

    #[test]
    fn mumble_58_grammar_examples() {
        let mut r = rec();
        assert_eq!(
            r.on_key(Key::M, mods("SC")),
            RecorderOutcome::Set("Ctrl+Shift+M".into())
        );
        assert!(!r.active, "a stored value blurs");
        let mut r = rec();
        assert_eq!(
            r.on_key(Key::M, mods("")),
            RecorderOutcome::Ignored,
            "plain letter"
        );
        assert_eq!(
            r.on_key(Key::M, mods("S")),
            RecorderOutcome::Ignored,
            "Shift only"
        );
        assert_eq!(
            r.on_key(Key::F5, mods("")),
            RecorderOutcome::Set("F5".into())
        );
        let mut r = rec();
        assert_eq!(
            r.on_key(Key::ArrowUp, mods("CU")),
            RecorderOutcome::Set("Ctrl+Super+Up".into())
        );
        let mut r = rec();
        assert_eq!(
            r.on_key(Key::Num5, mods("A")),
            RecorderOutcome::Set("Alt+5".into())
        );
        let mut r = rec();
        assert_eq!(
            r.on_key(Key::PageDown, mods("C")),
            RecorderOutcome::Set("Ctrl+PageDown".into())
        );
        let mut r = rec();
        assert_eq!(
            r.on_key(Key::Space, mods("C")),
            RecorderOutcome::Set("Ctrl+Space".into())
        );
        let mut r = rec();
        assert_eq!(r.on_key(Key::Tab, mods("C")), RecorderOutcome::Ignored);
        assert_eq!(
            r.on_key(Key::F25, mods("C")),
            RecorderOutcome::Ignored,
            "outside F1-F24"
        );
        assert!(r.active);
    }

    #[test]
    fn mumble_58_escape_and_clear() {
        let mut r = rec();
        assert_eq!(r.on_key(Key::Escape, mods("")), RecorderOutcome::Cancelled);
        assert!(!r.active);
        assert_eq!(
            r.on_key(Key::M, mods("C")),
            RecorderOutcome::Ignored,
            "not recording"
        );
        let mut r = rec();
        assert_eq!(r.on_key(Key::Backspace, mods("")), RecorderOutcome::Cleared);
        assert_eq!(r.on_key(Key::Delete, mods("")), RecorderOutcome::Cleared);
        assert_eq!(
            r.on_key(Key::Delete, mods("C")),
            RecorderOutcome::Set("Ctrl+Delete".into()),
            "modified Delete is a key"
        );
    }

    /// Every valid accelerator of the generated TypeScript fixture, rebuilt from its parts, is
    /// recorded back as exactly the fixture's canonical string.
    #[test]
    fn mumble_58_recorder_reproduces_the_fixture_strings() {
        let p =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/platform/accelerator.json");
        let f: serde_json::Value = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
        let all_keys: Vec<Key> = Key::ALL.to_vec();
        let mut checked = 0;
        for c in f["cases"].as_array().unwrap() {
            let want = c["output"].as_str().unwrap();
            let Some(acc) = accelerator::parse(want) else {
                continue;
            };
            let key = all_keys
                .iter()
                .copied()
                .find(|k| key_name(*k).as_deref() == Some(acc.key.as_str()))
                .unwrap_or_else(|| panic!("no egui key for {}", acc.key));
            let m = RecorderMods {
                ctrl: acc.modifiers.iter().any(|x| x == "Ctrl"),
                alt: acc.modifiers.iter().any(|x| x == "Alt"),
                shift: acc.modifiers.iter().any(|x| x == "Shift"),
                sup: acc.modifiers.iter().any(|x| x == "Super"),
            };
            let mut r = rec();
            let got = r.on_key(key, m);
            // An unmodified Delete clears rather than sets, but that is not a valid accelerator.
            assert_eq!(got, RecorderOutcome::Set(want.to_owned()), "{want}");
            checked += 1;
        }
        assert!(checked > 20, "fixture has valid cases, saw {checked}");
    }

    #[test]
    fn mumble_58_every_grammar_key_has_an_egui_key() {
        let mut names: Vec<String> = ('A'..='Z').map(String::from).collect();
        names.extend((0..=9).map(|d| d.to_string()));
        names.extend((1..=24).map(|n| format!("F{n}")));
        names.extend(
            [
                "Space", "Up", "Down", "Left", "Right", "Home", "End", "PageUp", "PageDown",
                "Insert", "Delete",
            ]
            .map(String::from),
        );
        for n in names {
            assert!(
                Key::ALL
                    .iter()
                    .any(|k| key_name(*k).as_deref() == Some(n.as_str())),
                "{n}"
            );
        }
    }
}
