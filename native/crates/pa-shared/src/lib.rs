//! Pure, I/O-free port of the `shared/` modules the client uses (wave 1).
//!
//! Rules for this crate (ARCHITECTURE.md D35, section 11):
//! - one Rust module per TS module, names kept, each item's doc comment names its TS source and the
//!   spec IDs it implements;
//! - no async, no GPU, no system library, no I/O;
//! - JS semantics the ports need live in [`js`], never re-derived ad hoc;
//! - everything is proven against golden fixtures generated from the TypeScript
//!   (`native/tools/gen-sharedlogic.mts` into `native/fixtures/`), see `tests/`.
//!
//! Two module trees: `pa_shared::*` (wire constants, names, enums, poses, cadence, warp, race,
//! zones, ...) and [`layout`] (the map side, the former `pa-layout`, amendment A3).
//!
//! ## What is deliberately not here
//!
//! The television picture packing and geometry (SHAREDLOGIC-23, -24) and the render-loop gating
//! table (SHAREDLOGIC-37) belong to other packages. The server-side exclusions of
//! SHAREDLOGIC-38 (`agentCount`, `migrateLayout`, blocked-tile queries, race physics) are not
//! ported on purpose.
//!
//! ## Deviations from the TS (recorded in `native/docs/OPEN.md`)
//!
//! - `race::stage_percent` is the REAL percentage (DEV-25).
//! - `PetKind::from_synced` maps every unknown byte to a dog, as the client does.
//! - `entry_for` returns `None` for a non-finite turned extent where the TS builds a NaN entry.

pub mod arcade;
pub mod bubble;
pub mod cadence;
pub mod commands;
pub mod consts;
pub mod enums;
pub mod js;
pub mod layout;
pub mod names;
pub mod pose;
pub mod posesel;
pub mod race;
pub mod spec;
pub mod templates;
pub mod warp;
pub mod worktime;
pub mod zones;
