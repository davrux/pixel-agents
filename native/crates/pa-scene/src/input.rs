//! The input model: pointer, wheel and keys turned into room messages (SCENE-20..25, 27, 28, 33,
//! 39, 45; WIRE-25, WIRE-35).
//!
//! Nothing here moves anything: every walk, sit, warp and kart input is a request the server
//! validates. The rules are scene.md 3.8 and 3.9, including the quirks that are behaviour: a pan
//! never produces a click (even after returning to the origin), a right-click on a character
//! selects it instead of warping, `held` is updated only by non-blocked key downs but trimmed by
//! any key up, and `playerDir` / `kartInput` are sent only when the value changed.

use crate::Scene;
use crate::intent::{InputEvent, Mods, SceneIntent};
use pa_shared::enums::{CharacterState, Direction};
use pa_shared::layout::{Catalog, tile_queries};
use pa_shared::race::vehicle_art;
use pa_wire::{ClientMsg, Tile};

/// `CLICK_DRIFT_PX`: Manhattan distance from the press beyond which a gesture is a pan.
pub const CLICK_DRIFT_PX: f64 = 10.0;
/// The double-click fallback window, ms.
pub const DOUBLE_CLICK_MS: f64 = 350.0;
/// `KART_BOARD_REACH_TILES`.
pub const KART_BOARD_REACH_TILES: f64 = 5.0;

/// The pointer and key state machines.
#[derive(Debug, Clone)]
pub struct InputState {
    pub(crate) dragging: bool,
    pub(crate) moved: bool,
    pub(crate) lx: f64,
    pub(crate) ly: f64,
    pub(crate) down_x: f64,
    pub(crate) down_y: f64,
    pub(crate) last_click_at: f64,
    pub(crate) last_click_x: f64,
    pub(crate) last_click_y: f64,
    /// Pressed movement keys, oldest to newest.
    pub(crate) held: Vec<String>,
    /// The walk direction last sent (`sent`); `None` also means "nothing sent yet".
    pub(crate) sent: Option<Direction>,
    pub(crate) sent_throttle: Option<i8>,
    pub(crate) sent_steer: Option<i8>,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            dragging: false,
            moved: false,
            lx: 0.0,
            ly: 0.0,
            down_x: 0.0,
            down_y: 0.0,
            // No click yet: a first click can never pair with one that did not happen.
            last_click_at: f64::NEG_INFINITY,
            last_click_x: 0.0,
            last_click_y: 0.0,
            held: Vec::new(),
            sent: None,
            sent_throttle: None,
            sent_steer: None,
        }
    }
}

fn key_dir(code: &str) -> Option<Direction> {
    match code {
        "KeyW" | "ArrowUp" => Some(Direction::Up),
        "KeyS" | "ArrowDown" => Some(Direction::Down),
        "KeyA" | "ArrowLeft" => Some(Direction::Left),
        "KeyD" | "ArrowRight" => Some(Direction::Right),
        _ => None,
    }
}

