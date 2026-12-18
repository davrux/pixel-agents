//! View models over matrix-sdk-ui's `Timeline` and the event cache (wave 5), with matrix-js-sdk's
//! visible algorithms ported in [`compat`]: the room list and its order, names, previews and
//! avatars, unread counts and receipts, typing, local echo, replies, edits, reactions, uploads and
//! the media cache, threads. Signals are coalesced per tick.
//!
//! | module | what | feature IDs |
//! |---|---|---|
//! | [`compat`] | room and member names, collation, avatar tint and initials, receipts and unread recount | MATRIX-38, 43, 44, 45, 53, 83 |
//! | [`room_list`] | [`RoomList::subscribe`], previews, badge, order | MATRIX-36, 38, 42, 45 |
//! | [`room_vm`] | [`RoomVm`]: timeline rows, send, reply, edit, react, redact, upload, typing, receipts | MATRIX-53..55, 61..63, 71..73, 80, 81 |
//! | [`counts`] | [`CountsHub`]: the server's thread counts (a counters-only `/sync`), receipts sent | MATRIX-45, 83 |
//! | [`ops`] | [`Ops`]: members, invite, leave, invitations, new chat / group, join, directory, profile picture, room meta | MATRIX-40, 78, 84, 86..89 |
//! | [`own_avatar`] | [`OwnAvatar`]: our own picture | MATRIX-44 |
//! | [`threads`] | [`ThreadsVm`]: the two-request threads list, summaries, thread unread | MATRIX-80..83 |
//! | [`media_cache`] | [`MediaCache`]: bounded LRU download cache | MATRIX-74 |
//! | [`attach`], [`content`], [`text`] | pure halves: sniffing, encryption, content builders, previews | MATRIX-61..63, 71..74 |
//!
//! Every pure function is pinned against fixtures recorded from the unchanged TypeScript client and
//! matrix-js-sdk 42.2 (`native/scripts/gen-matrix-fixtures.sh`); deviations are in
//! `native/docs/OPEN.md` as `DEV-MXM-n`.
//!
//! Ported from `native/crates/pa-matrix-model/src/lib.rs`.

pub mod attach;
pub mod compat;
pub mod content;
pub mod counts;
pub mod events;
pub mod mark_all;
pub mod media_cache;
pub mod ops;
pub mod own_avatar;
pub mod readers;
pub mod room_list;
pub mod room_vm;
mod rows;
pub mod text;
pub mod threads;
pub mod vm;

pub use counts::CountsHub;
pub use media_cache::{MediaCache, MediaFetcher};
pub use ops::Ops;
pub use own_avatar::OwnAvatar;
pub use readers::ReaderVm;
pub use room_list::RoomList;
pub use room_vm::{People, RoomVm};
pub use threads::ThreadsVm;
pub use vm::{
    DecryptError, Diff, EventRx, EventVm, Membership, ModelError, ReactionVm, ReplyVm, RoomRowVm, RowKind, RowVm,
    SendState, ThreadInfoVm,
};
