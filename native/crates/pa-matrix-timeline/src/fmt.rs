//! The small formatters of the timeline (timeline.ts:44-135): relative times, day labels, byte
//! sizes, file sub-lines, the reaction key label and plain-text linkification. Pure functions,
//! pinned by `tests/fixtures/fmt.json` recorded from the TypeScript.

use pa_matrix_model::attach::{FileContent, is_playable_video};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 86_400_000;
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A wall-clock reading in some zone (the fields of a JavaScript `Date`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Civil {
    /// `getFullYear`.
    pub year: i32,
    /// `getMonth`, 0-11.
    pub month0: u32,
    /// `getDate`, 1-31.
    pub day: u32,
    /// `getHours`.
    pub hour: u32,
    /// `getMinutes`.
    pub minute: u32,
    /// `getDay`, 0 = Sunday.
    pub weekday: u32,
}

/// The reader's local time zone ("local calendar day", MATRIX-48).
pub trait LocalClock {
    /// The wall clock at `ts_ms` (milliseconds since the epoch).
    fn civil(&self, ts_ms: i64) -> Civil;
}

/// The system zone, DST included.
#[derive(Debug, Clone)]
pub struct SystemClock(jiff::tz::TimeZone);

impl SystemClock {
    /// The zone of this machine (UTC when it cannot be determined).
    pub fn new() -> SystemClock {
        SystemClock(jiff::tz::TimeZone::system())
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        SystemClock::new()
    }
}

fn civil_in(tz: &jiff::tz::TimeZone, ts_ms: i64) -> Civil {
    let ts = jiff::Timestamp::from_millisecond(ts_ms).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    let z = tz.to_datetime(ts);
    Civil {
        year: i32::from(z.year()),
        month0: u32::try_from(z.month() - 1).unwrap_or(0),
        day: u32::try_from(z.day()).unwrap_or(1),
        hour: u32::try_from(z.hour()).unwrap_or(0),
        minute: u32::try_from(z.minute()).unwrap_or(0),
        weekday: u32::from(z.weekday().to_sunday_zero_offset().unsigned_abs()),
    }
}

impl LocalClock for SystemClock {
    fn civil(&self, ts_ms: i64) -> Civil {
        civil_in(&self.0, ts_ms)
    }
}

/// A fixed offset from UTC, in minutes (tests, and hosts that resolved the offset themselves).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedOffset(pub i32);

impl LocalClock for FixedOffset {
    fn civil(&self, ts_ms: i64) -> Civil {
        let secs = (self.0 * 60).clamp(-93_599, 93_599);
        let tz = jiff::tz::Offset::from_seconds(secs)
            .map(jiff::tz::TimeZone::fixed)
            .unwrap_or(jiff::tz::TimeZone::UTC);
        civil_in(&tz, ts_ms)
    }
}

/// `now` (<60 s), `3m` (<1 h), `2h` (<24 h), `Mon 14:32` (<7 d), `12 Mar` otherwise.
pub fn fmt_relative(ts: i64, now: i64, clock: &dyn LocalClock) -> String {
    let diff = now - ts;
    if diff < MINUTE {
        return "now".to_owned();
    }
    if diff < HOUR {
        return format!("{}m", diff / MINUTE);
    }
    if diff < DAY {
        return format!("{}h", diff / HOUR);
    }
    let d = clock.civil(ts);
    if diff < 7 * DAY {
        return format!(
            "{} {:02}:{:02}",
            WEEKDAYS[d.weekday as usize % 7],
            d.hour,
            d.minute
        );
    }
    format!("{} {}", d.day, MONTHS[d.month0 as usize % 12])
}

fn same_day(a: Civil, b: Civil) -> bool {
    a.year == b.year && a.month0 == b.month0 && a.day == b.day
}

/// `Today` / `Yesterday` / `12 Mar` for the day separators. "Yesterday" is the day 24 hours before
/// `now`, exactly as the TypeScript computes it.
pub fn day_label(ts: i64, now: i64, clock: &dyn LocalClock) -> String {
    let d = clock.civil(ts);
    if same_day(d, clock.civil(now)) {
        return "Today".to_owned();
    }
    if same_day(d, clock.civil(now - DAY)) {
        return "Yesterday".to_owned();
    }
    format!("{} {}", d.day, MONTHS[d.month0 as usize % 12])
}

/// `340 B` / `12 KB` / `3.1 MB` (decimal units); `""` for a size that is not a positive number.
pub fn fmt_bytes(n: f64) -> String {
    if !n.is_finite() || n <= 0.0 {
        return String::new();
    }
    if n < 1000.0 {
        return format!("{} B", js_round(n));
    }
    let units = ["KB", "MB", "GB"];
    let mut v = n / 1000.0;
    let mut i = 0;
    while v >= 999.5 && i < units.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if v < 10.0 {
        format!("{} {}", to_fixed_1(v), units[i])
    } else {
        format!("{} {}", js_round(v), units[i])
    }
}

/// `Math.round`: halves go up.
fn js_round(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}

/// `Number.prototype.toFixed(1)` for a non-negative finite value. JavaScript rounds the exact binary
/// value and takes the larger candidate on a tie; ties exist only for odd multiples of a quarter
/// (`1.25`), where Rust's `{:.1}` would round to even.
fn to_fixed_1(v: f64) -> String {
    let quarters = v * 4.0;
    if quarters.fract() == 0.0 && quarters % 2.0 == 1.0 {
        let n = (v * 10.0).floor() as i64 + 1;
        return format!("{}.{}", n / 10, n % 10);
    }
    format!("{v:.1}")
}

/// The sub-line under a file chip: size, subtype, and what a click does.
pub fn describe_file(c: &FileContent) -> String {
    let mut parts: Vec<String> = Vec::new();
    let size = fmt_bytes(c.size);
    if !size.is_empty() {
        parts.push(size);
    }
    if let Some(sub) = mime_subtype(&c.mimetype)
        && sub != "octet-stream"
    {
        parts.push(sub.to_uppercase());
    }
    parts.push(
        if is_playable_video(c) {
            "click to play"
        } else {
            "click to save"
        }
        .to_owned(),
    );
    parts.join(" \u{b7} ")
}

fn is_word_plus(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-')
}

/// The subtype of `^[\w.+-]+\/([\w.+-]{1,24})$`, if the whole string is such a type.
pub fn mime_subtype(mime: &str) -> Option<&str> {
    let (head, sub) = mime.split_once('/')?;
    if head.is_empty() || !head.chars().all(is_word_plus) {
        return None;
    }
    let n = sub.chars().count();
    if n == 0 || n > 24 || !sub.chars().all(is_word_plus) {
        return None;
    }
    Some(sub)
}

/// How much of a reaction key is drawn: eight code points, then `…`.
pub fn reaction_label(key: &str) -> String {
    let mut it = key.chars();
    let head: String = it.by_ref().take(8).collect();
    if it.next().is_some() {
        format!("{head}\u{2026}")
    } else {
        key.to_owned()
    }
}

/// One piece of a plain-text body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkSeg {
    /// Text.
    Text(String),
    /// A link: `url` is what it opens and shows.
    Link(String),
}

