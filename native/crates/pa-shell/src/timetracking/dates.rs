//! The date shapes of the TimeTracking API (shell.md 3.7) and `Date.parse` for what it sends back.
//!
//! Two shapes, not interchangeable: query parameters carry the Java zoned form
//! `2017-01-08T17:00:00+01:00[Europe/Berlin]`, request bodies a plain offset timestamp
//! `2017-01-08T17:00:00+01:00`.

use super::clock::Zone;

fn pad(n: u32) -> String {
    format!("{n:02}")
}

/// `offsetTimestamp(d)`: local wall clock `YYYY-MM-DDTHH:MM:SS` then `+HH:MM`/`-HH:MM` from the
/// instant's own offset, seconds precision, offset minutes beyond whole hours kept (`+05:30`).
/// The year is `getFullYear()` printed as a number: not padded.
pub fn offset_timestamp(zone: &dyn Zone, ms: i64) -> String {
    let c = zone.civil(ms);
    let off_min = zone.offset_secs(ms) / 60;
    let sign = if off_min >= 0 { '+' } else { '-' };
    let abs = off_min.unsigned_abs();
    format!(
        "{}-{}-{}T{}:{}:{}{}{}:{}",
        c.year,
        pad(c.month),
        pad(c.day),
        pad(c.hour),
        pad(c.minute),
        pad(c.second),
        sign,
        pad(abs / 60),
        pad(abs % 60)
    )
}

