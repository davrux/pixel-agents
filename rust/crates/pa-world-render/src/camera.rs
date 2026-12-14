//! The camera (RENDER-02..06, RENDER-50, SCENE-26, 41..43): Phaser's camera model — zoom about the
//! viewport centre, a scroll clamped to `cameraBounds` with Phaser's exact formula, default zoom
//! 1.5, wheel steps ×1.1 / ×0.9 toward the pointer, floor `minZoom()`, ceiling 14 — plus the follow
//! camera (detached by a drag, re-attached when the followed point moves) and the drive camera
//! (look-ahead along the heading and a speed zoom).
//!
//! [`WorldCamera`] is public: UI crates place overlays (tooltips, name labels, chat bubbles) with
//! [`WorldCamera::world_to_screen`]. Following follows `camera_follow` of the one
//! `pa_client_core::settings::ViewerSettings`, which `settingsLoaded` and the settings panel set.

use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use pa_client_core::UiFocus;
use pa_client_core::net::{ServerMsg, Viewer, ZoneData};
use pa_client_core::settings::ViewerSettings;
use pa_proto::{Character, Kart, Pawn, PawnPos};

use crate::clock::FrameClock;
use crate::karts::KartView;
use crate::shared::camera_math::{Cam, camera_bounds, min_zoom, wheel_zoom};
use crate::shared::constants::{DEFAULT_ZOOM, MAX_ZOOM, TILE};
use crate::shared::kart::{SPEED_ZOOM_EASE_PER_SEC, ease_towards, look_ahead, speed_zoom};

/// How far the world is drawn above where the arithmetic puts it, in screen px. At the default zoom
/// of 1.5 a sprite on whole pixels has every second source row end EXACTLY on a pixel centre, so
/// which of the two rows that screen row shows is decided by float error, and the y-up world here
/// decides it the other way than the original's y-down one: every third screen row of every sprite
/// showed the row above where Phaser shows the row below (measured on uponu, 2026-12-04: desks,
/// cars and chairs each off by one screen row in three). A 64th of a pixel moves no edge and makes
/// the tie go the original's way on every GPU, not only where the error happens to agree.
const TIE_BREAK_PX: f32 = 1.0 / 64.0;

/// Our own pawn's engine id: `viewerIdentity.playerId`, replaced by `playerSpawned.playerId`.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct OwnPawn(pub Option<i32>);

#[derive(Resource, Debug, Clone)]
pub struct WorldCamera {
    pub cam: Cam,
    /// The zoom the wheel sets; the drive zoom multiplies it.
    pub base_zoom: f32,
    pub drive_zoom: f32,
    /// The viewport in logical px: the column of the window between the two docks.
    pub view: Vec2,
    /// Where that column starts (the left dock's width) and the offset of its centre from the
    /// window's, both logical px. The game's canvas is the column; the picture is drawn through a
    /// full-window camera shifted by `shift`, so every Bevy projection call stays right.
    pub left: f32,
    pub shift: f32,
    /// The map in world px.
    pub office: Vec2,
    /// `settingsLoaded.cameraFollow !== false`.
    pub follow: bool,
    pub detached: bool,
    pub detach_at: Option<Vec2>,
    /// Whether our own pawn is driving this frame.
    pub driving: bool,
    zone: Option<String>,
}

impl Default for WorldCamera {
    fn default() -> Self {
        WorldCamera {
            cam: Cam::default(),
            base_zoom: DEFAULT_ZOOM,
            drive_zoom: 1.0,
            view: Vec2::new(1400.0, 820.0),
            left: 0.0,
            shift: 0.0,
            office: Vec2::ZERO,
            follow: true,
            detached: false,
            detach_at: None,
            driving: false,
            zone: None,
        }
    }
}

impl WorldCamera {
    pub fn world_to_screen(&self, world: Vec2) -> Vec2 {
        let (x, y) = self.cam.world_to_screen(world.x, world.y, self.view.x, self.view.y);
        Vec2::new(x + self.left, y)
    }

    pub fn screen_to_world(&self, screen: Vec2) -> Vec2 {
        let (x, y) = self.cam.screen_to_world(screen.x - self.left, screen.y, self.view.x, self.view.y);
        Vec2::new(x, y)
    }

