//! `shared/src/office/engine/talkingObjects.ts`: placements that speak — the hour when it turns
//! (Europe/Berlin wall clock), and a quote from a shuffled deck on each piece's own 20-60 minute
//! wait. The engine only says WHAT and WHERE; the room broadcasts.

use std::collections::HashMap;

use pa_world::layout::{Action, PlacedFurniture};

use crate::layout::furniture_catalog::{FurnitureCatalog, effective_action, entry_for};
use crate::rng::Rng;
use crate::tile_orientation::js_round;

/// `SpokenLine`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpokenLine {
    pub col: i32,
    pub row: i32,
    pub text: String,
    pub from: String,
}

/// `speakerName`: the placement's own name, else the catalog label, else a generic one.
pub fn speaker_name(f: &PlacedFurniture, cat: &FurnitureCatalog) -> String {
    let named = f.name.as_deref().map(str::trim).unwrap_or("");
    if !named.is_empty() {
        return named.to_owned();
    }
    let label = entry_for(cat, f)
        .map(|e| e.base.label.trim().to_owned())
        .unwrap_or_default();
    if label.is_empty() {
        "Talking object".to_owned()
    } else {
        label
    }
}

pub const ANNOUNCE_TIMEZONE: &str = "Europe/Berlin";

/// Days since 1970-01-01 → (year, month, day) — Howard Hinnant's `civil_from_days`.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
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

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The UTC ms of the last Sunday of `month` at 01:00 UTC — when EU summer time switches.
fn eu_switch_ms(year: i64, month: u32) -> i64 {
    let last = days_from_civil(year, month, 31);
    let weekday = (last + 4).rem_euclid(7); // 0 = Sunday (1970-01-01 was a Thursday)
    (last - weekday) * 86_400_000 + 3_600_000
}

/// Europe/Berlin's offset from UTC at `now_ms`: CET (+1) or CEST (+2), by the EU rule.
fn berlin_offset_ms(now_ms: i64) -> i64 {
    let (year, _, _) = civil_from_days(now_ms.div_euclid(86_400_000));
    let summer = now_ms >= eu_switch_ms(year, 3) && now_ms < eu_switch_ms(year, 10);
    if summer { 7_200_000 } else { 3_600_000 }
}

/// `announceClock`: the Berlin wall clock's (year, month, day, hour).
fn announce_clock(now_ms: f64) -> (i64, u32, u32, u32) {
    let ms = now_ms.floor() as i64;
    let local = ms + berlin_offset_ms(ms);
    let (y, m, d) = civil_from_days(local.div_euclid(86_400_000));
    let hour = (local.rem_euclid(86_400_000) / 3_600_000) as u32;
    (y, m, d, hour)
}

/// `hourText`.
pub fn hour_text(now_ms: f64) -> String {
    let h = announce_clock(now_ms).3;
    format!("{h} UHR, {h} UHR !!!")
}

/// `hourStamp`: YYYYMMDDHH of the Berlin wall clock.
pub fn hour_stamp(now_ms: f64) -> i64 {
    let (y, m, d, h) = announce_clock(now_ms);
    ((y * 100 + m as i64) * 100 + d as i64) * 100 + h as i64
}

/// `announceDue`: a room's first tick ADOPTS the hour instead of announcing it.
pub fn announce_due(now_ms: f64, last_stamp: Option<i64>) -> (bool, i64) {
    let stamp = hour_stamp(now_ms);
    (last_stamp.is_some_and(|l| l != stamp), stamp)
}

/// `talkingObjects`: the placements whose effective action is `talkingObject`.
pub fn talking_objects(furniture: &[PlacedFurniture], cat: &FurnitureCatalog) -> Vec<PlacedFurniture> {
    furniture
        .iter()
        .filter(|f| {
            let e = entry_for(cat, f);
            matches!(effective_action(f, e.as_ref()), Some(Action::TalkingObject))
        })
        .cloned()
        .collect()
}

/// `hourChimes`.
pub fn hour_chimes(talkers: &[PlacedFurniture], now_ms: f64, cat: &FurnitureCatalog) -> Vec<SpokenLine> {
    let text = hour_text(now_ms);
    talkers
        .iter()
        .map(|f| SpokenLine {
            col: f.col,
            row: f.row,
            text: text.clone(),
            from: speaker_name(f, cat),
        })
        .collect()
}

