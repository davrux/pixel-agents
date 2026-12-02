//! Sans-IO Colyseus 0.18 protocol (wave 2): bytes in, typed events out.
//!
//! - [`Frame::parse`]: frame codes (wire.md §3.5, §3.7);
//! - [`SchemaDecoder`]: an @colyseus/schema 5.0.19 reflection decoder that binds fields BY NAME
//!   from the handshake (WIRE-49), keeps refIds with refcounts and handles every collection op;
//!   a decode error drops that patch whole, is reported once ([`DecodeReport`]) and never closes
//!   the session;
//! - [`RoomState`]: the typed mirror of `RoomState`, with the [`StateEvent`]s that describe each
//!   change to it;
//! - [`ClientMsg`]: the closed enum of every client to server message (wire.md §3.10, ui.md
//!   §3.22); an unregistered type cannot be constructed;
//! - [`ServerMsg::decode`]: every server to client message, tolerant of unknown subtypes and
//!   fields.
//!
//! Nothing here does I/O, reads a clock or spawns a thread: pa-net feeds it frames and routes what
//! comes out.

mod client;
mod frame;
pub mod msgpack;
mod prim;
mod schema;
mod server;
mod state;

pub use client::{CHAT_MAX_UNITS, CallSource, ClientMsg, REGISTERED_TYPES, RaceSetup, Tile};
pub use frame::{Code, Frame, FrameError, JOIN_ACK, LEAVE_ROOM, MsgType, PING};
pub use msgpack::{MsgpackError, pack, to_json, unpack};
pub use schema::SchemaDecoder;
pub use server::{ChatLine, ServerMsg, ViewerIdentity, ViewerSettings};
pub use state::{
    CharacterSync, Collection, KartSync, PetSync, RaceSync, RoomState, StateEvent, TvScreenSync,
};

/// Part of [`ClientMsg::WorkStatus`]; re-exported so chrome crates need no pa-shared dependency.
pub use pa_shared::enums::WorkStatus;
pub use rmpv::Value as MsgValue;

/// A decode failure, reported once per kind (WIRE-49, UI-92).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeReport {
    /// What failed (`"patch"`, `"full"`, `"handshake"`, `"message:<type>"`, or a note kind such
    /// as `"state-mismatch"`).
    pub what: String,
    /// Detail for the undecodable-state report.
    pub detail: String,
}