/// The spelling V8 (ICU) reports for a zone, where it is not the tzdata one: `Asia/Kolkata` is
/// `Asia/Calcutta` there. The server may compare the zone string, so the request carries what the
/// TypeScript client would have sent. Generated from Node 24 over every tzdata name; sorted.
static V8_ZONE_NAMES: &[(&str, &str)] = &[
    ("Africa/Asmara", "Africa/Asmera"),
    ("Africa/Timbuktu", "Africa/Bamako"),
    ("America/Argentina/Buenos_Aires", "America/Buenos_Aires"),
    ("America/Argentina/Catamarca", "America/Catamarca"),
    ("America/Argentina/ComodRivadavia", "America/Catamarca"),
    ("America/Argentina/Cordoba", "America/Cordoba"),
    ("America/Argentina/Jujuy", "America/Jujuy"),
    ("America/Argentina/Mendoza", "America/Mendoza"),
    ("America/Atikokan", "America/Coral_Harbour"),
    ("America/Atka", "America/Adak"),
    ("America/Ensenada", "America/Tijuana"),
    ("America/Fort_Wayne", "America/Indianapolis"),
    ("America/Indiana/Indianapolis", "America/Indianapolis"),
    ("America/Kentucky/Louisville", "America/Louisville"),
    ("America/Knox_IN", "America/Indiana/Knox"),
    ("America/Montreal", "America/Toronto"),
    ("America/Nipigon", "America/Toronto"),
    ("America/Nuuk", "America/Godthab"),
    ("America/Pangnirtung", "America/Iqaluit"),
    ("America/Porto_Acre", "America/Rio_Branco"),
    ("America/Rainy_River", "America/Winnipeg"),
    ("America/Rosario", "America/Cordoba"),
    ("America/Santa_Isabel", "America/Tijuana"),
    ("America/Shiprock", "America/Denver"),
    ("America/Thunder_Bay", "America/Toronto"),
    ("America/Virgin", "America/St_Thomas"),
    ("America/Yellowknife", "America/Edmonton"),
    ("Antarctica/South_Pole", "Antarctica/McMurdo"),
    ("Asia/Ashkhabad", "Asia/Ashgabat"),
    ("Asia/Choibalsan", "Asia/Ulaanbaatar"),
    ("Asia/Chongqing", "Asia/Shanghai"),
    ("Asia/Chungking", "Asia/Shanghai"),
    ("Asia/Dacca", "Asia/Dhaka"),
    ("Asia/Harbin", "Asia/Shanghai"),
    ("Asia/Ho_Chi_Minh", "Asia/Saigon"),
    ("Asia/Istanbul", "Europe/Istanbul"),
    ("Asia/Kashgar", "Asia/Urumqi"),
    ("Asia/Kathmandu", "Asia/Katmandu"),
    ("Asia/Kolkata", "Asia/Calcutta"),
    ("Asia/Macao", "Asia/Macau"),
    ("Asia/Tel_Aviv", "Asia/Jerusalem"),
    ("Asia/Thimbu", "Asia/Thimphu"),
    ("Asia/Ujung_Pandang", "Asia/Makassar"),
    ("Asia/Ulan_Bator", "Asia/Ulaanbaatar"),
    ("Asia/Yangon", "Asia/Rangoon"),
    ("Atlantic/Faroe", "Atlantic/Faeroe"),
    ("Atlantic/Jan_Mayen", "Arctic/Longyearbyen"),
    ("Australia/ACT", "Australia/Sydney"),
    ("Australia/Canberra", "Australia/Sydney"),
    ("Australia/Currie", "Australia/Hobart"),
    ("Australia/LHI", "Australia/Lord_Howe"),
    ("Australia/NSW", "Australia/Sydney"),
    ("Australia/North", "Australia/Darwin"),
    ("Australia/Queensland", "Australia/Brisbane"),
    ("Australia/South", "Australia/Adelaide"),
    ("Australia/Tasmania", "Australia/Hobart"),
    ("Australia/Victoria", "Australia/Melbourne"),
    ("Australia/West", "Australia/Perth"),
    ("Australia/Yancowinna", "Australia/Broken_Hill"),
    ("Brazil/Acre", "America/Rio_Branco"),
    ("Brazil/DeNoronha", "America/Noronha"),
    ("Brazil/East", "America/Sao_Paulo"),
    ("Brazil/West", "America/Manaus"),
    ("CET", "Europe/Brussels"),
    ("CST6CDT", "America/Chicago"),
    ("Canada/Atlantic", "America/Halifax"),
    ("Canada/Central", "America/Winnipeg"),
    ("Canada/Eastern", "America/Toronto"),
    ("Canada/Mountain", "America/Edmonton"),
    ("Canada/Newfoundland", "America/St_Johns"),
    ("Canada/Pacific", "America/Vancouver"),
    ("Canada/Saskatchewan", "America/Regina"),
    ("Canada/Yukon", "America/Whitehorse"),
    ("Chile/Continental", "America/Santiago"),
    ("Chile/EasterIsland", "Pacific/Easter"),
    ("Cuba", "America/Havana"),
    ("EET", "Europe/Athens"),
    ("EST", "America/Panama"),
    ("EST5EDT", "America/New_York"),
    ("Egypt", "Africa/Cairo"),
    ("Eire", "Europe/Dublin"),
    ("Etc/GMT", "UTC"),
    ("Etc/GMT+0", "UTC"),
    ("Etc/GMT-0", "UTC"),
    ("Etc/GMT0", "UTC"),
    ("Etc/Greenwich", "UTC"),
    ("Etc/UCT", "UTC"),
    ("Etc/UTC", "UTC"),
    ("Etc/Universal", "UTC"),
    ("Etc/Zulu", "UTC"),
    ("Europe/Belfast", "Europe/London"),
    ("Europe/Kyiv", "Europe/Kiev"),
    ("Europe/Nicosia", "Asia/Nicosia"),
    ("Europe/Tiraspol", "Europe/Chisinau"),
    ("Europe/Uzhgorod", "Europe/Kiev"),
    ("Europe/Zaporozhye", "Europe/Kiev"),
    ("GB", "Europe/London"),
    ("GB-Eire", "Europe/London"),
    ("GMT", "UTC"),
    ("GMT+0", "UTC"),
    ("GMT-0", "UTC"),
    ("GMT0", "UTC"),
    ("Greenwich", "UTC"),
    ("HST", "Pacific/Honolulu"),
    ("Hongkong", "Asia/Hong_Kong"),
    ("Iceland", "Atlantic/Reykjavik"),
    ("Iran", "Asia/Tehran"),
    ("Israel", "Asia/Jerusalem"),
    ("Jamaica", "America/Jamaica"),
    ("Japan", "Asia/Tokyo"),
    ("Kwajalein", "Pacific/Kwajalein"),
    ("Libya", "Africa/Tripoli"),
    ("MET", "Europe/Brussels"),
    ("MST", "America/Phoenix"),
    ("MST7MDT", "America/Denver"),
    ("Mexico/BajaNorte", "America/Tijuana"),
    ("Mexico/BajaSur", "America/Mazatlan"),
    ("Mexico/General", "America/Mexico_City"),
    ("NZ", "Pacific/Auckland"),
    ("NZ-CHAT", "Pacific/Chatham"),
    ("Navajo", "America/Denver"),
    ("PRC", "Asia/Shanghai"),
    ("PST8PDT", "America/Los_Angeles"),
    ("Pacific/Chuuk", "Pacific/Truk"),
    ("Pacific/Johnston", "Pacific/Honolulu"),
    ("Pacific/Kanton", "Pacific/Enderbury"),
    ("Pacific/Pohnpei", "Pacific/Ponape"),
    ("Pacific/Samoa", "Pacific/Pago_Pago"),
    ("Pacific/Yap", "Pacific/Truk"),
    ("Poland", "Europe/Warsaw"),
    ("Portugal", "Europe/Lisbon"),
    ("ROC", "Asia/Taipei"),
    ("ROK", "Asia/Seoul"),
    ("Singapore", "Asia/Singapore"),
    ("Turkey", "Europe/Istanbul"),
    ("UCT", "UTC"),
    ("US/Alaska", "America/Anchorage"),
    ("US/Aleutian", "America/Adak"),
    ("US/Arizona", "America/Phoenix"),
    ("US/Central", "America/Chicago"),
    ("US/East-Indiana", "America/Indianapolis"),
    ("US/Eastern", "America/New_York"),
    ("US/Hawaii", "Pacific/Honolulu"),
    ("US/Indiana-Starke", "America/Indiana/Knox"),
    ("US/Michigan", "America/Detroit"),
    ("US/Mountain", "America/Denver"),
    ("US/Pacific", "America/Los_Angeles"),
    ("US/Samoa", "Pacific/Pago_Pago"),
    ("Universal", "UTC"),
    ("W-SU", "Europe/Moscow"),
    ("WET", "Europe/Lisbon"),
    ("Zulu", "UTC"),
];

