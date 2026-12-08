//! TimeTracking's pure half: the coarse world status (`shared/src/timetracking.ts`), the vendor's
//! booking vocabulary and the two rules derived from it (`desktop/src/timetracking/protocol.ts`),
//! the server-address normalisation (`settings.ts`) and the day's total (`service.ts`). No I/O.

use serde_json::Value;

/// The glyph over a character: `''` means nothing to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WorkStatus {
    #[default]
    None,
    Working,
    Break,
    HomeOffice,
    Trip,
    Away,
}

impl WorkStatus {
    /// The wire value (`workStatus {status}`).
    pub fn as_str(self) -> &'static str {
        match self {
            WorkStatus::None => "",
            WorkStatus::Working => "working",
            WorkStatus::Break => "break",
            WorkStatus::HomeOffice => "homeoffice",
            WorkStatus::Trip => "trip",
            WorkStatus::Away => "away",
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            WorkStatus::None => "",
            WorkStatus::Working => "\u{1f7e2}",
            WorkStatus::Break => "\u{23f8}",
            WorkStatus::HomeOffice => "\u{1f3e0}",
            WorkStatus::Trip => "\u{2708}",
            WorkStatus::Away => "\u{1f534}",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            WorkStatus::None => "",
            WorkStatus::Working => "Working",
            WorkStatus::Break => "On a break",
            WorkStatus::HomeOffice => "Home office",
            WorkStatus::Trip => "Business trip",
            WorkStatus::Away => "Off the clock",
        }
    }
}

/// The clock's three buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkAction {
    Start,
    Pause,
    End,
}

impl WorkAction {
    pub const ALL: [WorkAction; 3] = [WorkAction::Start, WorkAction::Pause, WorkAction::End];
    pub fn as_str(self) -> &'static str {
        match self {
            WorkAction::Start => "start",
            WorkAction::Pause => "pause",
            WorkAction::End => "end",
        }
    }
}

/// `3:07` — rounded DOWN to the minute so a ticking clock never shows a minute not yet worked.
pub fn format_worked_time(ms: i64) -> String {
    let mins = (ms.max(0)) / 60_000;
    format!("{}:{:02}", mins / 60, mins % 60)
}

/// One booking the API says is legal right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllowedBooking {
    pub booking_type: String,
    pub beginning: bool,
}

/// The parts of a working-time entry this integration reads.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Entry {
    pub id: i64,
    pub first_booking_type: Option<String>,
    pub last_booking_type: Option<String>,
    pub beginning_date: Option<String>,
    pub ending_date: Option<String>,
    pub running: bool,
    pub allowed: Vec<AllowedBooking>,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// `parseEntry`: `None` without a numeric id; running = a beginning and no ending.
