//! The television dialog (UI-71, EDITORS-60, EDITORS-61): what opens when the avatar arrives at a
//! television (`tvScreenReady {ticket, showing}`): a hint, a status line, `Choose picture…` and,
//! while a picture shows, `Switch off`.
//!
//! The dialog is a `PaDialog` on the app's modal stack (so it is one-at-a-time with the boards, as
//! `openPaDialog` is). It decides nothing about files or the network: its buttons only record a
//! request, [`TvDialog::drain`] turns requests into [`Intent`]s each frame, and the app answers
//! with [`TvDialog::packed`] / [`TvDialog::upload_done`] / [`TvDialog::clear_done`]. Everything in
//! between is the TypeScript's state machine: a single operation in flight (`busy`), the status
//! texts and colours, and success closing the dialog.

use std::sync::{Arc, Mutex, MutexGuard};

use egui::Color32;
use pa_kit::tokens::*;
use pa_kit::{ButtonKind, ModalStack, PaDialog, PaDialogButton, open_pa_dialog};
use pa_media::MediaError;
use pa_media::tv::{PackedTv, json_string};

use crate::Intent;
use crate::look;

/// The dialog's title.
pub const TITLE: &str = "Television";
/// The hint line.
pub const HINT: &str =
    "Put a picture or an animated GIF on this screen. Everyone in this zone will see it.";
/// The primary button.
pub const CHOOSE: &str = "Choose picture\u{2026}";
/// The danger button, offered while a picture shows.
pub const SWITCH_OFF: &str = "Switch off";
/// The refusal colour (`#e2585a`).
pub const ERROR_COLOR: Color32 = PRIMARY_TOP;
/// The file chooser's filter. The browser's `image/*,.gif` has no native counterpart, so this is
/// what pa-media decodes (PNG, GIF, JPEG, WebP, BMP, ICO); a native chooser also offers "all
/// files", and anything else the packer refuses says so in the status line (DEV-HUD-7).
pub const PICTURE_EXTENSIONS: &[&str] = &["png", "gif", "jpg", "jpeg", "webp", "bmp", "ico"];

#[derive(Debug, Default)]
struct Shared {
    status: String,
    error: bool,
    busy: bool,
    /// Success: the app should close the dialog.
    close: bool,
    /// The dialog is gone (dismissed or closed).
    gone: bool,
    pick: bool,
    clear: bool,
}

/// How an upload or a clear ended, as the app saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// 2xx.
    Ok,
    /// A non-2xx answer: its JSON `error` string if it had one, else the status.
    Refused {
        /// The body's `error`, when it is a string.
        error: Option<String>,
        /// HTTP status.
        status: u16,
    },
    /// The request itself failed (the exception's message, if it had one).
    Failed(Option<String>),
}

/// The refusal reason of a response body, as the TS reads it: the `error` field when it is a
/// string, else `HTTP <status>`.
pub fn refusal_reason(body: &[u8], status: u16) -> String {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str().map(str::to_owned)))
        .unwrap_or_else(|| format!("HTTP {status}"))
}

/// `JSON.stringify({ticket})`: the header of a switch-off request.
pub fn clear_header(ticket: &str) -> String {
    let mut s = String::from("{\"ticket\":");
    json_string(&mut s, ticket);
    s.push('}');
    s
}

/// A television dialog the app opened.
#[derive(Debug, Clone)]
pub struct TvDialog {
    ticket: String,
    shared: Arc<Mutex<Shared>>,
}

