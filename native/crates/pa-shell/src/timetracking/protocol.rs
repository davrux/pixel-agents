//! The TimeTracking API's own vocabulary and the two rules derived from it (SHELL-40, SHELL-41),
//! ported from `desktop/src/timetracking/protocol.ts`.
//!
//! A working time is a pair of bookings: a beginning booking opens an entry and an ending one
//! closes it. "Pause" is the booking that closes the current entry; resuming opens a new one.
//! Which bookings are legal right now is the API's own answer (`allowedBookings`), so nothing
//! here hard-codes what may follow what.

use pa_wire::WorkStatus;

/// Beginning or ending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Opens an entry.
    Beginning,
    /// Closes the running entry.
    Ending,
}

impl Direction {
    /// The API's spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Beginning => "BEGINNING",
            Direction::Ending => "ENDING",
        }
    }
}

/// One booking the API says this user may make right now. The type is not validated against the
/// ten known ones: any non-empty string passes, as in the original.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedBooking {
    /// `COMING`, `LEAVING`, `BREAK`, ... as the server spelled it.
    pub booking_type: String,
    /// Direction; an unknown spelling is `Beginning`.
    pub direction: Direction,
}

impl AllowedBooking {
    /// A booking.
    pub fn new(booking_type: &str, direction: Direction) -> AllowedBooking {
        AllowedBooking {
            booking_type: booking_type.to_owned(),
            direction,
        }
    }
}

/// A button of the clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Booking {
    /// Clock in, or resume after a break.
    Start,
    /// A break.
    Pause,
    /// End of the day.
    End,
}

/// The bridge's `WorkAction` strings.
impl Booking {
    /// All three, in the order of the buttons.
    pub const ALL: [Booking; 3] = [Booking::Start, Booking::Pause, Booking::End];

    /// `start` / `pause` / `end`.
    pub fn as_str(self) -> &'static str {
        match self {
            Booking::Start => "start",
            Booking::Pause => "pause",
            Booking::End => "end",
        }
    }

    /// Parses an action name; anything else is not an action.
    pub fn parse(s: &str) -> Option<Booking> {
        Booking::ALL.into_iter().find(|b| b.as_str() == s)
    }
}

/// Only these open an entry that counts as "at work" in the world.
fn beginning_status(first: &str) -> Option<WorkStatus> {
    match first {
        "COMING" | "ON_COMPANY_GROUND" => Some(WorkStatus::Working),
        "HOMEOFFICE" => Some(WorkStatus::HomeOffice),
        "BUSINESS_TRIP" | "BUSINESS_DRIVE" => Some(WorkStatus::Trip),
        _ => None,
    }
}

/// `statusFromEntry`: an entry with no ending booking yet is running and its opening booking says
/// what kind of work it is; a booking type nobody mapped reads as working (better to show someone
/// at work than to blank their status because their employer renamed a button). Once closed, the
/// closing booking says why: `BREAK` is a pause, anything else is off the clock.
pub fn status_from_entry(first: Option<&str>, last: Option<&str>, running: bool) -> WorkStatus {
    if running {
        return first
            .and_then(beginning_status)
            .unwrap_or(WorkStatus::Working);
    }
    if last == Some("BREAK") {
        WorkStatus::Break
    } else {
        WorkStatus::Away
    }
}

/// `bookingForAction`: a button's booking, or `None` (which greys the button out).
///
/// Starting and resuming after a break are the same move, so `start` takes `COMING` when offered
/// and otherwise whatever beginning booking the install does offer. `end` avoids `BREAK` for the
/// reason `pause` insists on it: a break closes the entry without ending the day.
pub fn booking_for_action(action: Booking, allowed: &[AllowedBooking]) -> Option<AllowedBooking> {
    let in_direction = |d: Direction| allowed.iter().filter(move |a| a.direction == d);
    let preferring = |mut list: Vec<&AllowedBooking>, t: &str| -> Option<AllowedBooking> {
        list.drain(..).find(|a| a.booking_type == t).cloned()
    };
    match action {
        Booking::Start => {
            let beginnings: Vec<&AllowedBooking> = in_direction(Direction::Beginning).collect();
            preferring(beginnings.clone(), "COMING")
                .or_else(|| beginnings.first().map(|a| (*a).clone()))
        }
        Booking::Pause => preferring(in_direction(Direction::Ending).collect(), "BREAK"),
        Booking::End => {
            let endings: Vec<&AllowedBooking> = in_direction(Direction::Ending).collect();
            preferring(endings.clone(), "LEAVING").or_else(|| {
                endings
                    .iter()
                    .find(|a| a.booking_type != "BREAK")
                    .map(|a| (*a).clone())
            })
        }
    }
}
