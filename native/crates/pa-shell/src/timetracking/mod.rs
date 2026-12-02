//! The TimeTracking subsystem (SHELL-33..49, UI-80 for its data): settings, the API client, the
//! session and status service with its 60 s poller, the booking sequence, the `workStatus`
//! heartbeat, and the clock panel.

pub mod client;
pub mod clock;
pub mod dates;
mod look;
pub mod panel;
pub mod protocol;
pub mod service;
pub mod settings;

pub use client::{Client, ReqwestTransport, Transport, TtError, TtErrorKind};
pub use clock::{Clock, JiffZone, ManualClock, SystemClock, Zone};
pub use panel::{ClockPanel, PanelIntent};
pub use protocol::{AllowedBooking, Booking, Direction, booking_for_action, status_from_entry};
pub use service::{Can, Deps, Saved, TimeTracking, TtHandle, WorkSnapshot};
pub use settings::{SettingsPatch, SettingsStore, SettingsView, TtSettings};

/// Event stream type of the service.
pub type EventRx<T> = tokio::sync::mpsc::UnboundedReceiver<T>;

/// Views.
pub mod views {
    pub use super::panel::{clock_panel, clock_popover};
}

/// SHELL-49: the address the pixel-agents server suggests for the TimeTracking install
/// (`GET /timetracking/config`, the bearer when there is one, nothing else). Used only when the
/// server field is empty and only as a hint: it is filled verbatim and `setSettings` normalises it
/// like typed input. Every failure (no token, network, non-2xx, non-JSON, a non-string, an empty
/// string) is no suggestion.
pub async fn suggested_base_url(http: &pa_net::Http) -> Option<String> {
    let v = pa_net::routes::timetracking_config(http).await.ok()?;
    pa_net::routes::timetracking_base_url(&v)
}