pub fn parse_entry(raw: &Value) -> Option<Entry> {
    let id = raw.get("id")?.as_f64().filter(|n| n.is_finite())? as i64;
    let beginning_date = s(raw, "beginningDate");
    let ending_date = s(raw, "endingDate");
    let allowed = raw
        .get("allowedBookings")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|b| {
                    Some(AllowedBooking {
                        booking_type: s(b, "bookingType")?,
                        beginning: b.get("bookingDirection").and_then(Value::as_str) != Some("ENDING"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Entry {
        id,
        first_booking_type: s(raw, "firstBookingType"),
        last_booking_type: s(raw, "lastBookingType"),
        running: beginning_date.is_some() && ending_date.is_none(),
        beginning_date,
        ending_date,
        allowed,
    })
}

/// `statusFromEntry`: a running entry's opening booking says what kind of work; a closed one's
/// closing booking says why it closed (BREAK = a pause, anything else = off the clock).
pub fn status_from_entry(first: Option<&str>, last: Option<&str>, running: bool) -> WorkStatus {
    if running {
        return match first {
            Some("HOMEOFFICE") => WorkStatus::HomeOffice,
            Some("BUSINESS_TRIP" | "BUSINESS_DRIVE") => WorkStatus::Trip,
            _ => WorkStatus::Working,
        };
    }
    if last == Some("BREAK") {
        WorkStatus::Break
    } else {
        WorkStatus::Away
    }
}

/// `bookingForAction`: a button → a booking the API allows now, or `None` (the button greys out).
pub fn booking_for_action(action: WorkAction, allowed: &[AllowedBooking]) -> Option<AllowedBooking> {
    let dir = |beginning: bool| allowed.iter().filter(move |a| a.beginning == beginning);
    match action {
        WorkAction::Start => dir(true)
            .find(|a| a.booking_type == "COMING")
            .or_else(|| dir(true).next())
            .cloned(),
        WorkAction::Pause => dir(false).find(|a| a.booking_type == "BREAK").cloned(),
        WorkAction::End => dir(false)
            .find(|a| a.booking_type == "LEAVING")
            .or_else(|| dir(false).find(|a| a.booking_type != "BREAK"))
            .cloned(),
    }
}

/// `normalizeBaseUrl`: an http(s) origin plus path, trailing slashes and a trailing `/api`
/// trimmed (people paste the documented `https://host/api`); `''` for anything else.
pub fn normalize_base_url(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > 300 || raw.chars().any(char::is_whitespace) {
        return String::new();
    }
    let Some((scheme, rest)) = raw.split_once("://") else {
        return String::new();
    };
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return String::new();
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    // Userinfo is not an origin; refuse rather than strip it silently.
    if authority.is_empty() || authority.contains('@') {
        return String::new();
    }
    let mut host = authority.to_ascii_lowercase();
    let default_port = if scheme == "http" { ":80" } else { ":443" };
    if let Some(h) = host.strip_suffix(default_port) {
        host = h.to_owned();
    }
    if let Some((_, port)) = host.rsplit_once(':')
        && !host.ends_with(']')
        && (port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()))
    {
        return String::new();
    }
    let path = tail.split(['?', '#']).next().unwrap_or("");
    let mut path = path.trim_end_matches('/').to_owned();
    if path.len() >= 4 && path[path.len() - 4..].eq_ignore_ascii_case("/api") {
        path.truncate(path.len() - 4);
    }
    format!("{scheme}://{host}{path}")
}

/// Sum today's CLOSED entries, clamped to the day: a night shift begun yesterday contributes only
/// the part after midnight. `times` are (begin, end) in epoch ms; a running entry has no end.
pub fn completed_ms_today(times: &[(Option<i64>, Option<i64>)], day_start: i64) -> i64 {
    let day_end = day_start + 24 * 60 * 60 * 1000;
    times
        .iter()
        .filter_map(|(b, e)| Some((*b)?.max(day_start)..(*e)?.min(day_end)))
        .map(|r| (r.end - r.start).max(0))
        .sum()
}

/// What the clock shows (`WorkSnapshot`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Snapshot {
    pub configured: bool,
    pub status: WorkStatus,
    /// Epoch ms the running entry began (clamped to today), if one runs.
    pub running_since: Option<i64>,
    pub completed_ms: i64,
    pub can: [bool; 3],
    pub as_of: i64,
    pub error: Option<String>,
}

impl Snapshot {
    /// Today's total right now: booked plus the running entry.
    pub fn worked_ms(&self, now_ms: i64) -> i64 {
        self.completed_ms + self.running_since.map_or(0, |s| (now_ms - s).max(0))
    }
    pub fn can(&self, a: WorkAction) -> bool {
        self.can[a as usize]
    }
}

/// What the settings view knows (`TimeTrackingSettingsView`): never the password itself.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SettingsView {
    pub base_url: String,
    pub username: String,
    pub has_password: bool,
    pub keychain_available: bool,
    pub configured: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn allowed(list: &[(&str, bool)]) -> Vec<AllowedBooking> {
        list.iter()
            .map(|(t, b)| AllowedBooking {
                booking_type: (*t).into(),
                beginning: *b,
            })
            .collect()
    }

    #[test]
    fn worked_time_rounds_down() {
        assert_eq!(format_worked_time(0), "0:00");
        assert_eq!(format_worked_time(59_999), "0:00");
        assert_eq!(format_worked_time(42 * 60_000), "0:42");
        assert_eq!(format_worked_time((3 * 60 + 7) * 60_000 + 59_000), "3:07");
        assert_eq!(format_worked_time(-5), "0:00");
    }

    #[test]
    fn status_follows_the_entry() {
        assert_eq!(status_from_entry(Some("COMING"), None, true), WorkStatus::Working);
        assert_eq!(
            status_from_entry(Some("HOMEOFFICE"), None, true),
            WorkStatus::HomeOffice
        );
        assert_eq!(status_from_entry(Some("BUSINESS_DRIVE"), None, true), WorkStatus::Trip);
        assert_eq!(
            status_from_entry(Some("CUSTOM_TYPE_1"), None, true),
            WorkStatus::Working
        );
        assert_eq!(
            status_from_entry(Some("COMING"), Some("BREAK"), false),
            WorkStatus::Break
        );
        assert_eq!(
            status_from_entry(Some("COMING"), Some("LEAVING"), false),
            WorkStatus::Away
        );
        assert_eq!(status_from_entry(None, None, false), WorkStatus::Away);
    }

    #[test]
    fn bookings_follow_the_api() {
        let a = allowed(&[
            ("HOMEOFFICE", true),
            ("COMING", true),
            ("BREAK", false),
            ("LEAVING", false),
        ]);
        assert_eq!(
            booking_for_action(WorkAction::Start, &a).unwrap().booking_type,
            "COMING"
        );
        assert_eq!(booking_for_action(WorkAction::Pause, &a).unwrap().booking_type, "BREAK");
        assert_eq!(booking_for_action(WorkAction::End, &a).unwrap().booking_type, "LEAVING");
        let only_ho = allowed(&[("HOMEOFFICE", true)]);
        assert_eq!(
            booking_for_action(WorkAction::Start, &only_ho).unwrap().booking_type,
            "HOMEOFFICE"
        );
        assert!(booking_for_action(WorkAction::Pause, &only_ho).is_none());
        let only_break = allowed(&[("BREAK", false)]);
        assert!(booking_for_action(WorkAction::End, &only_break).is_none());
        let custom_end = allowed(&[("BREAK", false), ("CUSTOM_TYPE_2", false)]);
        assert_eq!(
            booking_for_action(WorkAction::End, &custom_end).unwrap().booking_type,
            "CUSTOM_TYPE_2"
        );
    }

    #[test]
    fn base_urls_normalise() {
        assert_eq!(
            normalize_base_url(" https://TT.example.com/api/ "),
            "https://tt.example.com"
        );
        assert_eq!(
            normalize_base_url("https://tt.example.com:443/sub/API"),
            "https://tt.example.com/sub"
        );
        assert_eq!(
            normalize_base_url("http://10.0.0.1:8080/x?y=1#z"),
            "http://10.0.0.1:8080/x"
        );
        assert_eq!(normalize_base_url("javascript:alert(1)"), "");
        assert_eq!(normalize_base_url("file:///etc/passwd"), "");
        assert_eq!(normalize_base_url("https://u:p@host"), "");
        assert_eq!(normalize_base_url("https://host:abc"), "");
        assert_eq!(normalize_base_url(""), "");
    }

    #[test]
    fn entries_parse() {
        let e = parse_entry(&json!({
            "id": 7, "firstBookingType": "COMING", "beginningDate": "2026-01-01T08:00:00+01:00",
            "allowedBookings": [{"bookingType": "BREAK", "bookingDirection": "ENDING"}, {"bookingDirection": "ENDING"}]
        }))
        .unwrap();
        assert!(e.running);
        assert_eq!(e.allowed, allowed(&[("BREAK", false)]));
        assert!(parse_entry(&json!({"firstBookingType": "COMING"})).is_none());
        assert!(parse_entry(&Value::Null).is_none());
    }

    #[test]
    fn the_day_total_is_clamped() {
        let day = 1_000_000_000_000;
        let h = 3_600_000;
        let t = [
            (Some(day - 2 * h), Some(day + h)),
            (Some(day + 2 * h), Some(day + 4 * h)),
            (Some(day + 5 * h), None),
            (None, Some(day)),
        ];
        assert_eq!(completed_ms_today(&t, day), 3 * h);
        let snap = Snapshot {
            completed_ms: h,
            running_since: Some(day),
            ..Snapshot::default()
        };
        assert_eq!(snap.worked_ms(day + h), 2 * h);
    }
}
