//! The race HUD (UI-72, UI-90, SCENE-51, SCENE-52, WIRE-44): lights, banner, standings or practice
//! panel, item slot, result board and the setup panel, as a pure function of
//! [`pa_scene::RaceModel`].
//!
//! [`content`] builds what each block says (the TS's `renderLights` .. `renderSetup`, string for
//! string); [`RaceHudState::update`] keeps the last content and says which blocks changed, which
//! is the TS's per-block change guard (`hudKey`, `itemKey`, `boardKey`, `setupKey`): the clock,
//! the lap line, the times and the gaps are the only text that changes every frame, so a frame
//! where none of them did is a frame the HUD does not need to be redrawn for. Every button is
//! a [`RaceAction`]; the HUD never sends anything itself, the scene does (`Scene::race_action`:
//! the `__sound` speaker is the account's sound setting and never a race message, WIRE-44).

mod content;
mod view;

pub use content::*;
pub use view::{set_column, show_race_hud};

use pa_scene::RaceModel;

/// Which blocks differ from the previous update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlockChanges {
    /// The three lamps.
    pub lights: bool,
    /// The banner line.
    pub banner: bool,
    /// The standings / practice panel.
    pub hud: bool,
    /// The item slot.
    pub item: bool,
    /// The result board.
    pub board: bool,
    /// The setup panel.
    pub setup: bool,
}

impl BlockChanges {
    /// Anything changed.
    pub fn any(self) -> bool {
        self.lights || self.banner || self.hud || self.item || self.board || self.setup
    }
}

/// The HUD across frames: the content last built.
#[derive(Debug, Clone, Default)]
pub struct RaceHudState {
    /// The content the last [`update`](Self::update) built; `None` hides everything.
    pub content: Option<RaceHudContent>,
}

impl RaceHudState {
    /// Rebuilds the content from the model and reports which blocks changed since last time.
    pub fn update(&mut self, model: Option<&RaceModel>) -> BlockChanges {
        let next = model.map(content);
        let prev = std::mem::replace(&mut self.content, next);
        let (a, b) = (&prev, &self.content);
        let get = |c: &Option<RaceHudContent>| c.clone().unwrap_or_default();
        let (p, n) = (get(a), get(b));
        BlockChanges {
            lights: p.lights != n.lights,
            banner: p.banner != n.banner,
            hud: p.hud != n.hud,
            item: p.item != n.item,
            board: p.board != n.board,
            setup: p.setup != n.setup,
        }
    }
}

#[cfg(test)]
mod tests;
