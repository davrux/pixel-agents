//! Input on the world (SCENE-20..25, 28, 33, 39): the pointer model of `OfficeScene` (any button
//! drags the map; a press that moved more than 10 px is a pan, not a click; a click on a character
//! selects it; a left click on my own free kart, a click action, an appliance or a seat asks the
//! server to go there, a double click on floor walks; a right click warps), and the keyboard
//! (WASD / arrows walk with a held-key stack, or drive while in a kart; E boards, Space fires the
//! held item, C sits).
//!
//! Every send is a request the server validates (invariant 7). Nothing is sent while the chrome
//! holds the pointer or the keyboard ([`UiFocus`]), nor without an own pawn (spectators can pan,
//! zoom, hover and select).
//!
//! [`WorldPointer`] is public: what is under the cursor, for a tooltip or hover UI elsewhere.

use bevy::prelude::*;
use pa_client_core::net::{Outbox, ZoneData};
use pa_client_core::{ClaimedClick, UiFocus, WorldClickClaim};
use pa_proto::{Character, Kart, Pawn, PawnPos};
use serde_json::json;

use crate::art::ArtStore;
use crate::camera::{OwnPawn, WorldCamera};
use crate::clock::FrameClock;
use crate::karts::KartView;
use crate::map::MapState;
use crate::shared::constants::*;
use crate::shared::furniture::{action_at, appliance_at, is_seat_tile};
use crate::shared::kart::{VEHICLE_H, VEHICLE_W};
use pa_world::layout::Action;

/// What is under the cursor this frame, and what is selected.
#[derive(Resource, Default, Debug, Clone)]
pub struct WorldPointer {
    /// Cursor in logical screen px, None when outside the window.
    pub screen: Option<Vec2>,
    /// The world point under the cursor (engine px, y down).
    pub world: Option<Vec2>,
    pub cell: Option<(i32, i32)>,
    /// The character under the cursor (front-most), its entity and engine id.
    pub hovered: Option<(Entity, i32)>,
    /// The character selected by a click (toggled by clicking it again).
    pub selected: Option<(Entity, i32)>,
}

/// A click on a `meetingRoom` piece, for the conference UI to act on (it sends `actionApproach`,
/// `meetingRoomLeave` and `meetingRoomToken` as `toggleConference` does). The world sends nothing
/// for it itself.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct ConferenceClick {
    pub col: i32,
    pub row: i32,
    pub name: Option<String>,
}

#[derive(Resource, Default)]
struct PointerState {
    button: Option<MouseButton>,
    moved: bool,
    down: Vec2,
    last: Vec2,
    last_click_at: f64,
    last_click: Vec2,
}

#[derive(Resource, Default)]
struct KeyState {
    held: Vec<KeyCode>,
    /// The last walk direction sent (`null` = none held).
    sent_dir: Option<u8>,
    sent_kart: Option<(i32, i32)>,
    kart_sent_at: f64,
}

pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorldPointer>()
            .init_resource::<PointerState>()
            .init_resource::<KeyState>()
            .add_message::<ConferenceClick>()
            .add_systems(Update, (hover, pointer, keyboard).chain());
    }
}

/// `hitTest` (OfficeScene.ts:2538): bottom-centre boxes of `w × 24·h/32`, typing figures 6 px
/// lower; the front-most (greatest y) wins, the first on a tie.
pub fn hit_character(
    world: Vec2,
    chars: &Query<(Entity, &Pawn, &PawnPos, &Character)>,
    art: &ArtStore,
) -> Option<(Entity, i32)> {
    let mut best: Option<(f32, Entity, i32)> = None;
    for (e, p, pos, ch) in chars {
        let (w, h) = art
            .sheet(&ch.skin)
            .map(|s| (s.frame_w as f32, s.frame_h as f32))
            .unwrap_or((16.0, 32.0));
        let cy = pos.0.y
            + if p.state == "type" {
                CHARACTER_SITTING_OFFSET_PX
            } else {
                0.0
            };
        let hit_h = CHARACTER_HIT_HEIGHT * h / 32.0;
        if (world.x - pos.0.x).abs() <= w / 2.0
            && world.y >= cy - hit_h
            && world.y <= cy
            && best.is_none_or(|b| cy > b.0)
        {
            best = Some((cy, e, p.id));
        }
    }
    best.map(|(_, e, id)| (e, id))
}

