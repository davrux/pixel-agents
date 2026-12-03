//! The engine → replicated-component mapping: `syncCharacters`, `syncPets`, `syncKarts`,
//! `syncRace` and `syncFurnitureOn` of `SimRoom.ts`, as pure functions from a zone to component
//! values. The Bevy layer writes a component only when the value differs, so change detection
//! (and with it replication) fires for what actually changed.
//!
//! Every value fed from the simulation is coerced and clamped where it enters a typed field
//! (AGENTS.md § Security): a NaN passes a uint8 quietly in TypeScript, and here an `as` cast
//! saturates rather than wraps.

use pa_proto::{Character, CharacterInfo, Kart, Pawn, PawnPos, Pet, Race, Slicks};
use pa_race::racer_names::RACE_DIFFICULTIES;
use pa_sim::engine::characters::is_reading_tool;
use pa_sim::types::ControllerKind;

use crate::room::Zone;

/// Round and clamp a float into an integer range (`Math.round` then clamp; NaN → 0).
fn clamp_round(v: f64, lo: f64, hi: f64) -> f64 {
    let r = v.round();
    if r.is_nan() { 0.0 } else { r.clamp(lo, hi) }
}

/// One character pawn's components.
pub fn character(zone: &mut Zone, id: i32, now_ms: f64) -> Option<(PawnPos, Pawn, Character, CharacterInfo)> {
    let human = zone.os.get_character(id)?.controller == ControllerKind::Human;
    let work_status = if human {
        zone.fresh_work_status(id, now_ms)
    } else {
        String::new()
    };
    let voice = if human {
        zone.voice_channels.get(&id).cloned().unwrap_or_default()
    } else {
        String::new()
    };
    let activity = zone.activity.get(&id).cloned().unwrap_or_default();
    let os = &zone.os;
    let ch = os.get_character(id)?;
    let pos = PawnPos(bevy::math::Vec2::new(ch.x as f32, ch.y as f32));
    let pawn = Pawn {
        id: ch.id,
        dir: ch.dir as u8,
        state: ch.state.as_str().to_owned(),
        controller: ch.controller as u8,
    };
    let c = Character {
        pose: os.character_pose(ch).as_str().to_owned(),
        skin: ch.skin.clone(),
        is_active: ch.is_active,
        reading: is_reading_tool(ch.current_tool.as_deref(), &os.provider_caps),
        bubble: ch.bubble_type.map(|b| b.as_str().to_owned()).unwrap_or_default(),
        bubble_timer: ch.bubble_timer as f32,
        matrix_effect: ch.matrix_effect.map(|m| m.as_str().to_owned()).unwrap_or_default(),
        matrix_effect_timer: ch.matrix_effect_timer as f32,
        warp_style: ch.warp_style.map(|w| w.as_str().to_owned()).unwrap_or_default(),
        helmet: ch.helmet.clone(),
        afk: ch.afk,
        work_status,
        voice_channel: voice,
    };
    let info = CharacterInfo {
        is_subagent: ch.is_subagent,
        folder_name: ch.folder_name.clone().unwrap_or_default(),
        team_name: ch.team_name.clone().unwrap_or_default(),
        agent_name: ch.agent_name.clone().unwrap_or_default(),
        is_team_lead: ch.is_team_lead.unwrap_or(false),
        activity,
        input_tokens: ch.input_tokens,
        output_tokens: ch.output_tokens,
    };
    Some((pos, pawn, c, info))
}

/// One pet's components (`PetSync`): every pawn says what drives it, pets included.
pub fn pet(zone: &Zone, id: i32) -> Option<(PawnPos, Pawn, Pet)> {
    let p = zone.os.pets.get(&id)?;
    Some((
        PawnPos(bevy::math::Vec2::new(p.x as f32, p.y as f32)),
        Pawn {
            id: p.id,
            dir: p.dir as u8,
            state: p.state.as_str().to_owned(),
            controller: ControllerKind::Pet as u8,
        },
        Pet {
            kind: p.kind.wire(),
            variant: p.variant.min(255) as u8,
            frame: (p.frame & 0xff) as u8,
            effect: p.effect.map(|e| e.as_str().to_owned()).unwrap_or_default(),
            effect_timer: p.effect_timer as f32,
            rest_lift: clamp_round(p.rest_lift, 0.0, 65535.0) as u16,
            // 0 = nobody: no pet has id 0, so the zero value cannot be mistaken for a partner.
            scuffle_partner_id: p.scuffle_partner_id.unwrap_or(0),
        },
    ))
}

