//! The wall clock and the local time zone, as traits, so every date the TimeTracking client
//! writes can be pinned to an instant and a zone (`Date` and `Intl` in the TypeScript).

use std::sync::atomic::{AtomicI64, Ordering};

use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

/// Epoch milliseconds, `Date.now()`.
pub trait Clock: Send + Sync {
    /// The current instant, ms since the epoch.
    fn now_ms(&self) -> i64;
}

/// The system clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
    }
}

/// A clock a test moves by hand.
#[derive(Debug, Default)]
pub struct ManualClock(AtomicI64);

impl ManualClock {
    /// A clock at `ms`.
    pub fn new(ms: i64) -> ManualClock {
        ManualClock(AtomicI64::new(ms))
    }
    /// Sets the instant.
    pub fn set(&self, ms: i64) {
        self.0.store(ms, Ordering::SeqCst);
    }
    /// Moves it forward.
    pub fn advance(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// Broken-down local time (`getFullYear()` and friends).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Civil {
    /// Year (not padded: `getFullYear()` is a number).
    pub year: i32,
    /// 1-12.
    pub month: u32,
    /// 1-31.
    pub day: u32,
    /// 0-23.
    pub hour: u32,
    /// 0-59.
    pub minute: u32,
    /// 0-59.
    pub second: u32,
}

/// A local time zone: what `Date`'s local getters and `Intl.DateTimeFormat().resolvedOptions()`
/// answer.
pub trait Zone: Send + Sync {
    /// The IANA name (`Europe/Berlin`), `UTC` when the zone has none.
    fn name(&self) -> String;
    /// UTC offset in seconds at the instant (`-getTimezoneOffset() * 60`).
    fn offset_secs(&self, ms: i64) -> i32;
    /// Local fields at the instant.
    fn civil(&self, ms: i64) -> Civil;
    /// `d.setHours(0, 0, 0, 0)`: the first instant of the local day (a midnight that does not
    /// exist moves forward, as `Date` does).
    fn start_of_day(&self, ms: i64) -> i64;
    /// `d.setHours(h, m, s, 0)` on the local day of `ms`.
    fn at_local_time(&self, ms: i64, hour: u32, minute: u32, second: u32) -> i64;
    /// Reads `naive_ms` (local wall-clock fields written as if they were UTC) as a local time:
    /// the instant `new Date(y, m, d, h, mi, s, ms)` gives, with the earlier reading of an
    /// ambiguous time and the later one of a skipped time.
    fn local_to_ms(&self, naive_ms: i64) -> i64;
}

/// A [`Zone`] on jiff's time zone database.
#[derive(Debug, Clone)]
pub struct JiffZone {
    tz: TimeZone,
    name: String,
}

impl JiffZone {
    /// The system's zone, `UTC` by name when it has none.
    pub fn system() -> JiffZone {
        let tz = TimeZone::system();
        let name = tz.iana_name().unwrap_or("UTC").to_owned();
        JiffZone { tz, name }
    }

    /// A zone by IANA name; `None` when unknown.
    pub fn named(name: &str) -> Option<JiffZone> {
        let tz = TimeZone::get(name).ok()?;
        Some(JiffZone {
            tz,
            name: name.to_owned(),
        })
    }

    /// UTC.
    pub fn utc() -> JiffZone {
        JiffZone {
            tz: TimeZone::UTC,
            name: "UTC".to_owned(),
        }
    }

    fn zoned(&self, ms: i64) -> ZonedDateTime {
        Timestamp::from_millisecond(ms)
            .unwrap_or(Timestamp::UNIX_EPOCH)
            .to_zoned_datetime(self.tz.clone())
    }
}

fn ms_of(z: &ZonedDateTime) -> i64 {
    z.timestamp().as_millisecond()
}

impl Zone for JiffZone {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn offset_secs(&self, ms: i64) -> i32 {
        self.zoned(ms).offset().seconds()
    }

    fn civil(&self, ms: i64) -> Civil {
        let z = self.zoned(ms);
        Civil {
            year: i32::from(z.year()),
            month: z.month().unsigned_abs().into(),
            day: z.day().unsigned_abs().into(),
            hour: z.hour().unsigned_abs().into(),
            minute: z.minute().unsigned_abs().into(),
            second: z.second().unsigned_abs().into(),
        }
    }

    fn start_of_day(&self, ms: i64) -> i64 {
        self.zoned(ms).start_of_day().map_or(ms, |z| ms_of(&z))
    }

    fn at_local_time(&self, ms: i64, hour: u32, minute: u32, second: u32) -> i64 {
        let z = self.zoned(ms);
        let dt = DateTime::new(
            z.year(),
            z.month(),
            z.day(),
            i8::try_from(hour).unwrap_or(0),
            i8::try_from(minute).unwrap_or(0),
            i8::try_from(second).unwrap_or(0),
            0,
        );
        match dt.and_then(|d| self.tz.to_ambiguous_timestamp(d).compatible()) {
            Ok(t) => t.as_millisecond(),
            Err(_) => ms,
        }
    }

    fn local_to_ms(&self, naive_ms: i64) -> i64 {
        let Ok(t) = Timestamp::from_millisecond(naive_ms) else {
            return naive_ms;
        };
        let naive = TimeZone::UTC.to_datetime(t);
        match self.tz.to_ambiguous_timestamp(naive).compatible() {
            Ok(t) => t.as_millisecond(),
            Err(_) => naive_ms,
        }
    }
}