/// `kartHitTest`: only my own free kart; the pointer rotated into kart space; nearest wins.
fn hit_kart(world: Vec2, own: i32, karts: &Query<(&Pawn, &PawnPos, &Kart, Option<&KartView>)>) -> Option<i32> {
    let mut best: Option<(f32, i32)> = None;
    for (p, pos, k, v) in karts {
        if k.driver_id != 0 || k.owner_id != own {
            continue;
        }
        let a = -v.map(|v| v.heading).unwrap_or(k.heading as f32 / 100.0);
        let d = world - pos.0;
        let lx = d.x * a.cos() - d.y * a.sin();
        let ly = d.x * a.sin() + d.y * a.cos();
        if lx.abs() <= VEHICLE_W as f32 / 2.0 && ly.abs() <= VEHICLE_H as f32 / 2.0 {
            let dist = d.length();
            if best.is_none_or(|b| dist < b.0) {
                best = Some((dist, p.id));
            }
        }
    }
    best.map(|b| b.1)
}

fn hover(
    windows: Query<&Window>,
    wc: Res<WorldCamera>,
    art: Res<ArtStore>,
    chars: Query<(Entity, &Pawn, &PawnPos, &Character)>,
    mut ptr: ResMut<WorldPointer>,
) {
    let screen = windows.single().ok().and_then(|w| w.cursor_position());
    ptr.screen = screen;
    ptr.world = screen.map(|s| wc.screen_to_world(s));
    ptr.cell = ptr
        .world
        .map(|w| ((w.x / TILE).floor() as i32, (w.y / TILE).floor() as i32));
    ptr.hovered = ptr.world.and_then(|w| hit_character(w, &chars, &art));
    if let Some((e, _)) = ptr.selected
        && chars.get(e).is_err()
    {
        ptr.selected = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn pointer(
    buttons: Res<ButtonInput<MouseButton>>,
    focus: Res<UiFocus>,
    clock: Res<FrameClock>,
    own: Res<OwnPawn>,
    data: Res<ZoneData>,
    map: Res<MapState>,
    figures: Query<(&Pawn, &PawnPos), With<Character>>,
    karts: Query<(&Pawn, &PawnPos, &Kart, Option<&KartView>)>,
    mut ptr: ResMut<WorldPointer>,
    mut st: ResMut<PointerState>,
    mut wc: ResMut<WorldCamera>,
    mut outbox: ResMut<Outbox>,
    mut conference: MessageWriter<ConferenceClick>,
    mut claim: ResMut<WorldClickClaim>,
    mut claimed: MessageWriter<ClaimedClick>,
) {
    let Some(p) = ptr.screen else {
        if let Some(b) = st.button
            && buttons.just_released(b)
        {
            st.button = None;
        }
        return;
    };
    // Press: any button starts a drag (unless the chrome holds the pointer).
    if st.button.is_none() && !focus.pointer {
        for b in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            if buttons.just_pressed(b) {
                *st = PointerState {
                    button: Some(b),
                    moved: false,
                    down: p,
                    last: p,
                    ..std::mem::take(&mut *st)
                };
                break;
            }
        }
    }
    let Some(button) = st.button else { return };
    // Drag: the map follows the pointer; past 10 px (Manhattan) it is a pan and detaches the camera.
    if p != st.last {
        if !st.moved && (p.x - st.down.x).abs() + (p.y - st.down.y).abs() > CLICK_DRIFT_PX {
            st.moved = true;
            if !wc.detached {
                wc.detached = true;
                wc.detach_at = own
                    .0
                    .and_then(|id| figures.iter().find(|(f, _)| f.id == id).map(|(_, pos)| pos.0));
            }
        }
        let d = p - st.last;
        wc.pan(d);
        st.last = p;
    }
    if !buttons.just_released(button) {
        return;
    }
    st.button = None;
    if st.moved {
        return;
    }
    let Some(world) = ptr.world else { return };
    // A UI area claimed this click (e.g. "Set arrival point"): it is theirs, not ours.
    if button == MouseButton::Left
        && let Some(by) = claim.take()
    {
        claimed.write(ClaimedClick {
            by,
            col: (world.x / TILE).floor() as i32,
            row: (world.y / TILE).floor() as i32,
            world,
        });
        return;
    }
    // A character under the pointer: toggle selection, whatever the button.
    if let Some(hit) = ptr.hovered {
        ptr.selected = if ptr.selected.map(|s| s.0) == Some(hit.0) {
            None
        } else {
            Some(hit)
        };
        return;
    }
    ptr.selected = None;
    let now = clock.now_ms;
    let doubled = now - st.last_click_at < DOUBLE_CLICK_MS
        && (p.x - st.last_click.x).abs() + (p.y - st.last_click.y).abs() <= 2.0 * CLICK_DRIFT_PX;
    st.last_click_at = now;
    st.last_click = p;
    let Some(me) = own.0 else { return };
    let (col, row) = ((world.x / TILE).floor() as i32, (world.y / TILE).floor() as i32);
    match button {
        MouseButton::Right => outbox.send("playerWarp", json!({ "col": col, "row": row })),
        MouseButton::Left => {
            if let Some(kart_id) = hit_kart(world, me, &karts) {
                if doubled {
                    outbox.send("kartApproach", json!({ "kartId": kart_id }));
                }
                return;
            }
            let Some(cat) = &data.catalog else { return };
            let action = action_at(cat, &map.placements, col, row);
            let appliance = appliance_at(cat, &map.placements, col, row);
            let seat = is_seat_tile(cat, &map.placements, col, row);
            if doubled && (action.is_some() || appliance.is_some() || seat) {
                return;
            }
            if let Some(a) = action {
                if let Action::MeetingRoom { meeting_room_name, .. } = a.action {
                    conference.write(ConferenceClick {
                        col: a.col,
                        row: a.row,
                        name: meeting_room_name.clone().or(a.name.map(str::to_owned)),
                    });
                } else {
                    outbox.send("actionApproach", json!({ "col": a.col, "row": a.row }));
                }
            } else if let Some(a) = appliance {
                outbox.send("applianceApproach", json!({ "col": a.col, "row": a.row }));
            } else if seat {
                outbox.send("playerSitAt", json!({ "col": col, "row": row }));
            } else if doubled {
                outbox.send("playerMove", json!({ "col": col, "row": row }));
            }
        }
        _ => {}
    }
}

fn key_dir(k: KeyCode) -> Option<u8> {
    match k {
        KeyCode::KeyW | KeyCode::ArrowUp => Some(3),
        KeyCode::KeyS | KeyCode::ArrowDown => Some(0),
        KeyCode::KeyA | KeyCode::ArrowLeft => Some(1),
        KeyCode::KeyD | KeyCode::ArrowRight => Some(2),
        _ => None,
    }
}

/// While driving, the controls are re-sent this often: they travel on an unreliable channel
/// (only the newest matters), so a lost change must not leave a kart stuck at full throttle.
const KART_RESEND_MS: f64 = 200.0;

#[allow(clippy::too_many_arguments)]
fn keyboard(
    keys: Res<ButtonInput<KeyCode>>,
    focus: Res<UiFocus>,
    clock: Res<FrameClock>,
    own: Res<OwnPawn>,
    windows: Query<&Window>,
    figures: Query<(&Pawn, &PawnPos), With<Character>>,
    karts: Query<&Kart>,
    mut st: ResMut<KeyState>,
    mut outbox: ResMut<Outbox>,
) {
    let modifier = keys.any_pressed([
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::AltLeft,
        KeyCode::AltRight,
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
    ]);
    let blocked = modifier || own.0.is_none() || focus.keyboard;
    let in_kart = own.0.is_some_and(|id| karts.iter().any(|k| k.driver_id == id));
    let mut dirty = false;
    for k in keys.get_just_released() {
        if key_dir(*k).is_some() {
            st.held.retain(|h| h != k);
            dirty = true;
        }
    }
    if windows.iter().all(|w| !w.focused) && !st.held.is_empty() {
        st.held.clear();
        dirty = true;
    }
    if !blocked {
        for k in keys.get_just_pressed() {
            if key_dir(*k).is_some() && !st.held.contains(k) {
                st.held.push(*k);
                dirty = true;
            }
        }
        if keys.just_pressed(KeyCode::KeyE) {
            outbox.send("kartBoard", json!({}));
            st.sent_dir = None;
            st.sent_kart = None;
            dirty = true;
        }
        if keys.just_pressed(KeyCode::Space) && in_kart {
            outbox.send("useKartItem", json!({}));
        }
        if keys.just_pressed(KeyCode::KeyC) {
            let sitting = own
                .0
                .is_some_and(|id| figures.iter().any(|(p, _)| p.id == id && p.state == "sit"));
            outbox.send("playerSit", json!({ "sit": !sitting }));
        }
    }
    if in_kart {
        let held = |a: KeyCode, b: KeyCode| st.held.contains(&a) || st.held.contains(&b);
        let throttle = if held(KeyCode::KeyW, KeyCode::ArrowUp) {
            1
        } else if held(KeyCode::KeyS, KeyCode::ArrowDown) {
            -1
        } else {
            0
        };
        let steer = if held(KeyCode::KeyD, KeyCode::ArrowRight) {
            1
        } else if held(KeyCode::KeyA, KeyCode::ArrowLeft) {
            -1
        } else {
            0
        };
        let changed = st.sent_kart != Some((throttle, steer));
        if changed || clock.now_ms - st.kart_sent_at >= KART_RESEND_MS {
            st.sent_kart = Some((throttle, steer));
            st.sent_dir = None;
            st.kart_sent_at = clock.now_ms;
            outbox.kart_input(json!({ "throttle": throttle, "steer": steer }));
        }
        return;
    }
    st.sent_kart = None;
    if !dirty {
        return;
    }
    let dir = st.held.last().and_then(|k| key_dir(*k));
    if dir == st.sent_dir {
        return;
    }
    st.sent_dir = dir;
    if own.0.is_some() {
        outbox.send("playerDir", json!({ "dir": dir }));
    }
}