pub const QUOTE_MIN_MS: f64 = 20.0 * 60_000.0;
pub const QUOTE_MAX_MS: f64 = 60.0 * 60_000.0;

/// `quoteDelayMs`.
pub fn quote_delay_ms(rnd: f64) -> f64 {
    let r = rnd.clamp(0.0, 1.0);
    js_round(QUOTE_MIN_MS + r * (QUOTE_MAX_MS - QUOTE_MIN_MS))
}

/// `shuffled`: Fisher-Yates, robust to an `rnd` that returns 1.
pub fn shuffled<T: Clone>(items: &[T], rng: &mut Rng) -> Vec<T> {
    let mut out = items.to_vec();
    let n = out.len();
    for i in 0..n.saturating_sub(1) {
        let span = n - i;
        let j = i + ((rng.random() * span as f64).floor().max(0.0) as usize).min(span - 1);
        out.swap(i, j);
    }
    out
}

/// `QuoteDeck`: every quote once before any repeats, and no repeat across a reshuffle.
#[derive(Debug, Default)]
pub struct QuoteDeck {
    quotes: Vec<String>,
    deck: Vec<String>,
    next: usize,
    last: Option<String>,
}

impl QuoteDeck {
    pub fn new(quotes: &[String], rng: &mut Rng) -> QuoteDeck {
        QuoteDeck {
            quotes: quotes.to_vec(),
            deck: shuffled(quotes, rng),
            next: 0,
            last: None,
        }
    }

    pub fn size(&self) -> usize {
        self.quotes.len()
    }

    pub fn draw(&mut self, rng: &mut Rng) -> Option<String> {
        let n = self.deck.len();
        if n == 0 {
            return None;
        }
        if self.next >= n {
            self.deck = shuffled(&self.quotes, rng);
            self.next = 0;
            if n > 1 && Some(&self.deck[0]) == self.last.as_ref() {
                let j = 1 + (n - 2).min((rng.random() * (n - 1) as f64).floor().max(0.0) as usize);
                self.deck.swap(0, j);
            }
        }
        let text = self.deck[self.next].clone();
        self.next += 1;
        self.last = Some(text.clone());
        Some(text)
    }
}

/// `QuoteSchedule`: per talker uid, when it says its next quote.
#[derive(Debug)]
pub struct QuoteSchedule {
    deck: QuoteDeck,
    rng: Rng,
    due_at: HashMap<String, f64>,
}

impl Default for QuoteSchedule {
    fn default() -> Self {
        QuoteSchedule::new(Rng::seeded(0x9007e5))
    }
}

impl QuoteSchedule {
    pub fn new(rng: Rng) -> QuoteSchedule {
        QuoteSchedule {
            deck: QuoteDeck::default(),
            rng,
            due_at: HashMap::new(),
        }
    }

    /// `setQuotes`: a new pool (and optionally a new random source).
    pub fn set_quotes(&mut self, quotes: &[String], rng: Option<Rng>) {
        if let Some(r) = rng {
            self.rng = r;
        }
        self.deck = QuoteDeck::new(quotes, &mut self.rng);
    }

    /// `chimes`: a talker's first sighting only schedules; a due one speaks and reschedules.
    pub fn chimes(&mut self, talkers: &[PlacedFurniture], now_ms: f64, cat: &FurnitureCatalog) -> Vec<SpokenLine> {
        let mut out = Vec::new();
        if self.deck.size() == 0 {
            return out;
        }
        for f in talkers {
            match self.due_at.get(&f.uid).copied() {
                None => {
                    let d = quote_delay_ms(self.rng.random());
                    self.due_at.insert(f.uid.clone(), now_ms + d);
                    continue;
                }
                Some(due) if now_ms < due => continue,
                Some(_) => {}
            }
            let d = quote_delay_ms(self.rng.random());
            self.due_at.insert(f.uid.clone(), now_ms + d);
            if let Some(text) = self.deck.draw(&mut self.rng) {
                out.push(SpokenLine {
                    col: f.col,
                    row: f.row,
                    text,
                    from: speaker_name(f, cat),
                });
            }
        }
        out
    }

    /// `prune`: forget talkers that are no longer placed.
    pub fn prune(&mut self, live: &std::collections::HashSet<String>) {
        self.due_at.retain(|uid, _| live.contains(uid));
    }

    pub fn scheduled(&self, uid: &str) -> Option<f64> {
        self.due_at.get(uid).copied()
    }
}
