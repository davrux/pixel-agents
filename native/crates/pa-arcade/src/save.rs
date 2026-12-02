//! The save broker (SCENE-72, ARCADE-28..31, 54): one pending load per game, an 8 s timeout that
//! resolves to "no save", a newer load for the same game superseding the older, and the size
//! rules of the put (a save over 4 MiB can never be stored, and one over the 12 MiB frame limit
//! costs the player the session, so it is never sent).
//!
//! Time is a parameter (`now_ms`), so every rule is testable under a fake clock.

use pa_wire::ClientMsg;
use std::collections::HashMap;
use std::time::Duration;

/// A pending load resolves to "no save" after this long.
pub const SAVE_LOAD_TIMEOUT: Duration = Duration::from_secs(8);

/// The server stores no save above this (`ARCADE_SAVE_MAX_BYTES`).
pub const SAVE_MAX_BYTES: usize = 4 * 1024 * 1024;

/// A load request: what to send and what it displaced.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadRequest {
    /// The broker's id for this load; resolved by [`SaveBroker::on_data`] or [`SaveBroker::tick`].
    pub id: u64,
    /// `arcadeSaveGet {game}`.
    pub msg: ClientMsg,
    /// The older load for the same game that this one replaced: it resolves to "no save" NOW.
    pub superseded: Option<u64>,
}

#[derive(Debug)]
struct Pending {
    id: u64,
    deadline_ms: f64,
}

/// Pending save loads, keyed by game id.
#[derive(Debug, Default)]
pub struct SaveBroker {
    pending: HashMap<String, Pending>,
    next: u64,
}

impl SaveBroker {
    /// Registers a load for `game` and returns what to send. A load already pending for the same
    /// game is superseded (its id comes back in [`LoadRequest::superseded`]).
    pub fn request(&mut self, game: &str, now_ms: f64) -> LoadRequest {
        self.next += 1;
        let id = self.next;
        let superseded = self
            .pending
            .insert(
                game.to_owned(),
                Pending {
                    id,
                    deadline_ms: now_ms + SAVE_LOAD_TIMEOUT.as_millis() as f64,
                },
            )
            .map(|p| p.id);
        LoadRequest {
            id,
            msg: ClientMsg::ArcadeSaveGet(game.to_owned()),
            superseded,
        }
    }

    /// An `arcadeSaveData` arrived; returns the load it resolves. A reply with nothing pending
    /// for that game (it came after the timeout, or the load was superseded) is dropped, as in
    /// the TypeScript. An empty body is "no save".
    pub fn on_data(&mut self, game: &str, data: Option<Vec<u8>>) -> Option<(u64, Option<Vec<u8>>)> {
        let p = self.pending.remove(game)?;
        Some((p.id, data.filter(|d| !d.is_empty())))
    }

    /// Expires loads older than [`SAVE_LOAD_TIMEOUT`]; each resolves to "no save".
    pub fn tick(&mut self, now_ms: f64) -> Vec<u64> {
        let mut expired: Vec<(u64, String)> = self
            .pending
            .iter()
            .filter(|(_, p)| now_ms >= p.deadline_ms)
            .map(|(g, p)| (p.id, g.clone()))
            .collect();
        expired.sort_unstable();
        for (_, g) in &expired {
            self.pending.remove(g);
        }
        expired.into_iter().map(|(id, _)| id).collect()
    }

    /// Forgets a load nobody is waiting for any more (the cabinet closed): a reply for it is then
    /// dropped. Returns whether it was pending.
    pub fn cancel(&mut self, id: u64) -> bool {
        let game = self
            .pending
            .iter()
            .find(|(_, p)| p.id == id)
            .map(|(g, _)| g.clone());
        game.is_some_and(|g| self.pending.remove(&g).is_some())
    }

    /// Whether a load for `game` is pending.
    pub fn is_pending(&self, game: &str) -> bool {
        self.pending.contains_key(game)
    }

    /// The earliest deadline, so the app can wake exactly then instead of polling.
    pub fn next_deadline_ms(&self) -> Option<f64> {
        self.pending
            .values()
            .map(|p| p.deadline_ms)
            .min_by(f64::total_cmp)
    }
}

/// `arcadeSavePut {game, data}`, or `None` when the save must not be sent: empty (the server
/// ignores it, and "nothing changed" is the helper's way of saying so) or over
/// [`SAVE_MAX_BYTES`] (ARCADE-54: it can never be stored, and over 12 MiB it closes the socket).
pub fn put_message(game: &str, data: Vec<u8>) -> Option<ClientMsg> {
    if data.is_empty() || data.len() > SAVE_MAX_BYTES {
        return None;
    }
    Some(ClientMsg::ArcadeSavePut {
        game: game.to_owned(),
        data,
    })
}

/// `arcadeSaveReset {game}`.
pub fn reset_message(game: &str) -> ClientMsg {
    ClientMsg::ArcadeSaveReset(game.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_out_to_no_save_after_8s_and_late_replies_are_dropped() {
        let mut b = SaveBroker::default();
        let r = b.request("keen", 1000.0);
        assert_eq!(r.msg, ClientMsg::ArcadeSaveGet("keen".into()));
        assert!(b.tick(8999.0).is_empty());
        assert_eq!(b.next_deadline_ms(), Some(9000.0));
        assert_eq!(b.tick(9000.0), vec![r.id]);
        assert!(!b.is_pending("keen"));
        assert_eq!(b.on_data("keen", Some(vec![1])), None, "late reply");
        assert!(b.tick(99999.0).is_empty(), "resolved once");
    }

    #[test]
    fn a_newer_load_supersedes_the_older_one_and_only_for_that_game() {
        let mut b = SaveBroker::default();
        let a = b.request("keen", 0.0);
        let other = b.request("doom", 0.0);
        let c = b.request("keen", 5000.0);
        assert_eq!(a.superseded, None);
        assert_eq!(c.superseded, Some(a.id));
        assert_eq!(other.superseded, None);
        // The newer load has its own clock.
        assert_eq!(b.tick(8000.0), vec![other.id]);
        assert_eq!(
            b.on_data("keen", Some(vec![9, 9])),
            Some((c.id, Some(vec![9, 9])))
        );
    }

    #[test]
    fn replies_resolve_by_game_and_empty_or_null_is_no_save() {
        let mut b = SaveBroker::default();
        let a = b.request("keen", 0.0);
        let d = b.request("doom", 0.0);
        assert_eq!(b.on_data("doom", None), Some((d.id, None)));
        assert_eq!(b.on_data("keen", Some(vec![])), Some((a.id, None)));
        assert_eq!(b.on_data("keen", Some(vec![1])), None, "resolved once");
    }

    #[test]
    fn cancel_makes_the_reply_unwanted() {
        let mut b = SaveBroker::default();
        let a = b.request("keen", 0.0);
        assert!(b.cancel(a.id));
        assert!(!b.cancel(a.id));
        assert_eq!(b.on_data("keen", Some(vec![1])), None);
        assert!(b.tick(1e9).is_empty());
    }

    #[test]
    fn put_sizes_arcade_54() {
        assert_eq!(put_message("g", vec![]), None);
        assert!(put_message("g", vec![0; SAVE_MAX_BYTES]).is_some());
        assert_eq!(put_message("g", vec![0; SAVE_MAX_BYTES + 1]), None);
        assert_eq!(
            put_message("g", vec![1, 2]),
            Some(ClientMsg::ArcadeSavePut {
                game: "g".into(),
                data: vec![1, 2]
            })
        );
        assert_eq!(reset_message("g"), ClientMsg::ArcadeSaveReset("g".into()));
    }
}
