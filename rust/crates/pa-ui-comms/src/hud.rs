//! The top bar's call controls (`refreshCallBar`): while a call is connected, the Audio live dot
//! and the quick mic button with its level equaliser (`🎤`, red while muted, CONFERENCE-73/74).
//! The menu bar is `pa-ui-social`'s, so these sit as a small pill just under its Audio button
//! rather than inside it. Hidden with no connected call (CONFERENCE-132).

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use pa_client_core::egui::{self, Align2, Color32, CornerRadius, Id, Order, Sense, Stroke, StrokeKind, vec2};
use pa_client_core::kit::{self, tok};

use crate::audio_settings::MicLevel;
use crate::conference::{ActiveCall, Conference};

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(EguiPrimaryContextPass, draw);
    }
}

fn draw(
    mut contexts: EguiContexts,
    conf: Res<Conference>,
    mut call: NonSendMut<ActiveCall>,
    level: Res<MicLevel>,
) -> Result {
    let state = &conf.state;
    if call.0.is_none() || !state.connected {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    let mic_on = state.mic_on;
    egui::Area::new(Id::new("pa-comms/callbar"))
        .order(Order::Middle)
        .fixed_pos(egui::pos2(0.75 * tok::REM, 3.1 * tok::REM))
        .show(&ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(vec2(84.0, 30.0), Sense::click());
            let fill = if mic_on { tok::RAISED } else { tok::DANGER };
            let p = ui.painter();
            p.rect(
                rect,
                CornerRadius::same(tok::BUTTON_RADIUS),
                if resp.hovered() { tok::SEGMENT_ON } else { fill },
                Stroke::new(tok::BORDER_W, tok::BORDER),
                StrokeKind::Inside,
            );
            kit::paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, tok::BUTTON_RADIUS);
            // the live dot
            let dot = rect.left_center() + vec2(11.0, 0.0);
            p.circle_filled(dot, 6.0, tok::LIVE.gamma_multiply(0.3));
            p.circle_filled(dot, 4.0, tok::LIVE);
            p.text(
                rect.left_center() + vec2(28.0, 0.0),
                Align2::CENTER_CENTER,
                "🎤",
                egui::FontId::proportional(15.0),
                tok::TEXT_BRIGHT,
            );
            if !mic_on {
                let c = rect.left_center() + vec2(28.0, 0.0);
                p.line_segment(
                    [c + vec2(-7.0, 6.0), c + vec2(7.0, -6.0)],
                    Stroke::new(2.0, Color32::from_rgb(0xff, 0x5b, 0x6b)),
                );
            }
            // the equaliser: five bars lit up to the level
            let l = if mic_on { level.level.clamp(0.0, 1.0) } else { 0.0 };
            for i in 0..5 {
                let x = rect.left() + 44.0 + i as f32 * 7.0;
                let h = 4.0 + 14.0 * (l * (1.0 - (i as f32 - 2.0).abs() * 0.18)).clamp(0.0, 1.0);
                let bar = egui::Rect::from_center_size(egui::pos2(x, rect.center().y), vec2(4.0, h));
                p.rect_filled(
                    bar,
                    CornerRadius::same(1),
                    if l > 0.05 { tok::LIVE_DARK } else { tok::DIM },
                );
            }
            let resp = resp.on_hover_text(if mic_on { "Mute your mic" } else { "Unmute your mic" });
            if resp.clicked()
                && let Some(c) = call.0.as_mut()
            {
                c.set_mic(!mic_on);
            }
        });
    ctx.request_repaint_after(std::time::Duration::from_millis(50));
    Ok(())
}
