//! Who is online and where — a port of `server/src/presence.ts`. The world reports joins and
//! leaves; every change emits [`ControlEvent::Presence`]. An entry is deleted when its account's
//! last session leaves, so the map is bounded by who is connected.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::Serialize;

use crate::bus::{ControlBus, ControlEvent};

#[derive(Clone, Debug)]
struct Entry {
    zone: String,
    name: String,
    sessions: u32,
    voice: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Online {
    pub user_id: String,
    pub zone: String,
    pub name: String,
    pub voice: String,
}

#[derive(Default)]
pub struct Presence(Mutex<HashMap<String, Entry>>);

impl Presence {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A session joined `zone` (it becomes the account's current zone).
    pub fn join(&self, bus: &ControlBus, user_id: &str, zone: &str, name: &str) {
        if user_id.is_empty() {
            return;
        }
        {
            let mut m = self.map();
            let e = m.entry(user_id.to_owned()).or_insert(Entry {
                zone: String::new(),
                name: String::new(),
                sessions: 0,
                voice: String::new(),
            });
            e.zone = zone.to_owned();
            e.name = name.to_owned();
            e.sessions += 1;
        }
        bus.emit(ControlEvent::Presence);
    }

    /// The Mumble channel the account's desktop app last reported.
    pub fn set_voice(&self, bus: &ControlBus, user_id: &str, voice: &str) {
        {
            let mut m = self.map();
            let Some(e) = m.get_mut(user_id).filter(|e| e.voice != voice) else {
                return;
            };
            e.voice = voice.to_owned();
        }
        bus.emit(ControlEvent::Presence);
    }

    /// A session left; the account goes when its last session does.
    pub fn leave(&self, bus: &ControlBus, user_id: &str) {
        {
            let mut m = self.map();
            let Some(e) = m.get_mut(user_id) else { return };
            e.sessions = e.sessions.saturating_sub(1);
            if e.sessions == 0 {
                m.remove(user_id);
            }
        }
        bus.emit(ControlEvent::Presence);
    }

    pub fn zone_of(&self, user_id: &str) -> Option<String> {
        self.map().get(user_id).map(|e| e.zone.clone())
    }

    pub fn list(&self) -> Vec<Online> {
        let mut v: Vec<Online> = self
            .map()
            .iter()
            .map(|(u, e)| Online {
                user_id: u.clone(),
                zone: e.zone.clone(),
                name: e.name.clone(),
                voice: e.voice.clone(),
            })
            .collect();
        v.sort_by(|a, b| a.user_id.cmp(&b.user_id));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_count_and_the_last_leave_removes() {
        let bus = ControlBus::default();
        let mut rx = bus.subscribe();
        let p = Presence::default();
        p.join(&bus, "ann", "uponu", "Ann");
        p.join(&bus, "ann", "race", "Ann");
        assert_eq!(p.zone_of("ann").as_deref(), Some("race"));
        p.leave(&bus, "ann");
        assert_eq!(p.list().len(), 1);
        p.leave(&bus, "ann");
        assert!(p.list().is_empty());
        assert_eq!(rx.try_recv().unwrap(), ControlEvent::Presence);
    }
}