impl Scene {
    /// Pointer, wheel and keyboard input (SCENE-20..25). Returns the intents it raised; the host
    /// wakes the loop on every call (`wake(true)`).
    ///
    /// The scene owns the camera: a wheel step and a drag move it here, and the follow camera
    /// (frame update) re-attaches it the way scene.md 3.10 describes.
    pub fn on_input(&mut self, ev: InputEvent) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        // Phaser clamps the scroll once per rendered frame (`preRender`), and the pointer's world
        // position comes from that clamped state: so a frame has run since the last write.
        self.view.camera.pre_render();
        match ev {
            InputEvent::PointerDown { x, y, button: _ } => self.pointer_down(x, y, &mut out),
            InputEvent::PointerMove { x, y } => self.pointer_move(x, y),
            InputEvent::PointerLeave => {
                self.view.hover = None;
                self.view.cursor_pointer = false;
            }
            InputEvent::PointerUp {
                x,
                y,
                button,
                click_count,
            } => self.pointer_up(x, y, button, click_count, &mut out),
            InputEvent::Wheel { x, y, dx, dy } => {
                let driving = self.my_kart_index().is_some();
                self.view.camera.wheel((x, y), dx, dy, driving);
            }
            InputEvent::KeyDown { code, repeat, mods } => {
                self.key_down(&code, repeat, mods, &mut out);
            }
            InputEvent::KeyUp(code) => {
                // Never gated: a held key can never stick.
                if let Some(i) = self.input.held.iter().position(|c| *c == code) {
                    self.input.held.remove(i);
                    self.flush_keys(&mut out);
                }
            }
            InputEvent::Blur => {
                // Lost focus (tab or window switch): release so the avatar does not run on.
                if !self.input.held.is_empty() {
                    self.input.held.clear();
                    self.flush_keys(&mut out);
                }
            }
        }
        out
    }

    /// Arms the next floor click as "set this zone's arrival point" (the zone settings button).
    pub fn arm_arrival_pick(&mut self) -> Vec<SceneIntent> {
        self.view.arrive_pick_active = true;
        vec![SceneIntent::Status(
            "Click a floor tile to set where players arrive in this zone.".to_owned(),
        )]
    }

    /// `blocked(e)`: a hotkey is ignored while Ctrl, Meta or Alt is held, while the viewer has no
    /// avatar, while the arcade is open, while a text field has focus, or while Matrix owns it.
    /// Shift does not block.
    fn blocked(&self, mods: Mods) -> bool {
        mods.ctrl
            || mods.meta
            || mods.alt
            || self.view.my_player_id.is_none()
            || self.focus.arcade_open
            || self.focus.text_field
            || self.focus.matrix
    }

    /// Whether a key press would be consumed by the scene (the TypeScript's `preventDefault`):
    /// a movement key, E, C, M (with a call), Space (in a kart). The host uses it to keep egui
    /// from also seeing the key.
    pub fn consumes_key(&self, code: &str, repeat: bool, mods: Mods) -> bool {
        if repeat || self.blocked(mods) {
            return false;
        }
        key_dir(code).is_some()
            || matches!(code, "KeyE" | "KeyC")
            || (code == "KeyM" && self.calls.media_connected)
            || (code == "Space" && self.my_kart_index().is_some())
    }

    fn key_down(&mut self, code: &str, repeat: bool, mods: Mods, out: &mut Vec<SceneIntent>) {
        // F8 toggles the perf overlay on EVERY keydown, auto-repeat included, ungated.
        if code == "F8" {
            out.push(SceneIntent::TogglePerf);
        }
        if repeat || self.blocked(mods) {
            return;
        }
        if key_dir(code).is_some() {
            if !self.input.held.iter().any(|c| c == code) {
                self.input.held.push(code.to_owned());
            }
            self.flush_keys(out);
            return;
        }
        match code {
            // Get in or out of a kart. A request and nothing more: the server decides.
            "KeyE" => {
                out.push(SceneIntent::Send(ClientMsg::KartBoard));
                // Whatever was held meant something else a moment ago; make the next flush say so.
                self.input.sent = None;
                self.input.sent_throttle = None;
                self.input.sent_steer = None;
            }
            "Space" => {
                if self.my_kart_index().is_some() {
                    out.push(SceneIntent::Send(ClientMsg::UseKartItem));
                }
            }
            "KeyC" => {
                let sitting = self
                    .view
                    .my_player_id
                    .and_then(|id| self.view.characters.get(id))
                    .is_some_and(|c| c.state == Some(CharacterState::Sit));
                out.push(SceneIntent::Send(ClientMsg::PlayerSit(!sitting)));
            }
            "KeyM" if self.calls.media_connected => out.push(SceneIntent::ToggleMic),
            _ => {}
        }
    }

    /// `flush()`: the same eight keys, read two ways. In a kart W is throttle rather than north;
    /// which one applies comes from the world, so there is nothing to toggle and nothing to get
    /// stuck in.
    fn flush_keys(&mut self, out: &mut Vec<SceneIntent>) {
        if self.my_kart_index().is_some() {
            let down = |a: &str, b: &str| self.input.held.iter().any(|c| c == a || c == b);
            let throttle: i8 = if down("KeyW", "ArrowUp") {
                1
            } else if down("KeyS", "ArrowDown") {
                -1
            } else {
                0
            };
            let steer: i8 = if down("KeyD", "ArrowRight") {
                1
            } else if down("KeyA", "ArrowLeft") {
                -1
            } else {
                0
            };
            if Some(throttle) == self.input.sent_throttle && Some(steer) == self.input.sent_steer {
                return;
            }
            self.input.sent_throttle = Some(throttle);
            self.input.sent_steer = Some(steer);
            // So stepping out re-sends the walk direction even if it has not changed.
            self.input.sent = None;
            out.push(SceneIntent::Send(ClientMsg::KartInput { throttle, steer }));
            return;
        }
        self.input.sent_throttle = None;
        self.input.sent_steer = None;
        let dir = self.input.held.last().and_then(|c| key_dir(c));
        if dir == self.input.sent {
            return;
        }
        self.input.sent = dir;
        out.push(SceneIntent::Send(ClientMsg::PlayerDir(
            dir.map(|d| d.as_i32() as u8),
        )));
    }

    fn pointer_down(&mut self, x: f64, y: f64, out: &mut Vec<SceneIntent>) {
        // A press on the world gives the keyboard back to the world (SCENE-28) and closes the open
        // popover; neither consumes the press (SCENE-45).
        out.push(SceneIntent::ReleaseFocus);
        out.push(SceneIntent::DismissPopovers);
        let i = &mut self.input;
        i.dragging = true;
        i.moved = false;
        i.lx = x;
        i.ly = y;
        i.down_x = x;
        i.down_y = y;
    }

    fn pointer_move(&mut self, x: f64, y: f64) {
        let (wx, wy) = self.view.camera.screen_to_world(x, y);
        self.view.hover = self.hit_test(wx, wy);
        self.view.cursor_pointer = self.view.hover.is_some();
        if !self.input.dragging {
            return;
        }
        if !self.input.moved
            && (x - self.input.down_x).abs() + (y - self.input.down_y).abs() > CLICK_DRIFT_PX
        {
            self.input.moved = true;
            // A real pan (not just a click) detaches the follow camera, remembering the
            // CHARACTER's position even while driving (scene.md 3.10, the detach quirk).
            let player = self.player_position(self.view.my_player_id);
            self.view.camera.detach(player);
        }
        // Every move event pans, even before `moved` flips and for any button.
        self.view
            .camera
            .drag_by(x - self.input.lx, y - self.input.ly);
        self.input.lx = x;
        self.input.ly = y;
    }

    fn pointer_up(
        &mut self,
        x: f64,
        y: f64,
        button: u8,
        click_count: u32,
        out: &mut Vec<SceneIntent>,
    ) {
        self.input.dragging = false;
        if self.input.moved {
            return; // a pan drag is not a click
        }
        let (wx, wy) = self.view.camera.screen_to_world(x, y);
        // Arming "set arrival point": takes precedence over everything, needs no avatar.
        if self.view.arrive_pick_active && button == 0 {
            self.view.arrive_pick_active = false;
            let (col, row) = tile_of(wx, wy);
            out.push(SceneIntent::Send(ClientMsg::EditZone {
                id: self.view.zone.clone(),
                label: None,
                arrive: Some(Tile { col, row }),
            }));
            out.push(SceneIntent::Status(format!(
                "Arrival point set to ({col}, {row})."
            )));
            return;
        }
        // Selecting someone stays a single click, whatever the button: a right-click on a
        // character (own avatar included) selects it and does NOT warp.
        if let Some(hit) = self.hit_test(wx, wy) {
            self.view.selection = if self.view.selection == Some(hit) {
                None
            } else {
                Some(hit)
            };
            return;
        }
        self.view.selection = None;
        let doubled = self.is_double_click(x, y, click_count);
        self.input.last_click_at = self.now_ms;
        self.input.last_click_x = x;
        self.input.last_click_y = y;
        if self.view.my_player_id.is_none() {
            return; // spectators can pan, zoom, hover and select, and send nothing
        }
        match button {
            0 => self.left_click(wx, wy, doubled, out),
            2 => {
                // Right-click warp: instant teleport, the server validates the target.
                self.calls.pending_conference = None;
                let (col, row) = tile_of(wx, wy);
                out.push(SceneIntent::Send(ClientMsg::PlayerWarp(Tile { col, row })));
            }
            _ => {}
        }
    }

    /// `isDoubleClick`: the platform's click count when it gives one, else the same-spot (Manhattan
    /// at most 20 px) within 350 ms rule. winit gives no count, so the rule is the primary here
    /// and the OS double-click time is not honoured (a recorded deviation).
    fn is_double_click(&self, x: f64, y: f64, click_count: u32) -> bool {
        if click_count >= 2 {
            return true;
        }
        let i = &self.input;
        self.now_ms - i.last_click_at < DOUBLE_CLICK_MS
            && (x - i.last_click_x).abs() + (y - i.last_click_y).abs() <= CLICK_DRIFT_PX * 2.0
    }

    /// The left-click order (scene.md 3.8): kart, then action / appliance / seat / walk.
    fn left_click(&mut self, wx: f64, wy: f64, doubled: bool, out: &mut Vec<SceneIntent>) {
        // A free kart of mine is a DESTINATION, so it takes two clicks like a tile; either way
        // the click is spent on the kart and never falls through to the tile under it.
        if let Some(kart) = self.kart_hit_test(wx, wy) {
            if doubled {
                self.calls.pending_conference = None;
                out.push(SceneIntent::Send(ClientMsg::KartApproach(kart)));
            }
            return;
        }
        let (col, row) = tile_of(wx, wy);
        let empty = Catalog::default();
        let catalog = self.view.catalog.as_ref().unwrap_or(&empty);
        use tile_queries::ClickTarget as T;
        let target =
            match tile_queries::click_target(&self.view.placements, catalog, col, row, doubled) {
                T::Nothing => Target::Nothing,
                T::ToggleMeeting { col, row, name } => {
                    Target::Toggle(col, row, name.map(str::to_owned))
                }
                T::ActionApproach { col, row } => Target::Action(col, row),
                T::ApplianceApproach { col, row } => Target::Appliance(col, row),
                T::SitAt { col, row } => Target::Sit(col, row),
                T::Move { col, row } => Target::Move(col, row),
            };
        match target {
            Target::Nothing => {}
            Target::Toggle(c, r, name) => self.toggle_conference(c, r, name, out),
            Target::Action(c, r) => {
                self.calls.pending_conference = None;
                out.push(SceneIntent::Send(ClientMsg::ActionApproach(Tile {
                    col: c,
                    row: r,
                })));
            }
            // NOT clearing `pendingConference`, as the TypeScript does not.
            Target::Appliance(c, r) => {
                out.push(SceneIntent::Send(ClientMsg::ApplianceApproach(Tile {
                    col: c,
                    row: r,
                })));
            }
            Target::Sit(c, r) => {
                self.calls.pending_conference = None;
                out.push(SceneIntent::Send(ClientMsg::PlayerSitAt(Tile {
                    col: c,
                    row: r,
                })));
            }
            Target::Move(c, r) => {
                // Navigating away abandons a walk-to-monitor.
                self.calls.pending_conference = None;
                out.push(SceneIntent::Send(ClientMsg::PlayerMove(Tile {
                    col: c,
                    row: r,
                })));
            }
        }
    }

    /// `hitTest`: characters, topmost (front-most) wins, a tie keeps the first. The box is the
    /// skin's size as the store reports it (the tooltip and bubble code use the same answer),
    /// anchored bottom-centre, and a typing character sits 6 px lower.
    pub fn hit_test(&self, wx: f64, wy: f64) -> Option<i32> {
        let mut best: Option<i32> = None;
        let mut best_y = f64::NEG_INFINITY;
        for ch in self.view.characters.values() {
            let typing = ch.state == Some(CharacterState::Type);
            let cy = ch.y() + if typing { 6.0 } else { 0.0 };
            let size = self.view.templates.character_size(&ch.skin);
            if tile_queries::character_hit(ch.x(), ch.y(), typing, size, wx, wy) && cy > best_y {
                best = Some(ch.id);
                best_y = cy;
            }
        }
        best
    }

    /// `kartHitTest`: which of MY free karts is under this point. Only a free one answers, and
    /// only mine (one car per person). The point is rotated INTO kart space by the drawn heading
    /// and tested against the art's own box; the nearest wins, a tie keeps the first.
    pub fn kart_hit_test(&self, wx: f64, wy: f64) -> Option<i32> {
        let me = self.view.my_player_id?;
        let mut best: Option<i32> = None;
        let mut best_d = f64::INFINITY;
        for kt in self.view.karts.values() {
            if kt.driver_id != 0 || kt.owner_id != me {
                continue;
            }
            let (x, y) = (kt.x(), kt.y());
            let a = -kt.draw_heading();
            let (dx, dy) = (wx - x, wy - y);
            let lx = dx * a.cos() - dy * a.sin();
            let ly = dx * a.sin() + dy * a.cos();
            let art = vehicle_art(f64::from(kt.art));
            if lx.abs() > f64::from(art.w) / 2.0 || ly.abs() > f64::from(art.h) / 2.0 {
                continue;
            }
            let d = dx.hypot(dy);
            if d < best_d {
                best = Some(kt.id);
                best_d = d;
            }
        }
        best
    }

    /// `playerPosition(id)`: the interpolated position of a pawn.
    pub(crate) fn player_position(&self, id: Option<i32>) -> Option<(f64, f64)> {
        let c = self.view.characters.get(id?)?;
        Some((c.x(), c.y()))
    }
}

enum Target {
    Nothing,
    Toggle(i32, i32, Option<String>),
    Action(i32, i32),
    Appliance(i32, i32),
    Sit(i32, i32),
    Move(i32, i32),
}

/// `Math.floor(world / TILE_SIZE)`.
fn tile_of(wx: f64, wy: f64) -> (i32, i32) {
    ((wx / 16.0).floor() as i32, (wy / 16.0).floor() as i32)
}
