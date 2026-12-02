//! The activity log (MUMBLE-43, mumble.md 4.6): joins, leaves and moves server-wide, mic and sound
//! toggles in our own channel, newest first, at most 300 entries, `seq` restarting at 1 on every
//! sync, with the unseen count the tab badge shows.

use std::collections::VecDeque;

use pa_mumble::{Roster, User};

/// Entries kept.
pub const LOG_CAP: usize = 300;

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    /// Somebody appeared.
    Joined,
    /// Somebody went.
    Left,
    /// Somebody changed channel.
    Moved,
    /// A microphone was muted.
    Muted,
    /// A microphone was unmuted.
    Unmuted,
    /// Somebody was deafened.
    Deafened,
    /// Somebody was undeafened.
    Undeafened,
}

/// One line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityEntry {
    /// Counts from 1 after each sync.
    pub seq: u64,
    /// Milliseconds since the epoch.
    pub ts: u64,
    /// Who (`Someone` when the server gave no name).
    pub name: String,
    /// What.
    pub kind: ActivityKind,
    /// Move: the channel left.
    pub from: Option<String>,
    /// Move: the channel entered.
    pub to: Option<String>,
    /// Done by an admin rather than by the person.
    pub forced: bool,
}

impl ActivityEntry {
    /// The row's text: `joined`, `→ <to>`, `🎤 muted` ... plus ` by admin` when forced.
    pub fn text(&self) -> String {
        let base = match self.kind {
            ActivityKind::Joined => "joined".to_owned(),
            ActivityKind::Left => "left".to_owned(),
            ActivityKind::Moved => format!("→ {}", self.to.as_deref().unwrap_or("")),
            ActivityKind::Muted => "🎤 muted".to_owned(),
            ActivityKind::Unmuted => "🎤 unmuted".to_owned(),
            ActivityKind::Deafened => "🎧 deafened".to_owned(),
            ActivityKind::Undeafened => "🎧 undeafened".to_owned(),
        };
        if self.forced {
            format!("{base} by admin")
        } else {
            base
        }
    }

    /// The row's tooltip: the move's `<name>: <from> → <to>`, else the full timestamp.
    pub fn tooltip(&self, utc_offset_min: i32) -> String {
        if self.kind == ActivityKind::Moved {
            format!(
                "{}: {} → {}",
                self.name,
                self.from.as_deref().unwrap_or(""),
                self.to.as_deref().unwrap_or("")
            )
        } else {
            format_full(self.ts, utc_offset_min)
        }
    }
}

/// The log.
#[derive(Debug, Clone, Default)]
pub struct ActivityLog {
    entries: VecDeque<ActivityEntry>,
    last_seq: u64,
}

impl ActivityLog {
    /// Entries, oldest first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &ActivityEntry> {
        self.entries.iter()
    }

    /// Newest first.
    pub fn newest_first(&self) -> Vec<&ActivityEntry> {
        self.entries.iter().rev().collect()
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The newest seq (0 when empty and fresh).
    pub fn newest_seq(&self) -> u64 {
        self.entries.back().map_or(0, |e| e.seq)
    }

    /// Reset on each sync.
    pub fn reset(&mut self) {
        self.entries.clear();
        self.last_seq = 0;
    }

    /// Adds an entry.
    pub fn push(
        &mut self,
        ts: u64,
        name: &str,
        kind: ActivityKind,
        from: Option<String>,
        to: Option<String>,
        forced: bool,
    ) {
        self.last_seq += 1;
        self.entries.push_back(ActivityEntry {
            seq: self.last_seq,
            ts,
            name: if name.is_empty() { "Someone" } else { name }.to_owned(),
            kind,
            from,
            to,
            forced,
        });
        while self.entries.len() > LOG_CAP {
            self.entries.pop_front();
        }
    }

    /// Entries newer than `seen`.
    pub fn unseen(&self, seen: u64) -> usize {
        self.entries.iter().filter(|e| e.seq > seen).count()
    }
}

