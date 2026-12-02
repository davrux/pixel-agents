//! Per-listener audio (CONFERENCE-55, 56, 70, 71; conference.md 2.F, 6.8).
//!
//! Effective playback volume of a participant is `0` while this viewer muted them locally, else
//! `min(1, volume * master)`, with the volume clamped to 0..1 (a non-finite value is 1) and the
//! master (the audio panel's `Volume`, 0..2) from the shared settings. The ceiling of 1 is the
//! `HTMLMediaElement.volume` limit of the original; the headroom above unity that a master of 2
//! suggests only reaches a participant whose own volume is below 1.
//!
//! The mixer's group master for [`pa_audio::SourceGroup::Conference`] must therefore stay at 1:
//! this module already applies the master, and applying it twice would square it.

use std::collections::HashMap;

/// `clamp01`: a non-finite value is 1 (full volume), the rest is clamped to 0..=1.
pub fn clamp01(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// The audio panel's `Volume`, 0..=2 (`clampVol`); a non-finite value is 1.
pub fn clamp_master(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 2.0)
    } else {
        1.0
    }
}

/// `applyVolume`: the gain a participant's audio plays at.
pub fn effective_volume(volume: f32, master: f32, muted_locally: bool) -> f32 {
    if muted_locally {
        0.0
    } else {
        (clamp01(volume) * clamp_master(master)).min(1.0)
    }
}

/// JavaScript's `String.prototype.trim` whitespace (`WhiteSpace` + `LineTerminator`).
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `volKey`: the persistence key of a member, the display name unless it is blank, else the
/// identity (the identity rotates across reconnects, the name does not).
pub fn volume_key(name: Option<&str>, identity: &str) -> String {
    match name {
        Some(n) if !n.chars().all(is_js_space) => n.to_owned(),
        _ => identity.to_owned(),
    }
}

/// Initials of a name for the camera-off placeholder (`initials`, CONFERENCE-50): one word gives
/// its first two letters uppercased, two or more the first letter of the first and the last.
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split(is_js_space).filter(|w| !w.is_empty()).collect();
    match words.as_slice() {
        [] => "?".into(),
        [one] => utf16_prefix(one, 2).to_uppercase(),
        [first, .., last] => {
            let mut s = utf16_prefix(first, 1).to_owned();
            s.push_str(utf16_prefix(last, 1));
            s.to_uppercase()
        }
    }
}

/// `str.slice(0, n)` counted in UTF-16 units, kept on a code-point boundary: a pair that
/// `slice` would cut in half stays whole here (JavaScript would leave half a surrogate).
fn utf16_prefix(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        if units >= n {
            return &s[..i];
        }
        units += c.len_utf16();
    }
    s
}

/// What this viewer chose for the members of one call: volumes and local mutes by identity, plus
/// the persisted volumes by name (`pa-conf-peervol`) that a later call starts from.
///
/// Memory contract: `by_identity` and `muted` are cleared at teardown (CONFERENCE-49); `saved`
/// is persistence and is not.
#[derive(Debug, Default, Clone)]
pub struct VolumeBook {
    by_identity: HashMap<String, f32>,
    muted: std::collections::HashSet<String>,
    saved: HashMap<String, f32>,
}

impl VolumeBook {
    /// Starts from persisted volumes (non-finite values dropped, the rest clamped:
    /// `loadSavedVolumes`).
    pub fn with_saved(saved: impl IntoIterator<Item = (String, f32)>) -> Self {
        Self {
            saved: saved
                .into_iter()
                .filter(|(_, v)| v.is_finite())
                .map(|(k, v)| (k, clamp01(v)))
                .collect(),
            ..Self::default()
        }
    }

    /// `ensureTile`'s adoption of a saved volume the first time a remote member is seen.
    pub fn adopt_saved(&mut self, name: Option<&str>, identity: &str) {
        if !self.by_identity.contains_key(identity)
            && let Some(v) = self.saved.get(&volume_key(name, identity))
        {
            self.by_identity.insert(identity.to_owned(), *v);
        }
    }

