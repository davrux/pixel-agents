//! The admin overlay for global admins (wave 4): six tabs (Users, Zones, Meetings, Arcade, Quotes,
//! Sign-in) over `/admin/*`, uniform 401/403 handling, user and zone actions, meetings, arcade
//! defaults, quotes with the live lint, the OIDC cards, login-id autocomplete and the password
//! generator. Also exports the zone entry-password and zone-admins widgets the Space panel embeds.
//!
//! The view never touches the network: it returns [`Intent::Admin`] requests that pa-app runs
//! through [`run_call`] (`pa_net::routes::admin::call_raw`), and feeds the answers back with
//! [`AdminState::on_reply`], which returns the follow-up intents (a refetch after a mutation).
//! The same shape serves the embedded widgets: a call id is process-unique, so one reply router can
//! offer an answer to each owner (`owns`) in turn.
//!
//! Recorded deviations from the TypeScript client (each is a row in `native/docs/OPEN.md`):
//! `Sign out` and a 401 run the desktop sign-out / re-auth instead of navigating (EDITORS-71),
//! `Copy link` uses the server origin (EDITORS-17), a slow answer for a tab the user has left is
//! dropped (editors.md 4.1), the password generator is unbiased (DEV-27).

mod calls;
mod chrome;
mod lint;
mod model;
mod state;
mod ui_util;
mod view;
pub mod widgets;

pub use calls::{fail_text, meeting_link, next_call_id, run_call, whoami, widget_failure_line};
pub use lint::{
    LintIssue, MAX_QUOTE_LEN, QuoteCheck, Rejected, check_quotes, lint_quotes, status_text,
};
pub use model::{
    AdminUser, AdminZone, ArcadeGame, Cabinet, MeetingRoom, Member, OidcSettings, TalkingQuotes,
    ZoneMembers,
};
pub use state::{
    ADMINS_ONLY, AdminState, Body, CabinetRow, Cabinets, FLASH, OIDC_KEYS, OidcUi, QuotesUi, Toast,
    ZoneDetail, role_label, source_line,
};
pub use view::{AdminOverlay, TOAST_ERR};
pub use widgets::{
    AUTOCOMPLETE_MAX, AcUser, AutocompleteOpts, WidgetEvent, ZoneAdminsState, ZonePasswordState,
    filter_users, login_autocomplete, login_autocomplete_in, zone_admins, zone_password,
};

use pa_kit::KitIntent;

/// The tabs, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    /// Users.
    #[default]
    Users,
    /// Zones.
    Zones,
    /// Meetings.
    Meetings,
    /// Arcade.
    Arcade,
    /// Quotes.
    Quotes,
    /// Sign-in (OIDC).
    SignIn,
}

impl Tab {
    /// Every tab, in the order of the tab bar.
    pub const ALL: [Tab; 6] = [
        Tab::Users,
        Tab::Zones,
        Tab::Meetings,
        Tab::Arcade,
        Tab::Quotes,
        Tab::SignIn,
    ];

    /// The tab's title.
    pub fn title(self) -> &'static str {
        match self {
            Tab::Users => "Users",
            Tab::Zones => "Zones",
            Tab::Meetings => "Meetings",
            Tab::Arcade => "Arcade",
            Tab::Quotes => "Quotes",
            Tab::SignIn => "Sign-in",
        }
    }
}

/// One admin HTTP call for pa-app to execute.
#[derive(Debug, Clone, PartialEq)]
pub struct AdminCall {
    /// Correlation id echoed in [`AdminState::on_reply`].
    pub id: u64,
    /// Method.
    pub method: &'static str,
    /// Path under the origin (`/admin/...`).
    pub path: String,
    /// JSON body.
    pub body: Option<serde_json::Value>,
}

/// What the admin views ask for.
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// Kit effects (clipboard, links, repaint).
    Kit(KitIntent),
    /// An admin route call.
    Admin(AdminCall),
    /// `Sign out`: the desktop sign-out (`POST /desktop/signout`, clear the token, show the
    /// sign-in screen), never a navigation (EDITORS-71).
    SignOut,
    /// A 401 on a list call: the desktop re-auth flow (EDITORS-71).
    Reauth,
    /// Close the overlay.
    Close,
}

/// The unambiguous alphabet of the password generator (`client/src/shared/generatePassword.ts`).
pub use pa_kit::dialogs::PASSWORD_ALPHABET;

/// Generates a 12-character password from [`PASSWORD_ALPHABET`] with a crypto RNG, unbiased by
/// rejection sampling (the TS maps `byte % 56`, which favours the first 32 characters: DEV-27).
/// Also what the meeting-room dialog's dice uses. Empty if the OS has no entropy source (a dice
/// that produces nothing is better than a weak password).
pub fn gen_password() -> String {
    pa_kit::dialogs::generate_password()
}

/// `fmtDate`: `{year:'numeric', month:'short', day:'numeric', hour:'2-digit', minute:'2-digit'}` of a
/// millisecond timestamp. The TS prints in the host's locale and zone; std offers no zone, so this
/// prints UTC in the en-US shape with a `UTC` suffix (DEV-ADM-1).
pub fn fmt_date(ms: f64) -> String {
    if !ms.is_finite() {
        return "Invalid Date".to_owned();
    }
    let secs = (ms / 1000.0).floor() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{} {}, {} {:02}:{:02} UTC",
        MONTHS[(month - 1) as usize],
        day,
        year,
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// Re-export so the Space panel and pa-app see one type.
pub use pa_net::NetError;
