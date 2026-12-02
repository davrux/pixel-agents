//! UI-22: the loading overlay's model (`ui/loadingOverlay.ts`): a bar and a note line.

use pa_shared::js::math_round;

/// Progress of the loading phase.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadingProgress {
    done: u32,
    total: u32,
    note: String,
    finished: bool,
}

impl Default for LoadingProgress {
    /// Nothing announced yet: the scene's `Expect(5)` is what `showLoadingOverlay(title, 5)` is,
    /// and counting five here as well would stop the bar at half.
    fn default() -> Self {
        LoadingProgress {
            done: 0,
            total: 0,
            note: String::new(),
            finished: false,
        }
    }
}

impl LoadingProgress {
    /// `showLoadingOverlay(title, expected)`: `total = max(1, expected)`.
    pub fn new(expected: u32) -> LoadingProgress {
        LoadingProgress {
            done: 0,
            total: expected.max(1),
            note: String::new(),
            finished: false,
        }
    }
    /// `expect(n)`: announces `n` more steps.
    pub fn expect(&mut self, n: u32) {
        self.total = self.total.saturating_add(n);
    }
    /// `advance(label?)`: one step done; `label` replaces the note.
    pub fn advance(&mut self, label: Option<&str>) {
        self.done = self.done.saturating_add(1);
        if let Some(l) = label {
            l.clone_into(&mut self.note);
        }
    }
    /// `say(label)`: the note only.
    pub fn say(&mut self, label: &str) {
        label.clone_into(&mut self.note);
    }
    /// `finish()`, idempotent: the bar is full.
    pub fn finish(&mut self) {
        self.done = self.total;
        self.finished = true;
    }
    /// `min(100, round(done / total * 100))`.
    pub fn percent(&self) -> u32 {
        let p = math_round(f64::from(self.done) / f64::from(self.total.max(1)) * 100.0);
        p.clamp(0.0, 100.0) as u32
    }
    /// The line under the bar.
    pub fn note(&self) -> &str {
        &self.note
    }
    /// Whether `finish` ran.
    pub fn is_finished(&self) -> bool {
        self.finished
    }
}

/// What the scene reports while the world loads.
#[derive(Debug, Clone, PartialEq)]
pub enum LoadingEvent {
    /// `expect(n)`.
    Expect(u32),
    /// `advance(label?)`.
    Advance(Option<String>),
    /// `say(label)`.
    Say(String),
    /// `finish()`.
    Finish,
}
