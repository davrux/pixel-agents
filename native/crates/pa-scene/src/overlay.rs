//! Tooltip, name labels, speech bubbles and the kart prompt: what the overlays say and where they
//! hang (SCENE-33..36, SCENE-40). They are content and anchors only; pa-kit / pa-drawlist draw them.
//!
//! World anchors go through the one camera transform (`worldToScreen`) and are rounded to whole
//! pixels, as the TypeScript's DOM overlays are, so a label and the canvas cannot disagree about
//! where a head is.

use crate::Scene;
use crate::input::KART_BOARD_REACH_TILES;
use crate::intent::{ChatEvent, SceneIntent};
use crate::view::{
    BubbleAnchor, BubblePlaced, BubbleView, CharacterView, KartPrompt, NameLabel, Overlays, Tooltip,
};
use pa_shared::consts::{BUBBLE_MAX_UTF16, fuel};
use pa_shared::enums::{CharacterState, ControllerKind, WorkStatus};
use pa_shared::js;
use pa_shared::layout::tile_queries;

/// `CHARACTER_SITTING_OFFSET_PX`.
const SIT_PX: f64 = 6.0;
/// The kart prompt's text (an em dash).
pub const KART_PROMPT_TEXT: &str = "E \u{2014} get in";

fn round_px(p: (f64, f64)) -> (i32, i32) {
    (js::math_round(p.0) as i32, js::math_round(p.1) as i32)
}

impl Scene {
    /// `showBubble`: one bubble per key; a new line replaces the old text and restarts the timer.
    /// Text is cut at 120 UTF-16 units (119 + `…`); the lifetime counts the UNTRUNCATED text.
    pub(crate) fn show_bubble(&mut self, over: BubbleAnchor, text: &str) {
        let key = match over {
            BubbleAnchor::Pawn(id) => format!("c:{id}"),
            BubbleAnchor::Tile(c, r) => format!("f:{c},{r}"),
        };
        let shown = if js::utf16_len(text) > BUBBLE_MAX_UTF16 {
            format!("{}\u{2026}", js::truncate_utf16(text, BUBBLE_MAX_UTF16 - 1))
        } else {
            text.to_owned()
        };
        let until_ms = self.now_ms + tile_queries::bubble_lifetime_ms(text);
        let b = BubbleView {
            key: key.clone(),
            over,
            text: shown,
            until_ms,
        };
        match self.view.bubbles.iter_mut().find(|x| x.key == key) {
            Some(slot) => *slot = b,
            None => self.view.bubbles.push(b),
        }
    }

    /// `bubbleAnchorPoint`: where a bubble's tail points, in world px; `None` when the thing it
    /// belongs to is not here (any more), which is how a bubble gets dropped.
    fn bubble_anchor_point(&self, over: BubbleAnchor) -> Option<(f64, f64)> {
        match over {
            BubbleAnchor::Pawn(id) => {
                let ch = self.view.characters.get(id)?;
                let typing = ch.state == Some(CharacterState::Type);
                let h = self.view.templates.character_size(&ch.skin).1;
                Some(tile_queries::character_bubble_anchor(
                    ch.x(),
                    ch.y(),
                    typing,
                    h,
                ))
            }
            BubbleAnchor::Tile(c, r) => {
                // A bubble for furniture this client does not have is dropped; the chat line stays.
                self.view
                    .placements
                    .iter()
                    .find(|f| f.col == c && f.row == r)?;
                let empty = pa_shared::layout::Catalog::default();
                let catalog = self.view.catalog.as_ref().unwrap_or(&empty);
                Some(tile_queries::furniture_bubble_anchor(
                    &self.view.placements,
                    catalog,
                    c,
                    r,
                ))
            }
        }
    }

    /// `onChat` (the bubble half): `chat` carries the speaker's pawn id when it has one.
    pub(crate) fn on_chat_line(
        &mut self,
        from: String,
        text: String,
        id: Option<i32>,
        at: f64,
    ) -> Vec<SceneIntent> {
        if let Some(id) = id {
            self.show_bubble(BubbleAnchor::Pawn(id), &text);
        }
        vec![SceneIntent::Chat(ChatEvent::Line {
            from,
            text,
            at: (at != 0.0).then_some(at),
            ambient: false,
        })]
    }

    /// `onFurnitureSay`: a talking object said something. A bubble over the piece AND a chat line
    /// attributed to it, marked ambient so the world talking on a timer never lights the unread
    /// dot. Needs a non-empty text; the sender is bounded to 32 UTF-16 units.
    pub(crate) fn on_furniture_say(
        &mut self,
        col: i32,
        row: i32,
        text: &str,
        from: &str,
    ) -> Vec<SceneIntent> {
        if text.is_empty() {
            return Vec::new();
        }
        self.show_bubble(BubbleAnchor::Tile(col, row), text);
        let trimmed = js::trim(from);
        let from = if trimmed.is_empty() {
            "Talking object".to_owned()
        } else {
            js::truncate_utf16(trimmed, 32).to_owned()
        };
        vec![SceneIntent::Chat(ChatEvent::Line {
            from,
            text: text.to_owned(),
            at: None,
            ambient: true,
        })]
    }

