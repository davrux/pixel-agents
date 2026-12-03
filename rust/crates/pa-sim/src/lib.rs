//! The pixel-agents simulation engine, ported 1:1 from `shared/src/office/engine` and the parts
//! of the office model it runs on. The server owns one [`OfficeState`] per zone, ticks it, feeds
//! it commands and agent events, and reads its fields to replicate.
//!
//! # What a server reads each tick (SimRoom's syncs)
//!
//! After `os.update(dt.min(0.1), now_ms)`:
//!
//! - **arrivals / lines / results**: `take_pending_action_arrivals()`, `take_spoken_lines()`,
//!   `take_scuffle_results()`, `take_race_notices()` — drained by the read.
//! - **characters** (`CharacterSync`): for each of `os.characters.values()` — `id, x, y, dir,
//!   state.as_str()`, `os.character_pose(ch).as_str()`, `skin`, `is_active`,
//!   `is_reading_tool(current_tool)`, `bubble_type`, `bubble_timer`, `matrix_effect`,
//!   `matrix_effect_timer`, `warp_style`, `helmet`, `is_subagent`, `controller as u8`, `afk`,
//!   `folder_name`, `team_name`, `agent_name`, `is_team_lead`, `input_tokens`, `output_tokens`;
//!   meeting membership for HUMANs from `os.meeting_area_at(tile_col, tile_row)`.
//! - **pets** (`PetSync`): `os.pets.values()` — transform, `ControllerKind::Pet`, `kind.wire()`,
//!   `variant`, `frame`, `effect`, `effect_timer`, `rest_lift`, `scuffle_partner_id` (0 = none).
//! - **karts** (`KartSync`): `os.karts.values()` plus `os.kart_progress(id)` and the entry in
//!   `os.race_info().entry(id)`; `os.oil_slicks()`.
//! - **race** (`RaceSync`): `os.race_info()`, `os.race_setup()`, `os.race_track()`.
//! - **furniture**: `os.furniture_on_uids` (sorted; the only furniture fact on the wire).
//!
//! Randomness is injectable: `OfficeState::new(.., seed)` seeds it, and `os.rng` can be replaced
//! with any [`rng::Rng`] (a scripted sequence, a constant) for a deterministic test.

pub mod apply_event;
pub mod constants;
pub mod director;
pub mod effects;
pub mod engine;
pub mod layout;
pub mod pet_brain;
pub mod pose_cadence;
pub mod protocol;
pub mod rng;
pub mod sprites;
pub mod tile_orientation;
pub mod tool_utils;
pub mod tv_screen;
pub mod types;
pub mod wall_edges;

pub use engine::office_state::{ActionArrival, OfficeState, PetDecider, ScuffleResult, SubagentMeta};
pub use layout::furniture_catalog::{CatalogEntry, FurnitureCatalog};
pub use rng::Rng;