impl TvDialog {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Opens the dialog on the app's modal stack, replacing any panel dialog.
    pub fn open(stack: &mut ModalStack, ticket: &str, showing: bool) -> TvDialog {
        let d = TvDialog {
            ticket: ticket.to_owned(),
            shared: Arc::new(Mutex::new(Shared::default())),
        };
        let body = d.shared.clone();
        let mut dialog = PaDialog::new(TITLE, move |ui, _| {
            let (status, error) = {
                let s = body.lock().unwrap_or_else(|e| e.into_inner());
                (s.status.clone(), s.error)
            };
            look::paragraph(ui, HINT, 17.0, MUTED);
            ui.add_space(0.6 * REM);
            // `min-height: 1.1rem`: the line keeps its place while empty.
            ui.set_min_height(1.1 * REM);
            if !status.is_empty() {
                look::paragraph(ui, &status, 17.0, if error { ERROR_COLOR } else { MUTED });
            }
        });
        if showing {
            let s = d.shared.clone();
            dialog.buttons.push(PaDialogButton::new(
                SWITCH_OFF,
                Some(ButtonKind::Danger),
                move |_| {
                    let mut s = s.lock().unwrap_or_else(|e| e.into_inner());
                    if !s.busy {
                        s.busy = true;
                        s.clear = true;
                    }
                    false
                },
            ));
        }
        let s = d.shared.clone();
        dialog.buttons.push(PaDialogButton::new(
            CHOOSE,
            Some(ButtonKind::Primary),
            move |_| {
                let mut s = s.lock().unwrap_or_else(|e| e.into_inner());
                // Inside the click on purpose: this is the gesture a file chooser needs.
                if !s.busy {
                    s.pick = true;
                }
                false
            },
        ));
        let s = d.shared.clone();
        dialog.on_close = Some(Box::new(move || {
            s.lock().unwrap_or_else(|e| e.into_inner()).gone = true;
        }));
        open_pa_dialog(stack, dialog);
        d
    }

    /// The dialog has been dismissed or closed; the owner drops its handle.
    pub fn is_gone(&self) -> bool {
        self.lock().gone
    }

    /// A single operation is in flight (`busy`): input is ignored meanwhile.
    pub fn is_busy(&self) -> bool {
        self.lock().busy
    }

    /// The status line and whether it is an error.
    pub fn status(&self) -> (String, bool) {
        let s = self.lock();
        (s.status.clone(), s.error)
    }

    /// What the buttons asked for since the last call: the file chooser, the switch-off request, and
    /// [`Intent::ClosePaDialog`] once an operation succeeded.
    pub fn drain(&self) -> Vec<Intent> {
        let mut s = self.lock();
        let mut out = Vec::new();
        if std::mem::take(&mut s.pick) {
            out.push(Intent::PickTvFile);
        }
        if std::mem::take(&mut s.clear) {
            out.push(Intent::TvClear {
                ticket: self.ticket.clone(),
                header: clear_header(&self.ticket),
            });
        }
        if std::mem::take(&mut s.close) {
            out.push(Intent::ClosePaDialog);
        }
        out
    }

    /// A file was chosen: `Preparing…` and busy. `false` (and nothing happens) while something
    /// is already in flight, as the TS ignores a change event while busy.
    pub fn begin_pack(&self) -> bool {
        let mut s = self.lock();
        if s.busy {
            return false;
        }
        s.busy = true;
        s.status = "Preparing\u{2026}".to_owned();
        s.error = false;
        true
    }

    /// The packer finished (run off the UI thread by the app). On success the upload intent with
    /// the exact `x-pixel-tv` header, and the status says how many frames go up; a refusal shows
    /// the packer's own message.
    pub fn packed(&self, result: Result<PackedTv, MediaError>) -> Vec<Intent> {
        let mut s = self.lock();
        match result {
            Ok(packed) => {
                s.status = if packed.delays.len() > 1 {
                    format!("Uploading {} frames\u{2026}", packed.delays.len())
                } else {
                    "Uploading\u{2026}".to_owned()
                };
                s.error = false;
                let header = packed.upload_header(&self.ticket);
                vec![Intent::TvUpload {
                    ticket: self.ticket.clone(),
                    header,
                    packed,
                }]
            }
            Err(e) => {
                s.status = e.to_string();
                s.error = true;
                s.busy = false;
                Vec::new()
            }
        }
    }

    /// `POST /tv/screen` ended.
    pub fn upload_done(&self, outcome: Outcome) {
        self.finish(outcome, "That did not work.");
    }

    /// `POST /tv/screen/clear` ended (any transport failure reads `The server did not answer.`).
    pub fn clear_done(&self, outcome: Outcome) {
        self.finish(outcome, "The server did not answer.");
    }

    fn finish(&self, outcome: Outcome, failed: &str) {
        let mut s = self.lock();
        s.busy = false;
        match outcome {
            Outcome::Ok => s.close = true,
            Outcome::Refused { error, status } => {
                s.status = format!(
                    "Refused: {}",
                    error.unwrap_or_else(|| format!("HTTP {status}"))
                );
                s.error = true;
            }
            Outcome::Failed(msg) => {
                s.status = if failed == "The server did not answer." {
                    failed.to_owned()
                } else {
                    msg.filter(|m| !m.is_empty())
                        .unwrap_or_else(|| failed.to_owned())
                };
                s.error = true;
            }
        }
    }
}