/// `linkify`: `https?://[^\s<]+` becomes a link, minus trailing `[.,!?;:]+` which stays text.
pub fn linkify(text: &str) -> Vec<LinkSeg> {
    linkify_with(text, |c| !crate::js::is_space(c) && c != '<')
}

/// The shared scanner: a URL starts at `http://` or `https://` (case-sensitive, like the regex)
/// and runs while `body_char` holds.
pub(crate) fn linkify_with(text: &str, body_char: impl Fn(char) -> bool) -> Vec<LinkSeg> {
    let mut out: Vec<LinkSeg> = Vec::new();
    let mut last = 0;
    let mut i = 0;
    let b = text.as_bytes();
    while i < b.len() {
        let rest = &text[i..];
        let scheme = if rest.starts_with("https://") {
            8
        } else if rest.starts_with("http://") {
            7
        } else {
            0
        };
        if scheme > 0 {
            let tail = &rest[scheme..];
            let len: usize = tail
                .chars()
                .take_while(|c| body_char(*c))
                .map(char::len_utf8)
                .sum();
            if len > 0 {
                if i > last {
                    out.push(LinkSeg::Text(text[last..i].to_owned()));
                }
                let whole = &rest[..scheme + len];
                let trimmed = whole.trim_end_matches(['.', ',', '!', '?', ';', ':']);
                out.push(LinkSeg::Link(trimmed.to_owned()));
                if trimmed.len() < whole.len() {
                    out.push(LinkSeg::Text(whole[trimmed.len()..].to_owned()));
                }
                i += whole.len();
                last = i;
                continue;
            }
        }
        i += text[i..].chars().next().map_or(1, char::len_utf8);
    }
    if last < text.len() {
        out.push(LinkSeg::Text(text[last..].to_owned()));
    }
    out
}

/// The TypeScript's `esc`.
pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}