    /// Follow on or off; turning it on re-centres at once.
    pub fn set_follow(&mut self, on: bool) {
        self.follow = on;
        if on {
            self.detached = false;
            self.detach_at = None;
        }
    }

    fn min_zoom(&self) -> f32 {
        min_zoom(self.view.x, self.view.y, self.office.x, self.office.y)
    }

    fn apply_bounds(&mut self) {
        if self.office.x > 0.0 {
            self.cam.bounds = Some(camera_bounds(
                self.view.x,
                self.view.y,
                self.cam.zoom,
                self.office.x,
                self.office.y,
                self.driving,
            ));
        }
    }

    /// `applyZoom`: the only writer of the camera zoom.
    fn apply_zoom(&mut self) {
        let want = (self.base_zoom * self.drive_zoom).clamp(self.min_zoom(), MAX_ZOOM);
        if (self.cam.zoom - want).abs() >= 1e-4 {
            self.cam.zoom = want;
            self.apply_bounds();
        }
    }

    /// One wheel event: zoom toward the pointer (`p` in screen px).
    pub fn wheel(&mut self, dy: f32, p: Option<Vec2>) {
        self.base_zoom = wheel_zoom(self.base_zoom, dy, self.min_zoom());
        let before = self.cam.zoom;
        self.apply_zoom();
        let after = self.cam.zoom;
        if after != before
            && let Some(p) = p
        {
            let k = 1.0 / before - 1.0 / after;
            self.cam.scroll_x += (p.x - self.left - self.view.x / 2.0) * k;
            self.cam.scroll_y += (p.y - self.view.y / 2.0) * k;
        }
    }

    /// A drag: the scroll moves with the pointer (`delta` in screen px).
    pub fn pan(&mut self, delta: Vec2) {
        self.cam.scroll_x -= delta.x / self.cam.zoom;
        self.cam.scroll_y -= delta.y / self.cam.zoom;
    }
}

pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorldCamera>()
            .init_resource::<OwnPawn>()
            .add_systems(Startup, spawn_camera)
            .add_systems(PreUpdate, (own_pawn, settings))
            .add_systems(PostUpdate, update_camera.after(crate::karts::KartsSet));
    }
}

fn spawn_camera(mut commands: Commands) {
    commands.spawn((Camera2d, Projection::Orthographic(OrthographicProjection::default_2d())));
}

fn own_pawn(viewer: Res<Viewer>, mut msgs: MessageReader<ServerMsg>, mut own: ResMut<OwnPawn>) {
    if viewer.is_changed() {
        own.set_if_neq(OwnPawn(viewer.player_id));
    }
    for m in msgs.read() {
        if m.ty == "playerSpawned" {
            own.set_if_neq(OwnPawn(m.i64("playerId").map(|v| v as i32)));
        }
    }
}

/// The one `ViewerSettings` (core): `settingsLoaded` and the settings panel both change it.
fn settings(settings: Res<ViewerSettings>, mut cam: ResMut<WorldCamera>) {
    if settings.is_changed() && cam.follow != settings.camera_follow {
        cam.set_follow(settings.camera_follow);
    }
}

/// The world point our own pawn is followed by: the drive pose while driving, else the figure.
pub fn follow_target(
    own: Option<i32>,
    chars: &Query<(&Pawn, &PawnPos), With<Character>>,
    karts: &Query<(&PawnPos, &Kart, Option<&KartView>)>,
) -> (Option<Vec2>, Option<(Vec2, f32, f32)>) {
    let Some(id) = own else { return (None, None) };
    let figure = chars.iter().find(|(p, _)| p.id == id).map(|(_, pos)| pos.0);
    let kart = karts.iter().find(|(_, k, _)| k.driver_id == id).map(|(pos, k, v)| {
        let h = v.map(|v| v.heading).unwrap_or(k.heading as f32 / 100.0);
        (pos.0, h, (k.vx as f32).hypot(k.vy as f32))
    });
    (figure, kart)
}

