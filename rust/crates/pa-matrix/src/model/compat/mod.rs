//! matrix-js-sdk 42.2 algorithms whose output is on screen, ported exactly (matrix.md §3.8) and
//! pinned by fixtures recorded from the real SDK: room and member names, avatar fallback, read
//! receipts and unread counts, and the default-locale collation the SDK uses to order members.
//!
//! Ported from `native/crates/pa-matrix-model/src/compat/mod.rs`.

pub mod avatar;
pub mod collate;
pub mod names;
mod unhomoglyph_data;
pub mod unread;

pub use names::{MemberEvent, MemberNames, RoomNameInput, avatar_fallback_member, member_name, room_name};
pub use unread::{
    CountInputs, Counts, PushOutcome, ReceiptModel, ReceiptThreadId, RoomCounts, TimelineEvent, count_after_decryption,
    effective_counts, thread_id_for_receipt, unread_count,
};