/// `channel <id>` when the roster does not know the channel.
pub fn channel_name(roster: &Roster, id: u32) -> String {
    roster
        .channel(id)
        .map_or_else(|| format!("channel {id}"), |c| c.name.clone())
}

/// The audio-toggle entries a `UserState` produces (4.6). Only when the new channel is ours;
/// `is_me` suppresses the self toggles, which are logged at the press.
pub fn audio_toggles(
    log: &mut ActivityLog,
    ts: u64,
    before: &User,
    after: &User,
    is_me: bool,
    my_channel: u32,
) {
    if after.channel != my_channel {
        return;
    }
    if !is_me {
        if before.self_deaf != after.self_deaf {
            log.push(
                ts,
                &after.name,
                if after.self_deaf {
                    ActivityKind::Deafened
                } else {
                    ActivityKind::Undeafened
                },
                None,
                None,
                false,
            );
        } else if before.self_mute != after.self_mute {
            log.push(
                ts,
                &after.name,
                if after.self_mute {
                    ActivityKind::Muted
                } else {
                    ActivityKind::Unmuted
                },
                None,
                None,
                false,
            );
        }
    }
    if before.deaf != after.deaf {
        log.push(
            ts,
            &after.name,
            if after.deaf {
                ActivityKind::Deafened
            } else {
                ActivityKind::Undeafened
            },
            None,
            None,
            true,
        );
    } else if before.mute != after.mute {
        log.push(
            ts,
            &after.name,
            if after.mute {
                ActivityKind::Muted
            } else {
                ActivityKind::Unmuted
            },
            None,
            None,
            true,
        );
    }
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn local_secs(ts_ms: u64, utc_offset_min: i32) -> i64 {
    (ts_ms / 1000) as i64 + i64::from(utc_offset_min) * 60
}

/// Local `HH:MM`.
pub fn format_hhmm(ts_ms: u64, utc_offset_min: i32) -> String {
    let s = local_secs(ts_ms, utc_offset_min).rem_euclid(86_400);
    format!("{:02}:{:02}", s / 3600, (s % 3600) / 60)
}

/// Local `YYYY-MM-DD HH:MM:SS` (the tooltip's full timestamp).
pub fn format_full(ts_ms: u64, utc_offset_min: i32) -> String {
    let t = local_secs(ts_ms, utc_offset_min);
    let (y, m, d) = civil(t.div_euclid(86_400));
    let s = t.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        s / 3600,
        (s % 3600) / 60,
        s % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mumble_43_cap_seq_and_unseen() {
        let mut l = ActivityLog::default();
        for i in 0..350 {
            l.push(i, "", ActivityKind::Joined, None, None, false);
        }
        assert_eq!(l.len(), LOG_CAP);
        assert_eq!(l.newest_seq(), 350);
        assert_eq!(l.newest_first()[0].seq, 350);
        assert_eq!(l.newest_first()[0].name, "Someone");
        assert_eq!(l.unseen(340), 10);
        l.reset();
        l.push(1, "a", ActivityKind::Left, None, None, false);
        assert_eq!(l.newest_seq(), 1);
    }

    #[test]
    fn mumble_43_texts_and_time() {
        let mut l = ActivityLog::default();
        l.push(0, "a", ActivityKind::Muted, None, None, true);
        l.push(
            0,
            "a",
            ActivityKind::Moved,
            Some("A".into()),
            Some("B".into()),
            false,
        );
        let v = l.newest_first();
        assert_eq!(v[1].text(), "🎤 muted by admin");
        assert_eq!(v[0].text(), "→ B");
        assert_eq!(v[0].tooltip(0), "a: A → B");
        // 2026-11-27 13:45:09 UTC
        let ts = 1_795_787_109_000;
        assert_eq!(format_full(ts, 0), "2026-11-27 13:45:09");
        assert_eq!(format_hhmm(ts, 60), "14:45");
        assert_eq!(format_hhmm(ts, -14 * 60), "23:45");
        assert_eq!(format_full(0, 0), "1970-01-01 00:00:00");
    }
}
