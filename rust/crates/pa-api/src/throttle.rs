//! A sliding-window failure throttle for online guessing — a port of `server/src/throttle.ts`
//! (zone and meeting-room passwords, keyed like `zone:<id>:<userId>`). In memory, per process,
//! bounded: past 10 000 keys the map is cleared rather than grown.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MAX_FAILS: u32 = 10;
const WINDOW: Duration = Duration::from_secs(60);
const MAX_KEYS: usize = 10_000;

#[derive(Default)]
pub struct Throttle {
    fails: Mutex<HashMap<String, (u32, Instant)>>,
}

impl Throttle {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, (u32, Instant)>> {
        self.fails.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// True when `key` hit the limit and is still cooling down.
    pub fn is_throttled(&self, key: &str) -> bool {
        let mut m = self.map();
        match m.get(key) {
            Some(&(_, until)) if Instant::now() > until => {
                m.remove(key);
                false
            }
            Some(&(n, _)) => n >= MAX_FAILS,
            None => false,
        }
    }

    pub fn note_fail(&self, key: &str) {
        let mut m = self.map();
        if m.len() > MAX_KEYS {
            m.clear();
        }
        let now = Instant::now();
        let e = m.entry(key.to_owned()).or_insert((0, now));
        if now > e.1 {
            e.0 = 0;
        }
        e.0 += 1;
        e.1 = now + WINDOW;
    }

    pub fn clear(&self, key: &str) {
        self.map().remove(key);
    }
}
