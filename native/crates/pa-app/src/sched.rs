//! Hidden-window detection by redraw backpressure (D10) and the 4 Hz coalescing that goes with it.
//!
//! winit reports occlusion on macOS and X11 but not on Wayland or Windows, and a Wayland
//! compositor stops sending frame callbacks to a surface nobody can see: a redraw we asked for is
//! then simply never delivered. So "I asked for a redraw and it did not come within a second" is
//! taken to mean hidden, and everything that would arm an animation deadline stops until a redraw,
//! an input event or a focus change proves otherwise. The state machine is pure (no window, no
//! clock of its own) so it is tested with a fake clock; `window.rs` feeds it the real events.

use std::time::{Duration, Instant};

/// A requested redraw not delivered within this long means the window is hidden.
pub const BACKPRESSURE_TIMEOUT: Duration = Duration::from_secs(1);
/// While hidden, patches are still applied (a chime must still fire) but no more often than this.
pub const HIDDEN_COALESCE: Duration = Duration::from_millis(250);

/// Whether the window can be seen, from three independent sources.
#[derive(Debug, Clone, Default)]
pub struct Backpressure {
    requested_at: Option<Instant>,
    occluded: bool,
    minimised: bool,
    inferred: bool,
}

impl Backpressure {
    /// A fresh state: visible.
    pub fn new() -> Self {
        Self::default()
    }

    /// The loop asked the window for a redraw (`Window::request_redraw`). Only the first request
    /// since the last delivery starts the clock: asking again does not postpone the verdict.
    pub fn redraw_requested(&mut self, now: Instant) {
        if self.requested_at.is_none() {
            self.requested_at = Some(now);
        }
    }

    /// `WindowEvent::RedrawRequested` arrived: the compositor is showing us.
    pub fn redraw_delivered(&mut self) {
        self.requested_at = None;
        self.inferred = false;
    }

    /// Any input, focus or visibility event: the window is evidently reachable. The verdict is
    /// lifted; whether a redraw then follows is the caller's business (it asks for one, and if that
    /// is not delivered either the clock starts again).
    pub fn proof_of_life(&mut self) {
        self.inferred = false;
        self.requested_at = None;
    }

    /// `WindowEvent::Occluded` (where the platform reports it).
    pub fn set_occluded(&mut self, occluded: bool) {
        self.occluded = occluded;
        if !occluded {
            self.proof_of_life();
        }
    }

    /// The window is minimised (`Window::is_minimized`, or a zero-sized resize).
    pub fn set_minimised(&mut self, minimised: bool) {
        self.minimised = minimised;
        if !minimised {
            self.proof_of_life();
        }
    }

    /// Advances the verdict to `now`; returns whether the window counts as hidden.
    pub fn check(&mut self, now: Instant) -> bool {
        if let Some(t) = self.requested_at
            && now.saturating_duration_since(t) >= BACKPRESSURE_TIMEOUT
        {
            self.inferred = true;
            self.requested_at = None;
        }
        self.hidden()
    }

    /// Hidden by any of the three sources.
    pub fn hidden(&self) -> bool {
        self.occluded || self.minimised || self.inferred
    }

    /// Whether the verdict came from backpressure alone (the platform said nothing).
    pub fn inferred(&self) -> bool {
        self.inferred
    }

    /// The one deadline a visible-looking window may arm for this machine: when an undelivered
    /// redraw becomes a verdict. `None` when nothing is outstanding.
    pub fn deadline(&self) -> Option<Instant> {
        self.requested_at.map(|t| t + BACKPRESSURE_TIMEOUT)
    }
}

/// Applies at most one batch of events per [`HIDDEN_COALESCE`] while hidden.
#[derive(Debug, Clone, Default)]
pub struct Coalescer {
    last: Option<Instant>,
}

impl Coalescer {
    /// A fresh coalescer.
    pub fn new() -> Self {
        Self::default()
    }

    /// `Ok(())` when the mailbox may be drained now (and records it), else the instant it may be.
    /// While visible everything is drained at once.
    pub fn admit(&mut self, now: Instant, hidden: bool) -> Result<(), Instant> {
        if !hidden {
            self.last = Some(now);
            return Ok(());
        }
        match self.last {
            Some(t) if now.saturating_duration_since(t) < HIDDEN_COALESCE => {
                Err(t + HIDDEN_COALESCE)
            }
            _ => {
                self.last = Some(now);
                Ok(())
            }
        }
    }
}

