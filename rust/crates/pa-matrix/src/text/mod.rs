//! Message text without a UI toolkit: formatted bodies (html5ever, the TypeScript's sanitiser) as
//! [`rich::RichText`] runs, markdown for the composer, mentions, emoji shortcodes and search, the
//! row layout rules of the timeline (window, day separators, sender groups) and what the message
//! menu offers.
//!
//! Ported from the egui-free half of `native/crates/pa-matrix-timeline/src`: `fmt.rs`,
//! `markdown.rs`, `mentions.rs`, `emoji.rs`, `emoji_data.rs`, `richhtml.rs`, `js.rs`, `items.rs`,
//! `actions.rs`, `texts.rs`. The painting, scrolling, picker and composer widgets stay behind:
//! the Bevy client draws these values with bevy_egui itself.

pub mod actions;
pub mod emoji;
mod emoji_data;
pub mod fmt;
pub mod items;
pub mod js;
pub mod markdown;
pub mod mentions;
pub mod rich;
pub mod richhtml;
pub mod texts;