#[allow(clippy::too_many_arguments)]
fn update_camera(
    clock: Res<FrameClock>,
    data: Res<ZoneData>,
    own: Res<OwnPawn>,
    focus: Res<UiFocus>,
    windows: Query<&Window>,
    docks: Res<pa_client_core::Docks>,
    probe_docks: Res<pa_client_core::ProbeDocks>,
    mut overlay: ResMut<pa_client_core::OverlayShift>,
    mut wheel: MessageReader<MouseWheel>,
    chars: Query<(&Pawn, &PawnPos), With<Character>>,
    karts: Query<(&PawnPos, &Kart, Option<&KartView>)>,
    mut wc: ResMut<WorldCamera>,
    mut cam: Query<(&mut Transform, &mut Projection), With<Camera2d>>,
) {
    let Ok(window) = windows.single() else { return };
    let docks = probe_docks.0.unwrap_or(*docks);
    let (dl, dr) = (docks.left.max(0.0), docks.right.max(0.0));
    let dl = dl.min(window.width() - 1.0);
    let dr = dr.min(window.width() - dl - 1.0);
    let view = Vec2::new(window.width() - dl - dr, window.height());
    let wc = &mut *wc;
    wc.left = dl;
    wc.shift = (dl - dr) / 2.0;
    if wc.view != view {
        wc.view = view;
        wc.apply_bounds();
    }
    if let Some(layout) = &data.layout {
        let office = Vec2::new(layout.cols as f32 * TILE, layout.rows as f32 * TILE);
        if wc.office != office {
            wc.office = office;
            wc.apply_bounds();
        }
        // First layout of a zone visit: zoom 1.5, centred on the map.
        if wc.zone != data.zone {
            wc.zone = data.zone.clone();
            wc.base_zoom = DEFAULT_ZOOM;
            wc.cam.zoom = DEFAULT_ZOOM;
            wc.apply_bounds();
            wc.cam.center_on(office.x / 2.0, office.y / 2.0, view.x, view.y);
            wc.detached = false;
            wc.detach_at = None;
        }
    }
    // The wheel: one step per event whatever its magnitude.
    let cursor = window.cursor_position();
    for ev in wheel.read() {
        if !focus.pointer {
            // `wheel_zoom` takes the browser's `deltaY`, which is positive for a turn TOWARDS the
            // user (zoom out). Bevy's `y` is positive for a turn away, so the sign flips here;
            // passed through as it was, every turn zoomed the wrong way.
            wc.wheel(-ev.y, cursor);
        }
    }
    let (figure, kart) = follow_target(own.0, &chars, &karts);
    let driving = kart.is_some();
    if driving != wc.driving {
        wc.driving = driving;
        wc.apply_bounds();
    }
    let speed = kart.map(|k| k.2).unwrap_or(0.0);
    wc.drive_zoom = ease_towards(
        wc.drive_zoom,
        if driving { speed_zoom(speed) } else { 1.0 },
        (clock.delta_ms / 1000.0) as f32,
        SPEED_ZOOM_EASE_PER_SEC,
    );
    wc.apply_zoom();
    // Follow: the drive pose or the figure, unless a drag detached it (re-engaged once the target
    // moved more than half a pixel from where it was at the drag).
    let target = kart.map(|(p, h, s)| Vec2::from(look_ahead(p.x, p.y, h, s))).or(figure);
    if wc.follow
        && let Some(t) = target
    {
        if wc.detached
            && wc
                .detach_at
                .is_none_or(|d| (t.x - d.x).abs() > 0.5 || (t.y - d.y).abs() > 0.5)
        {
            wc.detached = false;
            wc.detach_at = None;
        }
        if !wc.detached {
            wc.cam.center_on(t.x, t.y, view.x, view.y);
        }
    }
    // What the original's overlays anchor to: the follow target before the clamp (see `OverlayShift`).
    let followed = wc.follow && !wc.detached && target.is_some();
    let unclamped = target.filter(|_| followed);
    wc.cam.clamp(view.x, view.y);
    let (mx, my) = wc.cam.mid(view.x, view.y);
    let shift = unclamped.map_or(Vec2::ZERO, |t| Vec2::new(mx - t.x, my - t.y) * wc.cam.zoom);
    if overlay.0 != shift {
        overlay.0 = shift;
    }
    for (mut t, mut p) in &mut cam {
        t.translation.x = mx - wc.shift / wc.cam.zoom;
        t.translation.y = -my - TIE_BREAK_PX / wc.cam.zoom;
        if let Projection::Orthographic(o) = p.as_mut()
            && (o.scale - 1.0 / wc.cam.zoom).abs() > f32::EPSILON
        {
            o.scale = 1.0 / wc.cam.zoom;
        }
    }
}
