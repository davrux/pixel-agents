//! The Matrix panel shell (wave 7, left dock): the handle API, badge and `/matrix` command, tabs,
//! filter, invitations and rows, the user card, members, media and room info, the new-chat / group /
//! join views, preferences, navigation restore, toasts, accessible names and the compact layout.
//!
//! The panel is a pure view over what the host feeds it ([`MatrixPanel`]'s setters and answer
//! methods) and returns [`Intent`]s; only pa-app executes them, with [`ops::Ops`] for everything
//! that ends in a homeserver call.

mod chrome;
mod env;
mod intent;
pub mod join;
mod look;
pub mod media;
pub mod members;
pub mod model;
pub mod nav;
pub mod ops;
mod panel;
pub mod texts;
mod view_list;
mod view_room;
pub mod widgets;

pub use env::{NoPanelHost, PanelEnv, PanelHost};
pub use intent::Intent;
pub use panel::{MatrixPanel, RoomFeed, SEARCH_DEBOUNCE_SECS, TOAST_SECS};

/// The `Leave <name>?` confirmation of the members view (danger, `Leave`): the host pushes it on
/// the modal stack when it receives [`Intent::ConfirmLeave`].
pub fn leave_confirm(name: &str, outcome: pa_kit::Outcome) -> Box<dyn pa_kit::Modal> {
    pa_kit::dialogs::confirm(
        &texts::leave_title(name),
        &texts::leave_title(name),
        "Leave",
        true,
        outcome,
    )
}

/// Attention for new messages while hidden.
pub fn request_attention(platform: &mut pa_platform::Platform) {
    platform.attention.request();
}