    /// The tooltip for `hovered ?? selected`: `None` without a character.
    pub(crate) fn tooltip(&self) -> Option<Tooltip> {
        let id = self.view.hover.or(self.view.selection)?;
        let ch = self.view.characters.get(id)?;
        let typing = ch.state == Some(CharacterState::Type);
        let sit = if typing { SIT_PX } else { 0.0 };
        // Above the head, scaled to the character's sprite height as the store reports it.
        let h = f64::from(self.view.templates.character_size(&ch.skin).1);
        let tip_off = 32.0 * h / 32.0;
        let world = (ch.x(), ch.y() + sit - tip_off);
        let screen = round_px(self.view.camera.world_to_screen(world.0, world.1));
        // Players get just their nickname; the activity line only means something for an agent.
        let permission = ch.bubble_type.as_deref() == Some("permission");
        let act = (ch.controller != ControllerKind::Human).then(|| {
            if permission {
                "Needs approval".to_owned()
            } else if !ch.activity.is_empty() {
                ch.activity.clone()
            } else if ch.is_active {
                "Working\u{2026}".to_owned()
            } else if ch.is_subagent {
                "Subtask".to_owned()
            } else {
                "Idle".to_owned()
            }
        });
        let label = Scene::character_label(ch);
        let name = if !label.is_empty() {
            label
        } else if ch.controller == ControllerKind::Human {
            "Player".to_owned()
        } else {
            format!("agent {id}")
        };
        let dot = if permission {
            Some("#ffcc00")
        } else if ch.is_active {
            Some("#4caf3f")
        } else {
            None
        };
        let work = WorkStatus::parse(&ch.work_status)
            .filter(|w| !w.icon().is_empty())
            .map(|w| (w.icon(), w.label()));
        Some(Tooltip {
            id,
            world,
            screen,
            act,
            name,
            dot,
            voice: (!ch.voice_channel.is_empty())
                .then(|| format!("\u{1F3A7} {}", ch.voice_channel)),
            work,
            fuel: fuel::gauge(ch.input_tokens, ch.output_tokens),
        })
    }

    /// One overlay pass: tooltip, name labels, bubbles (`updateTooltip`, `updateNameLabels`,
    /// `updateChatBubbles`). Runs on the 20 Hz cadence and once more when motion stops.
    pub(crate) fn update_overlays(&mut self) {
        let tip = self.tooltip();
        self.tip_drawn = tip.clone();
        self.view.overlays.tooltip = tip;
        // Name labels: only HUMAN players, and only when asked for. Hovering names an agent.
        let mut labels = Vec::new();
        if self.view.settings.always_show_labels {
            for ch in self.view.characters.values() {
                if ch.controller != ControllerKind::Human {
                    continue;
                }
                let text = Scene::character_label(ch);
                if text.is_empty() {
                    continue;
                }
                let typing = ch.state == Some(CharacterState::Type);
                let sit = if typing { SIT_PX } else { 0.0 };
                let h = f64::from(self.view.templates.character_size(&ch.skin).1);
                let head = 20.0 * h / 32.0;
                let world = (ch.x(), ch.y() + sit - head);
                labels.push(NameLabel {
                    id: ch.id,
                    text,
                    world,
                    screen: round_px(self.view.camera.world_to_screen(world.0, world.1)),
                });
            }
        }
        self.view.overlays.name_labels = labels;
        // Bubbles: expired and orphaned ones are dropped.
        let now = self.now_ms;
        let mut placed = Vec::new();
        let mut keep = Vec::new();
        for b in std::mem::take(&mut self.view.bubbles) {
            let at = if now >= b.until_ms {
                None
            } else {
                self.bubble_anchor_point(b.over)
            };
            if let Some(world) = at {
                placed.push(BubblePlaced {
                    key: b.key.clone(),
                    text: b.text.clone(),
                    world,
                    screen: round_px(self.view.camera.world_to_screen(world.0, world.1)),
                });
                keep.push(b);
            }
        }
        self.view.bubbles = keep;
        self.view.overlays.bubbles = placed;
    }

    /// `updateKartPrompt`: "E — get in" over the kart the server WOULD pick: the nearest free
    /// kart (any owner) within five tiles. Not while driving. A tie in distance keeps the LAST
    /// kart (`<=`), the opposite of the hit test's first.
    pub(crate) fn update_kart_prompt(&mut self) {
        let me = self
            .view
            .my_player_id
            .and_then(|id| self.view.characters.get(id));
        let mut target: Option<(i32, f64, f64)> = None;
        let mut best = 16.0 * KART_BOARD_REACH_TILES;
        if let Some(me) = me
            && self.my_kart_index().is_none()
        {
            for k in self.view.karts.values() {
                if k.driver_id != 0 {
                    continue;
                }
                let d = (k.x() - me.x()).hypot(k.y() - me.y());
                if d <= best {
                    best = d;
                    target = Some((k.id, k.x(), k.y()));
                }
            }
        }
        self.view.overlays.kart_prompt = target.map(|(kart_id, x, y)| {
            let world = (x, y - 16.0);
            KartPrompt {
                kart_id,
                text: KART_PROMPT_TEXT,
                world,
                screen: round_px(self.view.camera.world_to_screen(world.0, world.1)),
            }
        });
    }

    /// The overlays the last pass placed.
    pub fn overlays(&self) -> &Overlays {
        &self.view.overlays
    }

    /// Whether the tooltip differs from what the last overlay pass drew: a tooltip that is
    /// merely resting under a still pointer does not keep the world awake (DEV-MOTION-7).
    pub(crate) fn tooltip_dirty(&self) -> bool {
        self.tooltip() != self.tip_drawn
    }
}

/// Used by tests and the HUD: the label of a character.
pub fn character_label(ch: &CharacterView) -> String {
    Scene::character_label(ch)
}