    /// `setParticipantVolume`: clamps, stores by identity and by name key. Returns the stored value.
    pub fn set_volume(&mut self, name: Option<&str>, identity: &str, v: f32) -> f32 {
        let vol = clamp01(v);
        self.by_identity.insert(identity.to_owned(), vol);
        self.saved.insert(volume_key(name, identity), vol);
        vol
    }

    /// `setParticipantMuted`.
    pub fn set_muted(&mut self, identity: &str, muted: bool) {
        if muted {
            self.muted.insert(identity.to_owned());
        } else {
            self.muted.remove(identity);
        }
    }

    /// The volume shown for a member (1 until chosen or adopted).
    pub fn volume(&self, identity: &str) -> f32 {
        self.by_identity.get(identity).copied().unwrap_or(1.0)
    }

    /// Whether this viewer muted the member.
    pub fn muted(&self, identity: &str) -> bool {
        self.muted.contains(identity)
    }

    /// The gain to play the member's audio at.
    pub fn gain(&self, identity: &str, master: f32) -> f32 {
        effective_volume(self.volume(identity), master, self.muted(identity))
    }

    /// The persisted volumes, for the store (`pa-conf-peervol`).
    pub fn saved(&self) -> &HashMap<String, f32> {
        &self.saved
    }

    /// Teardown: forgets the per-call choices, keeps the persisted volumes.
    pub fn clear_call(&mut self) {
        self.by_identity.clear();
        self.muted.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conference_70_effective_volume() {
        assert_eq!(effective_volume(1.0, 1.0, false), 1.0);
        assert_eq!(effective_volume(0.5, 1.0, false), 0.5);
        assert_eq!(effective_volume(0.5, 2.0, false), 1.0);
        assert_eq!(effective_volume(1.0, 2.0, false), 1.0, "capped at unity");
        assert_eq!(effective_volume(0.8, 0.5, false), 0.4);
        assert_eq!(effective_volume(1.0, 1.0, true), 0.0);
        assert_eq!(effective_volume(f32::NAN, 1.0, false), 1.0);
        assert_eq!(effective_volume(-3.0, 1.0, false), 0.0);
        assert_eq!(effective_volume(1.0, f32::NAN, false), 1.0);
    }

    #[test]
    fn conference_71_key_is_the_name_unless_blank() {
        assert_eq!(volume_key(Some("Ada"), "id1"), "Ada");
        assert_eq!(volume_key(Some("  "), "id1"), "id1");
        assert_eq!(volume_key(Some(""), "id1"), "id1");
        assert_eq!(volume_key(None, "id1"), "id1");
        assert_eq!(volume_key(Some("\u{feff}"), "id1"), "id1");
        assert_eq!(
            volume_key(Some("\u{85}"), "id1"),
            "\u{85}",
            "U+0085 is not JS whitespace"
        );
    }

    #[test]
    fn conference_50_initials() {
        assert_eq!(initials("ada"), "AD");
        assert_eq!(initials("a"), "A");
        assert_eq!(initials("Ada Lovelace"), "AL");
        assert_eq!(initials("Ada Byron Lovelace"), "AL");
        assert_eq!(initials("  "), "?");
        assert_eq!(initials(""), "?");
    }

    #[test]
    fn saved_volumes_are_adopted_by_name_and_survive_teardown() {
        let mut b = VolumeBook::with_saved([("Ada".into(), 0.3), ("Bad".into(), f32::NAN)]);
        assert!(!b.saved().contains_key("Bad"));
        b.adopt_saved(Some("Ada"), "id-a");
        assert_eq!(b.volume("id-a"), 0.3);
        b.set_volume(Some("Bob"), "id-b", 7.0);
        assert_eq!(b.volume("id-b"), 1.0);
        b.set_muted("id-a", true);
        assert_eq!(b.gain("id-a", 1.0), 0.0);
        b.clear_call();
        assert_eq!(b.volume("id-a"), 1.0);
        assert!(!b.muted("id-a"));
        assert_eq!(b.saved().get("Bob"), Some(&1.0));
    }
}
