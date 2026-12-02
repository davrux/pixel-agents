//! Join/leave OS notifications (MUMBLE-44, mumble.md 4.7): moves across our channel's edge are
//! coalesced over 600 ms and named (up to 4) or counted.

use std::time::Duration;

/// Coalescing window.
pub const COALESCE: Duration = Duration::from_millis(600);
/// More moves than this are counted instead of named.
pub const MAX_NAMED: usize = 4;
/// Title cap, UTF-16 units (the desktop clamp).
pub const TITLE_MAX: usize = 120;
/// Body cap, UTF-16 units.
pub const BODY_MAX: usize = 500;

/// A notification to raise (not silent; clicking it shows and focuses the window).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    /// Title.
    pub title: String,
    /// Body.
    pub body: String,
}

/// The pending moves.
#[derive(Debug, Clone, Default)]
pub struct AlertQueue {
    moves: Vec<(String, bool)>,
    deadline_ms: Option<u64>,
}

fn clamp_utf16(s: &str, max: usize) -> String {
    let mut n = 0;
    let mut out = String::new();
    for c in s.chars() {
        n += c.len_utf16();
        if n > max {
            break;
        }
        out.push(c);
    }
    out
}

impl AlertQueue {
    /// `queueAlert`: ignored while alerts are off; starts the window if none runs.
    pub fn queue(&mut self, name: &str, joined: bool, enabled: bool, now_ms: u64) {
        if !enabled {
            return;
        }
        self.moves.push((
            if name.is_empty() { "Someone" } else { name }.to_owned(),
            joined,
        ));
        if self.deadline_ms.is_none() {
            self.deadline_ms = Some(now_ms + COALESCE.as_millis() as u64);
        }
    }

    /// Drops everything pending (sync, our own move, alerts off, disconnect).
    pub fn clear(&mut self) {
        self.moves.clear();
        self.deadline_ms = None;
    }

    /// When the window ends, for the scheduler (`None` = nothing pending).
    pub fn deadline_ms(&self) -> Option<u64> {
        self.deadline_ms
    }

    /// Flushes if the window has ended. Dropped when alerts are off or we are not connected.
    pub fn poll(
        &mut self,
        now_ms: u64,
        connected: bool,
        enabled: bool,
        channel_name: &str,
    ) -> Option<Notification> {
        if self.deadline_ms.is_none_or(|d| now_ms < d) {
            return None;
        }
        let moves = std::mem::take(&mut self.moves);
        self.deadline_ms = None;
        if moves.is_empty() || !enabled || !connected {
            return None;
        }
        let title = if channel_name.is_empty() {
            "Mumble".to_owned()
        } else {
            format!("Mumble · {channel_name}")
        };
        let body = if moves.len() <= MAX_NAMED {
            moves
                .iter()
                .map(|(n, j)| format!("{n} {}", if *j { "joined" } else { "left" }))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            let j = moves.iter().filter(|m| m.1).count();
            let l = moves.len() - j;
            let mut parts = Vec::new();
            if j > 0 {
                parts.push(format!("{j} joined"));
            }
            if l > 0 {
                parts.push(format!("{l} left"));
            }
            parts.join(", ")
        };
        Some(Notification {
            title: clamp_utf16(&title, TITLE_MAX),
            body: clamp_utf16(&body, BODY_MAX),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mumble_44_named_counted_and_dropped() {
        let mut q = AlertQueue::default();
        q.queue("ann", true, true, 1000);
        q.queue("", false, true, 1200);
        assert_eq!(q.deadline_ms(), Some(1600));
        assert!(q.poll(1599, true, true, "Lobby").is_none());
        let n = q.poll(1600, true, true, "Lobby").unwrap();
        assert_eq!(n.title, "Mumble · Lobby");
        assert_eq!(n.body, "ann joined\nSomeone left");
        assert_eq!(q.deadline_ms(), None);

        for i in 0..5 {
            q.queue(&format!("u{i}"), i < 3, true, 0);
        }
        assert_eq!(q.poll(600, true, true, "").unwrap().title, "Mumble");
        for _ in 0..5 {
            q.queue("x", true, true, 0);
        }
        assert_eq!(q.poll(600, true, true, "").unwrap().body, "5 joined");

        q.queue("x", true, true, 0);
        assert!(q.poll(600, false, true, "").is_none(), "disconnected drops");
        q.queue("x", true, false, 0);
        assert_eq!(q.deadline_ms(), None, "alerts off ignores");
    }

    #[test]
    fn mumble_44_clamps() {
        let mut q = AlertQueue::default();
        q.queue(&"a".repeat(900), true, true, 0);
        let n = q.poll(600, true, true, &"c".repeat(300)).unwrap();
        assert_eq!(n.title.encode_utf16().count(), TITLE_MAX);
        assert_eq!(n.body.encode_utf16().count(), BODY_MAX);
    }
}
