//! The television dialog (`client/src/ui/tvDialog.ts`, EDITORS-60..66): opened by
//! `tvScreenReady {ticket, showing}`; `Choose picture…` packs any picture or GIF into a frame grid
//! (`media::tv`) and uploads it to `POST /tv/screen` with the ticket; `Switch off` posts
//! `/tv/screen/clear`. Panel id `"tv-dialog"`.
//!
//! Closing while busy does not abort (as the TypeScript): the work runs to its end out of sight,
//! and a successful upload still reaches the television through the synced state.

use bevy::prelude::*;
use bevy::tasks::Task;
use bevy_egui::EguiContexts;
use pa_client_core::Panels;
use pa_client_core::egui::{self, Color32, RichText, Vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::net::ServerMsg;
use pa_client_core::server_io::ServerAccess;

use crate::files::{self, Accept, PickedFile};
use crate::http::{self, Reply, Request};
use crate::media::MediaError;
use crate::media::tv::{PackedTv, pack_picture};
use crate::shared::TV_UPLOAD_HEADER;

const ERROR: Color32 = Color32::from_rgb(0xe2, 0x58, 0x5a);

enum Stage {
    Picking(Task<Vec<PickedFile>>),
    Packing(Task<Result<PackedTv, MediaError>>),
    Uploading(Task<Reply>),
    Clearing(Task<Reply>),
}

#[derive(Resource, Default)]
pub struct TvDialog {
    ticket: String,
    showing: bool,
    stage: Option<Stage>,
    status: Option<(String, bool)>,
    /// Work a closed dialog left running.
    detached: Vec<Stage>,
}

impl TvDialog {
    /// Whether an operation is running (the one `busy` flag both buttons share).
    pub fn busy(&self) -> bool {
        matches!(
            self.stage,
            Some(Stage::Packing(_) | Stage::Uploading(_) | Stage::Clearing(_))
        )
    }
}

/// `tvScreenReady`: a fresh dialog with the new ticket (a second arrival replaces the first).
pub fn on_tv_ready(mut msgs: MessageReader<ServerMsg>, mut st: ResMut<TvDialog>, mut panels: ResMut<Panels>) {
    for m in msgs.read() {
        if m.ty != "tvScreenReady" {
            continue;
        }
        let Some(ticket) = m.body.get("ticket").and_then(|t| t.as_str()) else {
            continue;
        };
        if let Some(s) = st.stage.take() {
            st.detached.push(s);
        }
        st.ticket = ticket.to_owned();
        st.showing = m.body.get("showing").and_then(|v| v.as_bool()) == Some(true);
        st.status = None;
        panels.open("tv-dialog");
    }
}

fn header(ticket: &str) -> String {
    format!("{{\"ticket\":{}}}", serde_json::Value::String(ticket.to_owned()))
}

/// Advance one stage; returns `Some(true)` when the dialog's work succeeded (close).
fn step(
    stage: &mut Option<Stage>,
    status: &mut Option<(String, bool)>,
    ticket: &str,
    access: &ServerAccess,
) -> Option<bool> {
    let next = match stage.as_mut()? {
        Stage::Picking(t) => {
            let files = http::poll(t)?;
            match files.into_iter().next() {
                None => None,
                Some(f) => {
                    *status = Some(("Preparing…".into(), false));
                    Some(Stage::Packing(http::compute(move || pack_picture(&f.bytes))))
                }
            }
        }
        Stage::Packing(t) => match http::poll(t)? {
            Err(e) => {
                *status = Some((e.to_string(), true));
                None
            }
            Ok(pic) => {
                let n = pic.delays.len();
                *status = Some((
                    if n > 1 {
                        format!("Uploading {n} frames…")
                    } else {
                        "Uploading…".into()
                    },
                    false,
                ));
                let req = Request::new("POST", "/tv/screen")
                    .header("Content-Type", "image/png")
                    .header(TV_UPLOAD_HEADER, &pic.upload_header(ticket))
                    .bytes(pic.png);
                Some(Stage::Uploading(http::spawn(access, req)))
            }
        },
        Stage::Uploading(t) | Stage::Clearing(t) => {
            let r = http::poll(t)?;
            *stage = None;
            if r.ok() {
                return Some(true);
            }
            *status = Some((
                if r.status == 0 {
                    r.reason()
                } else {
                    format!("Refused: {}", r.reason())
                },
                true,
            ));
            return Some(false);
        }
    };
    *stage = next;
    Some(false)
}

pub fn tv_dialog(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    mut st: ResMut<TvDialog>,
    access: Option<Res<ServerAccess>>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let Some(access) = access else { return Ok(()) };
    let st = &mut *st;
    let ticket = st.ticket.clone();
    // Detached work finishes silently.
    let mut keep = Vec::new();
    for s in std::mem::take(&mut st.detached) {
        let mut slot = Some(s);
        let mut sink = None;
        step(&mut slot, &mut sink, &ticket, &access);
        if let Some(s) = slot {
            keep.push(s);
        }
    }
    st.detached = keep;
    if !panels.is_open("tv-dialog") {
        if let Some(s) = st.stage.take() {
            st.detached.push(s);
        }
        return Ok(());
    }
    if step(&mut st.stage, &mut st.status, &ticket, &access) == Some(true) {
        panels.close("tv-dialog");
        return Ok(());
    }
    if st.stage.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
    let mut close = false;
    let mut choose = false;
    let mut off = false;
    egui::Window::new("Television")
        .id(egui::Id::new("pa-tv-dialog"))
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(kit::panel_frame())
        .show(&ctx, |ui| {
            ui.set_width(24.0 * tok::REM);
            egui::Frame::new().inner_margin(egui::Margin::same(16)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Television").size(17.0).color(tok::TEXT_BRIGHT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if kit::close_button(ui).on_hover_text("Cancel (Esc)").clicked() {
                            close = true;
                        }
                    });
                });
                ui.label(
                    RichText::new(
                        "Put a picture or an animated GIF on this screen. Everyone in this zone will see it.",
                    )
                    .size(13.6)
                    .color(tok::MUTED),
                );
                let (text, err) = st.status.clone().unwrap_or_default();
                ui.add_sized(
                    Vec2::new(ui.available_width(), 18.0),
                    egui::Label::new(
                        RichText::new(text)
                            .size(13.6)
                            .color(if err { ERROR } else { tok::MUTED }),
                    ),
                );
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::button(ui, "Choose picture…", Tone::Primary).clicked() {
                        choose = true;
                    }
                    if st.showing && kit::button(ui, "Switch off", Tone::Danger).clicked() {
                        off = true;
                    }
                    if kit::button(ui, "Cancel", Tone::Plain).clicked() {
                        close = true;
                    }
                });
            });
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close = true;
    }
    let busy = st.busy() || matches!(st.stage, Some(Stage::Picking(_)));
    if choose && !busy {
        st.stage = Some(Stage::Picking(files::pick(Accept::Images, false)));
    }
    if off && !busy {
        let req = Request::new("POST", "/tv/screen/clear").header(TV_UPLOAD_HEADER, &header(&ticket));
        st.stage = Some(Stage::Clearing(http::spawn(&access, req)));
    }
    if close {
        panels.close("tv-dialog");
        if let Some(s) = st.stage.take() {
            st.detached.push(s);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn clear_header() {
        assert_eq!(super::header("ab"), r#"{"ticket":"ab"}"#);
    }
}