/// One kart's components (`KartSync`). Heading as hundredths of a radian, normalised first.
pub fn kart(zone: &Zone, id: i32) -> Option<(PawnPos, Pawn, Kart)> {
    let os = &zone.os;
    let k = os.karts.get(&id)?;
    let race = os.race_info();
    let entry = race.entry(k.id);
    let tau = std::f64::consts::PI * 2.0;
    let turn = ((k.heading % tau) + tau) % tau;
    Some((
        PawnPos(bevy::math::Vec2::new(k.x as f32, k.y as f32)),
        Pawn {
            id: k.id,
            dir: 0,
            state: k.state.as_str().to_owned(),
            controller: if k.driver_id.is_none() {
                ControllerKind::None as u8
            } else {
                ControllerKind::Human as u8
            },
        },
        Kart {
            heading: clamp_round(turn * 100.0, 0.0, 65535.0) as u16,
            driver_id: k.driver_id.unwrap_or(0),
            lap: k.lap.clamp(0, 255) as u8,
            gate: k.gate.min(255) as u8,
            finished: k.finished,
            sliding: k.sliding,
            place: entry.map_or(0, |e| e.place.clamp(0, 255)) as u8,
            last_lap_ms: clamp_round(entry.map_or(k.last_lap_ms, |e| e.last_lap_ms), 0.0, f64::from(u32::MAX)) as u32,
            best_lap_ms: clamp_round(entry.map_or(k.best_lap_ms, |e| e.best_lap_ms), 0.0, f64::from(u32::MAX)) as u32,
            total_ms: clamp_round(
                entry.and_then(|e| e.finished_ms).unwrap_or(0.0),
                0.0,
                f64::from(u32::MAX),
            ) as u32,
            art: k.art.min(255) as u8,
            progress: clamp_round(os.kart_progress(k.id) * 100.0, 0.0, 65535.0) as u16,
            wrong_way: k.wrong_way,
            vx: clamp_round(k.vx, -32768.0, 32767.0) as i16,
            vy: clamp_round(k.vy, -32768.0, 32767.0) as i16,
            item: k.item as u8,
            shield_tenths: clamp_round(k.shield_ms / 100.0, 0.0, 255.0) as u8,
            rescued: k.rescue_ms > 0.0,
            owner_id: k.owner_id.unwrap_or(0),
        },
    ))
}

/// `RaceSync`.
pub fn race(zone: &Zone) -> Race {
    let os = &zone.os;
    let r = os.race_info();
    let setup = os.race_setup();
    let track = os.race_track();
    let ms = |v: f64| clamp_round(v, 0.0, f64::from(u32::MAX)) as u32;
    let by = |s: &str| s.chars().take(64).collect::<String>();
    Race {
        phase: r.phase.index(),
        timer_ms: ms(r.timer_ms),
        laps: r.laps.min(255) as u8,
        sprint: track.is_some_and(|t| t.sprint),
        entries: r.entries.len().min(255) as u8,
        final_lap: r.final_lap,
        record_lap_ms: ms(r.record_lap_ms),
        record_race_ms: ms(r.record_race_ms),
        record_lap_by: by(&zone.records.lap_by),
        record_race_by: by(&zone.records.race_by),
        setup_laps: setup.laps.min(255) as u8,
        setup_bots: setup.bots.min(255) as u8,
        setup_countdown: clamp_round(setup.countdown_sec, 0.0, 255.0) as u8,
        setup_difficulty: RACE_DIFFICULTIES
            .iter()
            .position(|d| *d == setup.difficulty)
            .unwrap_or(0) as u8,
        grid_slots: track.map_or(0, |t| t.grid.len().min(255)) as u8,
        setup_gadgets: setup
            .gadgets
            .iter()
            .fold(0u32, |m, k| m | (1 << ((*k as u32).saturating_sub(1)))) as u8,
    }
}

/// `RoomState.slicks`: oil, packed `row * cols + col`.
pub fn slicks(zone: &Zone) -> Slicks {
    let cols = zone.os.layout.cols.max(0);
    Slicks(
        zone.os
            .oil_slicks()
            .into_iter()
            .map(|(c, r)| (r.max(0) * cols + c.max(0)) as u32)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamping_rounds_and_saturates() {
        assert_eq!(clamp_round(f64::NAN, 0.0, 9.0), 0.0);
        assert_eq!(clamp_round(1e12, 0.0, 255.0), 255.0);
        assert_eq!(clamp_round(-3.6, -32768.0, 32767.0), -4.0);
    }
}