/// `name` as `Intl.DateTimeFormat().resolvedOptions().timeZone` spells it.
pub fn v8_zone_name(name: &str) -> &str {
    match V8_ZONE_NAMES.binary_search_by(|(k, _)| (*k).cmp(name)) {
        Ok(i) => V8_ZONE_NAMES[i].1,
        Err(_) => name,
    }
}

/// `zonedTimestamp(d)`: [`offset_timestamp`] plus `[<IANA zone>]`, `UTC` for a zone with no name.
pub fn zoned_timestamp(zone: &dyn Zone, ms: i64) -> String {
    let name = zone.name();
    let name = if name.is_empty() {
        "UTC".to_owned()
    } else {
        name
    };
    format!("{}[{}]", offset_timestamp(zone, ms), v8_zone_name(&name))
}

/// `localDay(d)`: `YYYY-MM-DD` local.
pub fn local_day(zone: &dyn Zone, ms: i64) -> String {
    let c = zone.civil(ms);
    format!("{}-{}-{}", c.year, pad(c.month), pad(c.day))
}

// ---- Date.parse -------------------------------------------------------------------------------

/// Days since 1970-01-01 of a civil date; month and day may overflow (`Date` carries into the
/// next month, so `2017-02-30` is March 2).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    // Normalise the month into 0..12, carrying into the year.
    let y = y + (m - 1).div_euclid(12);
    let m = (m - 1).rem_euclid(12) + 1;
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468 + (d - 1)
}

struct Cursor<'a> {
    b: &'a [u8],
    i: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }
    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    /// Exactly `n` digits.
    fn digits(&mut self, n: usize) -> Option<i64> {
        let end = self.i.checked_add(n)?;
        let s = self.b.get(self.i..end)?;
        if !s.iter().all(u8::is_ascii_digit) {
            return None;
        }
        self.i = end;
        Some(s.iter().fold(0i64, |a, d| a * 10 + i64::from(d - b'0')))
    }
    fn done(&self) -> bool {
        self.i == self.b.len()
    }
}

