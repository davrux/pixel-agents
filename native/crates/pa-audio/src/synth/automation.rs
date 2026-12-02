//! A tiny `AudioParam` timeline: `setValueAtTime`, `linearRampToValueAtTime` and
//! `exponentialRampToValueAtTime`, with the Web Audio semantics the engine sounds depend on.
//!
//! The one that matters: **a ramp starts at the previous event, not at "now"**. The engine's
//! `update()` schedules a 60 ms ramp every frame, so in steady state the parameter follows the
//! polyline through the (time + 60 ms, target) points, lagging the target by one ramp; and after
//! a silent gap, the first ramp starts back at the last event. Both are reproduced by keeping the
//! events in a list and interpolating between the neighbours of each sample's time.
//!
//! Capacity is fixed at construction so that pushing an event on the audio thread never
//! allocates; when the list is full the oldest settled event is dropped.

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Set,
    Linear,
    Exponential,
}

#[derive(Debug, Clone, Copy)]
struct Event {
    time: f64,
    value: f32,
    kind: Kind,
}

/// One parameter's event list. `value_at` must be called with non-decreasing times (a render
/// cursor), which lets it discard events the cursor has passed.
#[derive(Debug, Clone)]
pub struct Param {
    default: f32,
    events: Vec<Event>,
}

impl Param {
    /// A parameter holding `default` until something is scheduled.
    pub fn new(default: f32, capacity: usize) -> Self {
        Self {
            default,
            events: Vec::with_capacity(capacity.max(4)),
        }
    }

    /// Forgets every event and goes back to `default`, keeping the allocation (a restart on the
    /// audio thread must not allocate).
    pub fn reset(&mut self, default: f32) {
        self.default = default;
        self.events.clear();
    }

    /// `param.value = v` (= `setValueAtTime(v, currentTime)`).
    pub fn set_value_at(&mut self, time: f64, value: f32) {
        self.insert(Event {
            time,
            value,
            kind: Kind::Set,
        });
    }

    /// `linearRampToValueAtTime(value, time)`.
    pub fn linear_ramp_to(&mut self, time: f64, value: f32) {
        self.insert(Event {
            time,
            value,
            kind: Kind::Linear,
        });
    }

    /// `exponentialRampToValueAtTime(value, time)`.
    pub fn exponential_ramp_to(&mut self, time: f64, value: f32) {
        self.insert(Event {
            time,
            value,
            kind: Kind::Exponential,
        });
    }

    fn insert(&mut self, e: Event) {
        // Events are kept sorted by time; an equal time and kind replaces (as the browser does).
        let mut pos = self.events.len();
        while pos > 0 && self.events[pos - 1].time > e.time {
            pos -= 1;
        }
        if pos > 0 && self.events[pos - 1].time == e.time && self.events[pos - 1].kind == e.kind {
            self.events[pos - 1] = e;
            return;
        }
        if self.events.len() == self.events.capacity() {
            // Full: the oldest event is the one least able to matter.
            self.events.remove(0);
            pos = pos.saturating_sub(1);
        }
        self.events.insert(pos, e);
    }

    /// The value at `time`.
    pub fn value_at(&mut self, time: f64) -> f32 {
        // Drop events strictly before the last one at or before `time`: they can no longer be
        // the start of a ramp.
        let mut last_le = None;
        for (i, e) in self.events.iter().enumerate() {
            if e.time <= time {
                last_le = Some(i);
            } else {
                break;
            }
        }
        if let Some(i) = last_le.filter(|&i| i > 0) {
            self.events.drain(..i);
            last_le = Some(0);
        }
        let next = self.events.iter().position(|e| e.time > time);
        let prev = last_le.map(|i| self.events[i]);
        match (prev, next.map(|i| self.events[i])) {
            (None, None) => self.default,
            // Before the first event, even a ramp holds the default.
            (None, Some(_)) => self.default,
            (Some(p), None) => p.value,
            (Some(p), Some(n)) => match n.kind {
                Kind::Set => p.value,
                Kind::Linear => {
                    let span = n.time - p.time;
                    if span <= 0.0 {
                        n.value
                    } else {
                        let x = ((time - p.time) / span) as f32;
                        p.value + x * (n.value - p.value)
                    }
                }
                Kind::Exponential => {
                    let span = n.time - p.time;
                    if span <= 0.0 || p.value * n.value <= 0.0 {
                        p.value
                    } else {
                        let x = (time - p.time) / span;
                        (f64::from(p.value) * (f64::from(n.value) / f64::from(p.value)).powf(x))
                            as f32
                    }
                }
            },
        }
    }

    /// Events currently held (for the no-growth test).
    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// No events scheduled.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linear_ramp_starts_at_the_previous_event() {
        let mut p = Param::new(0.0, 16);
        p.set_value_at(0.0, 58.0);
        // First update only at t = 1.0: the ramp spans [0, 1.06].
        p.linear_ramp_to(1.06, 190.0);
        let v = p.value_at(0.53);
        assert!((v - (58.0 + 0.5 * 132.0)).abs() < 1e-3, "{v}");
    }

    #[test]
    fn chained_ramps_follow_the_polyline() {
        let mut p = Param::new(0.0, 16);
        p.set_value_at(0.0, 0.0);
        p.linear_ramp_to(0.06, 1.0);
        p.linear_ramp_to(0.076, 0.0);
        assert!((p.value_at(0.06) - 1.0).abs() < 1e-6);
        assert!((p.value_at(0.068) - 0.5).abs() < 1e-5);
        assert_eq!(p.value_at(0.5), 0.0);
    }

    #[test]
    fn exponential_ramp_reaches_its_target() {
        let mut p = Param::new(1.0, 16);
        p.set_value_at(0.1, 0.5);
        p.exponential_ramp_to(0.2, 0.001);
        assert_eq!(p.value_at(0.1), 0.5);
        // Halfway the value is the geometric mean of the two ends.
        let mid = p.value_at(0.15);
        assert!((mid - (0.5f32 * 0.001).sqrt()).abs() < 1e-5, "{mid}");
        assert!((p.value_at(0.2) - 0.001).abs() < 1e-6);
        // Before the first event: the default.
        let mut q = Param::new(1.0, 16);
        q.set_value_at(0.1, 0.5);
        assert_eq!(q.value_at(0.05), 1.0);
    }

    #[test]
    fn the_list_is_bounded() {
        let mut p = Param::new(0.0, 8);
        let cap = p.events.capacity();
        for i in 0..1000 {
            p.linear_ramp_to(i as f64 * 0.01 + 0.06, i as f32);
            p.value_at(i as f64 * 0.01);
        }
        assert!(p.len() <= cap);
        assert_eq!(
            p.events.capacity(),
            cap,
            "no reallocation on the audio thread"
        );
    }
}
