//! The Mumble hotkeys (MUMBLE-47, MUMBLE-58): an accelerator in the Electron grammar of
//! `pa_mumble::settings::sanitize_hotkey_str` (modifiers `Ctrl`, `Alt`, `Shift`, `Super` in that
//! order, one key, and a modifier stronger than Shift unless the key is an F-key).
//!
//! Deviation: Electron registered them system-wide (`globalShortcut`); a Bevy window only sees keys
//! while it has the focus, so here they fire while the client window is focused and nothing is
//! being typed.

use pa_client_core::egui::{Key, Modifiers};
use pa_mumble::settings::sanitize_hotkey_str;

/// The grammar's name of a key: `A`..`Z`, `0`..`9`, `F1`..`F24`, `Space`, arrows as `Up`...
pub fn key_name(key: Key) -> Option<&'static str> {
    use Key::*;
    Some(match key {
        A => "A",
        B => "B",
        C => "C",
        D => "D",
        E => "E",
        F => "F",
        G => "G",
        H => "H",
        I => "I",
        J => "J",
        K => "K",
        L => "L",
        M => "M",
        N => "N",
        O => "O",
        P => "P",
        Q => "Q",
        R => "R",
        S => "S",
        T => "T",
        U => "U",
        V => "V",
        W => "W",
        X => "X",
        Y => "Y",
        Z => "Z",
        Num0 => "0",
        Num1 => "1",
        Num2 => "2",
        Num3 => "3",
        Num4 => "4",
        Num5 => "5",
        Num6 => "6",
        Num7 => "7",
        Num8 => "8",
        Num9 => "9",
        F1 => "F1",
        F2 => "F2",
        F3 => "F3",
        F4 => "F4",
        F5 => "F5",
        F6 => "F6",
        F7 => "F7",
        F8 => "F8",
        F9 => "F9",
        F10 => "F10",
        F11 => "F11",
        F12 => "F12",
        F13 => "F13",
        F14 => "F14",
        F15 => "F15",
        F16 => "F16",
        F17 => "F17",
        F18 => "F18",
        F19 => "F19",
        F20 => "F20",
        F21 => "F21",
        F22 => "F22",
        F23 => "F23",
        F24 => "F24",
        Space => "Space",
        ArrowUp => "Up",
        ArrowDown => "Down",
        ArrowLeft => "Left",
        ArrowRight => "Right",
        Home => "Home",
        End => "End",
        PageUp => "PageUp",
        PageDown => "PageDown",
        Insert => "Insert",
        Delete => "Delete",
        _ => return None,
    })
}

/// The canonical accelerator a key press stands for, if the grammar accepts it.
pub fn accelerator(key: Key, m: Modifiers) -> Option<String> {
    let name = key_name(key)?;
    let mut s = String::new();
    for (on, n) in [
        (m.ctrl || (m.command && !m.mac_cmd), "Ctrl"),
        (m.alt, "Alt"),
        (m.shift, "Shift"),
        (m.mac_cmd, "Super"),
    ] {
        if on {
            s.push_str(n);
            s.push('+');
        }
    }
    s.push_str(name);
    let out = sanitize_hotkey_str(&s);
    (!out.is_empty()).then_some(out)
}

/// What a key press does to a recording field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    /// Escape: recording stops, the value stays.
    Cancelled,
    /// Backspace or Delete alone: the value is cleared.
    Cleared,
    /// A valid accelerator.
    Set(String),
    /// Anything else (a lone letter, a modifier alone): keep listening.
    Ignored,
}

/// `rhk`'s rules for one key-down while recording.
pub fn record(key: Key, m: Modifiers) -> Recorded {
    if key == Key::Escape {
        return Recorded::Cancelled;
    }
    if !m.any() && matches!(key, Key::Backspace | Key::Delete) {
        return Recorded::Cleared;
    }
    accelerator(key, m).map_or(Recorded::Ignored, Recorded::Set)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(ctrl: bool, alt: bool, shift: bool) -> Modifiers {
        Modifiers {
            ctrl,
            alt,
            shift,
            mac_cmd: false,
            command: ctrl,
        }
    }

    #[test]
    fn mumble_58_recorder_rules() {
        assert_eq!(
            record(Key::M, mods(true, false, true)),
            Recorded::Set("Ctrl+Shift+M".into())
        );
        assert_eq!(
            record(Key::M, Modifiers::NONE),
            Recorded::Ignored,
            "plain typing never binds"
        );
        assert_eq!(
            record(Key::M, mods(false, false, true)),
            Recorded::Ignored,
            "Shift alone is not enough"
        );
        assert_eq!(record(Key::F9, Modifiers::NONE), Recorded::Set("F9".into()));
        assert_eq!(record(Key::Escape, Modifiers::NONE), Recorded::Cancelled);
        assert_eq!(record(Key::Backspace, Modifiers::NONE), Recorded::Cleared);
        assert_eq!(
            record(Key::ArrowUp, mods(false, true, false)),
            Recorded::Set("Alt+Up".into())
        );
    }
}