/// `Date.parse(iso)` for the strings a TimeTracking server sends: the ECMAScript date-time
/// format (`YYYY`, `YYYY-MM`, `YYYY-MM-DD`, with `T` or a space and `HH:MM[:SS[.fff]]`, then `Z`,
/// `+HH:MM` or `+HHMM`), with V8's own leniencies recorded in the fixtures: a day up to 31 in any
/// month carries over, hour 24 is allowed at 24:00:00.000, fractional digits beyond the third are
/// dropped, a lower-case `t` or `z` is accepted. A date alone is UTC; a time with no offset is
/// local time. Anything else is `None` (NaN).
///
/// A trailing `[Zone/Name]` annotation, which `Date.parse` refuses, is ignored (DEV-SHELL-3).
pub fn parse_time(zone: &dyn Zone, raw: &str) -> Option<i64> {
    let raw = strip_annotation(raw);
    let mut c = Cursor {
        b: raw.as_bytes(),
        i: 0,
    };
    let year = if c.peek() == Some(b'+') || c.peek() == Some(b'-') {
        let neg = c.peek() == Some(b'-');
        c.i += 1;
        let y = c.digits(6)?;
        if neg && y == 0 {
            return None;
        }
        if neg { -y } else { y }
    } else {
        c.digits(4)?
    };
    let mut month = 1;
    let mut day = 1;
    if c.eat(b'-') {
        month = c.digits(2)?;
        if c.eat(b'-') {
            day = c.digits(2)?;
        }
    }
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let date_ms = days_from_civil(year, month, day) * 86_400_000;
    if c.done() {
        return Some(date_ms);
    }
    if !(c.eat(b'T') || c.eat(b't') || c.eat(b' ')) {
        return None;
    }
    let hour = c.digits(2)?;
    if !c.eat(b':') {
        return None;
    }
    let minute = c.digits(2)?;
    let mut second = 0;
    let mut milli = 0;
    if c.eat(b':') {
        second = c.digits(2)?;
        if c.eat(b'.') {
            let start = c.i;
            while c.peek().is_some_and(|d| d.is_ascii_digit()) {
                c.i += 1;
            }
            let frac = &c.b[start..c.i];
            if frac.is_empty() {
                return None;
            }
            for (k, d) in frac.iter().take(3).enumerate() {
                milli += i64::from(d - b'0') * [100, 10, 1][k];
            }
        }
    }
    if hour > 24
        || minute > 59
        || second > 59
        || (hour == 24 && (minute, second, milli) != (0, 0, 0))
    {
        return None;
    }
    let naive = date_ms + ((hour * 60 + minute) * 60 + second) * 1000 + milli;
    let offset_min = match c.peek() {
        None => return Some(zone.local_to_ms(naive)),
        Some(b'Z' | b'z') => {
            c.i += 1;
            0
        }
        Some(s @ (b'+' | b'-')) => {
            c.i += 1;
            let oh = c.digits(2)?;
            c.eat(b':');
            let om = c.digits(2)?;
            if oh > 23 || om > 59 {
                return None;
            }
            let v = oh * 60 + om;
            if s == b'-' { -v } else { v }
        }
        _ => return None,
    };
    c.done().then_some(naive - offset_min * 60_000)
}

fn strip_annotation(s: &str) -> &str {
    match (s.rfind('['), s.ends_with(']')) {
        (Some(i), true) if i > 0 => &s[..i],
        _ => s,
    }
}

#[cfg(test)]
mod v8_names {
    use super::*;

    #[test]
    fn table_is_byte_sorted_for_binary_search_and_spells_kolkata_the_v8_way() {
        assert!(
            V8_ZONE_NAMES
                .windows(2)
                .all(|w| w[0].0.as_bytes() < w[1].0.as_bytes())
        );
        assert_eq!(v8_zone_name("Asia/Kolkata"), "Asia/Calcutta");
        assert_eq!(v8_zone_name("Europe/Berlin"), "Europe/Berlin");
    }
}