/// What a wake does first, shared by the windowed loop (`App::wake_cycle`) and the headless
/// `Driver`, so the resource oracle exercises the same visibility and coalescing decision the
/// shipped window runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// Hidden and drained less than [`HIDDEN_COALESCE`] ago: do nothing until this instant.
    Defer(Instant),
    /// Proceed; `hidden` says whether to skip the frame and arm no animation deadline.
    Run {
        /// The window counts as hidden.
        hidden: bool,
    },
}

/// Advances the hidden verdict to `now` and decides whether this wake may do work.
pub fn gate(bp: &mut Backpressure, co: &mut Coalescer, now: Instant) -> Gate {
    let hidden = bp.check(now);
    match co.admit(now, hidden) {
        Ok(()) => Gate::Run { hidden },
        Err(at) => Gate::Defer(at),
    }
}

/// The earlier of two optional instants.
pub fn earliest(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, None) => a,
        (None, b) => b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn an_undelivered_redraw_is_hidden_after_a_second_and_input_lifts_it() {
        let t0 = Instant::now();
        let mut b = Backpressure::new();
        assert!(!b.check(t0));
        b.redraw_requested(t0);
        assert_eq!(b.deadline(), Some(t(t0, 1000)));
        assert!(!b.check(t(t0, 999)));
        assert!(b.check(t(t0, 1000)), "a second without the redraw");
        assert!(b.inferred());
        // Asking again changes nothing while hidden; an input event does.
        b.redraw_requested(t(t0, 1500));
        assert!(b.hidden());
        b.proof_of_life();
        assert!(!b.hidden());
    }

    #[test]
    fn a_delivered_redraw_clears_the_clock_and_a_second_request_does_not_postpone_the_first() {
        let t0 = Instant::now();
        let mut b = Backpressure::new();
        b.redraw_requested(t0);
        b.redraw_requested(t(t0, 900));
        assert!(
            b.check(t(t0, 1000)),
            "the clock started at the FIRST request"
        );
        let mut b = Backpressure::new();
        b.redraw_requested(t0);
        b.redraw_delivered();
        assert_eq!(b.deadline(), None);
        assert!(!b.check(t(t0, 5000)));
    }

    #[test]
    fn the_platform_sources_hide_without_a_timer() {
        let t0 = Instant::now();
        let mut b = Backpressure::new();
        b.set_occluded(true);
        assert!(b.hidden() && !b.inferred());
        b.set_occluded(false);
        assert!(!b.hidden());
        b.set_minimised(true);
        assert!(b.hidden());
        b.set_minimised(false);
        assert!(!b.check(t0));
    }

    #[test]
    fn gate_hides_a_window_whose_redraw_never_arrives_and_then_arms_nothing() {
        let t0 = Instant::now();
        let (mut bp, mut co) = (Backpressure::new(), Coalescer::new());
        assert_eq!(gate(&mut bp, &mut co, t0), Gate::Run { hidden: false });
        bp.redraw_requested(t0);
        assert_eq!(
            gate(&mut bp, &mut co, t(t0, 999)),
            Gate::Run { hidden: false }
        );
        // The verdict lands at 1 s, one ms after a visible drain, so it is coalesced first.
        assert_eq!(
            gate(&mut bp, &mut co, t(t0, 1000)),
            Gate::Defer(t(t0, 1249))
        );
        assert_eq!(
            gate(&mut bp, &mut co, t(t0, 1249)),
            Gate::Run { hidden: true }
        );
        assert_eq!(
            gate(&mut bp, &mut co, t(t0, 1300)),
            Gate::Defer(t(t0, 1499))
        );
        assert_eq!(bp.deadline(), None);
        bp.proof_of_life();
        assert_eq!(
            gate(&mut bp, &mut co, t(t0, 1110)),
            Gate::Run { hidden: false }
        );
    }

    #[test]
    fn hidden_windows_are_drained_at_4_hz_and_visible_ones_at_once() {
        let t0 = Instant::now();
        let mut c = Coalescer::new();
        assert_eq!(c.admit(t0, true), Ok(()));
        assert_eq!(c.admit(t(t0, 100), true), Err(t(t0, 250)));
        assert_eq!(c.admit(t(t0, 250), true), Ok(()));
        assert_eq!(c.admit(t(t0, 260), false), Ok(()), "visible: no coalescing");
    }
}
