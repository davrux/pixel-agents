//! The session's surfaces: the connection strip (MATRIX-22), the login form (MATRIX-08..11, 18,
//! 19), the encryption view (MATRIX-24..31) and the notification preferences (MATRIX-93).

use bevy_egui::egui::{self, RichText, Sense, Ui};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::widgets::password_field;
use pa_matrix::MatrixCommand;
use pa_matrix::session::format::{fmt_fingerprint, format_kb};
use pa_matrix::session::keyfile::validate_export_passphrase;
use pa_matrix::session::texts as st;
use pa_matrix::session::{BootRefusal, CryptoState, Dot, LoginRequest};

use super::widgets::{self, button, dim, error_line, group_label, muted};
use crate::media::MediaStore;
use crate::state::{Chat, Fx, MAX_KEY_FILE_BYTES, Phase, PickFor, View};

/// The strip: dot + label + `Retry now`, own avatar and MXID, 🔐 (with its marker), 🔔, ⎋.
pub fn strip(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, compact: bool) {
    let Phase::Ready { user_id, .. } = chat.phase.clone() else {
        return;
    };
    ui.horizontal(|ui| {
        let (label, color, retry) = match (&chat.boot_phase, &chat.conn) {
            (Some(p), _) => (p.clone(), tok::WARN, false),
            (None, Some((s, _))) => (
                s.label().to_owned(),
                match s.dot() {
                    Dot::Live => tok::LIVE,
                    Dot::Off => tok::DIM,
                    Dot::Warn => tok::WARN,
                },
                s.offers_retry(),
            ),
            (None, None) => (st::CONNECTING.to_owned(), tok::WARN, false),
        };
        let detail = chat.conn.as_ref().and_then(|c| c.1.clone());
        let r = widgets::dot(ui, color, 9.0);
        if let Some(d) = &detail {
            r.on_hover_text(d);
        }
        ui.label(RichText::new(label).size(13.0).color(tok::MUTED));
        if retry && widgets::link(ui, st::RETRY_NOW).clicked() {
            chat.send(MatrixCommand::RetryNow);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::icon_button(ui, "\u{238b}", st::SIGN_OUT_TITLE, false).clicked() {
                chat.confirm_sign_out = true;
            }
            let notify_tip = if chat.prefs.notify {
                "Desktop notifications"
            } else {
                "Desktop notifications \u{2014} off"
            };
            let on = chat.nav.top().view == View::Notifications;
            let bell = ui.add(
                egui::Button::new(RichText::new("\u{1f514}").size(15.0).color(if chat.prefs.notify {
                    tok::TEXT_BRIGHT
                } else {
                    tok::DIM
                }))
                .fill(if on { tok::PRIMARY } else { egui::Color32::TRANSPARENT })
                .stroke(egui::Stroke::NONE),
            );
            if bell.on_hover_text(notify_tip).clicked() {
                chat.nav.toggle_root_view(View::Notifications);
            }
            let enc_on = chat.nav.top().view == View::Encryption;
            let lock = widgets::icon_button(ui, "\u{1f510}", "Encryption & keys", enc_on);
            if chat.crypto.needs_attention() {
                ui.painter()
                    .circle_filled(lock.rect.right_top() + egui::vec2(-4.0, 4.0), 3.5, tok::PRIMARY);
            }
            if lock.clicked() {
                chat.nav.toggle_root_view(View::Encryption);
                chat.enc.loaded = false;
            }
            if !compact {
                ui.add(egui::Label::new(RichText::new(&user_id).size(12.0).color(tok::DIM)).truncate());
            }
            // MATRIX-78: a click changes the picture (not while an upload runs).
            let own = chat.manage.own_avatar.clone();
            let busy = chat.manage.avatar_busy;
            let r = widgets::avatar(
                ui,
                media,
                &mut chat.out,
                &user_id,
                &user_id,
                own.as_deref(),
                22.0,
                if busy { Sense::hover() } else { Sense::click() },
            );
            let tip = if busy {
                format!("{user_id} \u{2014} uploading\u{2026}")
            } else {
                format!("{user_id} \u{2014} change your picture")
            };
            if r.on_hover_text(tip)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                chat.pick_avatar();
            }
        });
    });
    if let Some(w) = chat.warning.clone() {
        widgets::notice(ui, &w, true);
    }
    if chat.wipe_failed {
        widgets::notice(ui, st::WIPE_FAILED_BANNER, true);
    }
}

/// The login form.
pub fn login(ui: &mut Ui, chat: &mut Chat) {
    ui.add_space(8.0);
    ui.label(RichText::new("Sign in to Matrix").size(17.0).color(tok::TEXT_BRIGHT));
    ui.add_space(6.0);
    if let Some(r) = chat.refusal.clone() {
        widgets::notice(ui, &r.message(), true);
        if r == BootRefusal::WipePending {
            ui.horizontal(|ui| {
                if kit::button(ui, st::START_FRESH, Tone::Danger).clicked() {
                    chat.send(MatrixCommand::StartFresh);
                    chat.refusal = None;
                }
            });
            dim(ui, st::START_FRESH_HINT);
        }
        ui.add_space(6.0);
    }
    let w = ui.available_width();
    let f = &mut chat.login;
    kit::caption(ui, "Homeserver");
    let hs = kit::text_field(ui, &mut f.homeserver, "matrix.org", w);
    if hs.changed() {
        f.typed_at = Some(chat.now);
        f.hint = None;
    }
    if let Some(h) = &f.hint {
        dim(ui, h);
    }
    kit::caption(ui, "User");
    let user = kit::text_field(ui, &mut f.user, "@you:server or you", w);
    kit::caption(ui, "Password");
    // A sign-in, not a new secret: one masked field as wide as the two above (the TypeScript
    // form's `current-password` input). The shared `password_field` is the NEW-password widget,
    // with a generator that has no business on a login.
    let pw = ui.add(
        egui::TextEdit::singleline(&mut f.password)
            .password(true)
            .hint_text(RichText::new("password").color(tok::DIM))
            .desired_width(w)
            .background_color(tok::DEEP_INSET)
            .margin(egui::Margin::symmetric(8, 6)),
    );
    let enter = (pw.lost_focus() || user.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if let Some(e) = &f.error {
        error_line(ui, e);
    }
    ui.add_space(4.0);
    let label = if f.busy { "Signing in\u{2026}" } else { "Sign in" };
    let ready = !f.busy && !f.homeserver.trim().is_empty() && !f.user.trim().is_empty() && !f.password.is_empty();
    if (button(ui, label, Tone::Primary, ready).clicked() || (enter && ready)) && !f.busy {
        f.busy = true;
        f.error = None;
        let req = LoginRequest {
            homeserver: f.homeserver.clone(),
            user: f.user.clone(),
            password: f.password.clone(),
        };
        chat.out.push(MatrixCommand::Login(req));
    }
    ui.add_space(6.0);
    dim(
        ui,
        "Password sign-in only. Your encryption keys stay on this device; the access token is kept in the system keyring.",
    );
    // The 300 ms discovery debounce (MATRIX-09).
    let f = &mut chat.login;
    if let Some(t) = f.typed_at
        && chat.now - t >= crate::state::DISCOVER_DEBOUNCE_SECS
    {
        f.typed_at = None;
        let typed = f.homeserver.trim().to_owned();
        if !typed.is_empty() && typed != f.discovered_for {
            f.discovered_for = typed.clone();
            chat.out.push(MatrixCommand::Discover(typed));
        }
    } else if f.typed_at.is_some() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// The encryption view.
pub fn encryption(ui: &mut Ui, chat: &mut Chat) {
    chat.load_encryption();
    if widgets::sub_head(ui, "\u{1f510} Encryption & keys", "Back to chats") {
        chat.nav.go_root();
        return;
    }
    let state = chat.crypto;
    let own = chat.own_user().to_owned();
    if chat.enc.verification_line {
        widgets::notice(ui, st::VERIFICATION_REQUESTED, false);
    }
    match state {
        CryptoState::Unavailable => {
            widgets::notice(ui, st::ENCRYPTION_UNAVAILABLE_NOTICE, true);
        }
        CryptoState::MemoryOnly => {
            widgets::notice(ui, st::MEMORY_ONLY_WARNING, true);
        }
        CryptoState::Unknown => {
            muted(ui, st::COULDNT_CHECK_RECOVERY);
            if widgets::link(ui, "Retry").clicked() {
                chat.send(MatrixCommand::RefreshCrypto);
            }
        }
        _ => {}
    }
    if let Some(key) = chat.enc.revealed_key.clone() {
        group_label(ui, st::LABEL_KEY);
        let mut k = key.clone();
        ui.add(
            egui::TextEdit::multiline(&mut k)
                .font(egui::TextStyle::Monospace)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .interactive(true),
        );
        ui.horizontal(|ui| {
            if kit::button(ui, "Copy", Tone::Plain).clicked() {
                chat.fx.push(Fx::CopyText(key.clone()));
                chat.toast("Copied.");
            }
            if kit::button(ui, "I\u{2019}ve saved it", Tone::Primary).clicked() {
                chat.enc.revealed_key = None;
                chat.send(MatrixCommand::RefreshCrypto);
            }
        });
        widgets::notice(ui, st::SAVE_KEY_WARNING, true);
        return;
    }
    if state == CryptoState::NeverSetUp {
        group_label(ui, "RECOVERY");
        muted(ui, st::NEVER_SET_UP);
        if chat.enc.setup_needs_password {
            kit::caption(ui, st::CONFIRM_PASSWORD);
            let mut shown = false;
            password_field(ui, &mut chat.enc.setup_password, &mut shown);
        }
        let label = if chat.enc.setup_busy {
            "Setting up\u{2026}"
        } else {
            "Set up recovery"
        };
        if button(ui, label, Tone::Primary, !chat.enc.setup_busy).clicked() {
            chat.enc.setup_busy = true;
            chat.enc.setup_error = None;
            let password = (chat.enc.setup_needs_password && !chat.enc.setup_password.is_empty())
                .then(|| chat.enc.setup_password.clone());
            chat.send(MatrixCommand::SetUpRecovery { password });
        }
        if let Some(e) = &chat.enc.setup_error {
            error_line(ui, e);
        }
    }
    if state.shows_unlock_panel() || chat.enc.focus_unlock && state != CryptoState::Ready {
        group_label(ui, "UNLOCK");
        kit::caption(
            ui,
            if chat.enc.key_only {
                st::LABEL_KEY
            } else {
                st::LABEL_KEY_OR_PHRASE
            },
        );
        let mut shown = false;
        let r = password_field(ui, &mut chat.enc.unlock, &mut shown);
        if std::mem::take(&mut chat.enc.focus_unlock) {
            r.request_focus();
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let busy = chat.enc.unlock_busy || state == CryptoState::Unlocking;
        ui.horizontal(|ui| {
            let label = if busy { "Checking\u{2026}" } else { "Unlock" };
            if (button(ui, label, Tone::Primary, !busy).clicked() || enter) && !busy {
                let key = std::mem::take(&mut chat.enc.unlock);
                if !key.trim().is_empty() {
                    chat.enc.unlock_busy = true;
                    chat.enc.unlock_error = None;
                    chat.send(MatrixCommand::Unlock(key));
                }
            }
            if kit::button(ui, "Cancel", Tone::Plain).clicked() {
                chat.enc.unlock.clear();
                chat.enc.unlock_error = None;
                chat.send(MatrixCommand::CancelUnlock);
            }
        });
        if let Some(e) = &chat.enc.unlock_error {
            error_line(ui, e);
        }
    }
    if state == CryptoState::Ready {
        muted(ui, st::RECOVERY_READY);
        group_label(ui, "KEY BACKUP");
        let chip = chat
            .enc
            .backup
            .as_ref()
            .map(|b| b.chip())
            .unwrap_or_else(|| "Not connected".into());
        let active = chat.enc.backup.as_ref().is_some_and(|b| b.active);
        kit::chip(ui, &chip, active);
        ui.horizontal_wrapped(|ui| {
            let busy = chat.enc.backup_busy;
            if button(
                ui,
                if busy { "Connecting\u{2026}" } else { "Connect backup" },
                Tone::Plain,
                !busy,
            )
            .clicked()
            {
                chat.enc.backup_busy = true;
                chat.send(MatrixCommand::ConnectBackup);
            }
            let label = match chat.enc.restore {
                None => "Restore from backup".to_owned(),
                Some(None) => "Restoring\u{2026}".to_owned(),
                Some(Some(p)) => format!("Restoring\u{2026} {p}%"),
            };
            if button(ui, &label, Tone::Plain, active && chat.enc.restore.is_none()).clicked() {
                chat.enc.restore = Some(None);
                chat.enc.restore_result = None;
                chat.send(MatrixCommand::RestoreBackup);
            }
        });
        if let Some(r) = &chat.enc.restore_result {
            muted(ui, r);
        }
    }
    devices(ui, chat, &own);
    if state != CryptoState::Unavailable {
        export_keys(ui, chat);
        import_keys(ui, chat);
    }
}

fn devices(ui: &mut Ui, chat: &mut Chat, own: &str) {
    group_label(ui, "THIS DEVICE");
    match chat.enc.devices.clone() {
        None if chat.enc.devices_loading => muted(ui, "Loading devices\u{2026}"),
        None => muted(ui, "Loading devices\u{2026}"),
        Some(d) => {
            ui.label(RichText::new(d.own.device_id.clone()).monospace());
            dim(ui, &fmt_fingerprint(&d.own.ed25519));
            kit::chip(
                ui,
                if d.own.verified {
                    "Verified \u{2713}"
                } else {
                    "Not verified"
                },
                d.own.verified,
            );
            muted(ui, &format!("This device belongs to {}.", chat.identity));
            ui.horizontal(|ui| {
                if kit::button(ui, "Verify this device", Tone::Plain).clicked() {
                    chat.enc.focus_unlock = true;
                }
                if kit::button(ui, "Sign out", Tone::Danger).clicked() {
                    chat.confirm_sign_out = true;
                }
            });
            group_label(ui, &format!("OTHER DEVICES ({})", d.others.len()));
            if d.others.is_empty() {
                muted(ui, st::ONLY_DEVICE);
            }
            for o in &d.others {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        widgets::one_line(ui, o.display_name.clone().unwrap_or_else(|| o.device_id.clone()));
                        dim(ui, &o.device_id);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        kit::chip(
                            ui,
                            if o.verified {
                                "Verified \u{2713}"
                            } else {
                                "Not verified"
                            },
                            o.verified,
                        );
                    });
                });
            }
        }
    }
    let _ = own;
}

fn export_keys(ui: &mut Ui, chat: &mut Chat) {
    group_label(ui, "EXPORT ROOM KEYS");
    let mut a = false;
    let mut b = false;
    kit::caption(ui, "Passphrase");
    password_field(ui, &mut chat.enc.export_pass, &mut a);
    kit::caption(ui, "Confirm passphrase");
    password_field(ui, &mut chat.enc.export_confirm, &mut b);
    let busy = chat.enc.export_busy;
    if button(
        ui,
        if busy { "Encrypting\u{2026}" } else { "Export keys" },
        Tone::Plain,
        !busy,
    )
    .clicked()
    {
        match validate_export_passphrase(&chat.enc.export_pass, &chat.enc.export_confirm) {
            Err(e) => chat.enc.export_error = Some(e.to_owned()),
            Ok(()) => {
                chat.enc.export_error = None;
                chat.enc.export_busy = true;
                let passphrase = std::mem::take(&mut chat.enc.export_pass);
                chat.enc.export_confirm.clear();
                chat.send(MatrixCommand::ExportKeys { passphrase });
            }
        }
    }
    if let Some(e) = &chat.enc.export_error {
        error_line(ui, e);
    }
    dim(ui, st::EXPORT_WARNING);
}

fn import_keys(ui: &mut Ui, chat: &mut Chat) {
    group_label(ui, "IMPORT ROOM KEYS");
    ui.horizontal(|ui| {
        let shown = chat
            .enc
            .import_file
            .as_ref()
            .map(|(n, b)| format!("{n} ({} kB)", format_kb(b.len() as f64)))
            .unwrap_or_else(|| "(none selected)".into());
        ui.add(egui::Label::new(RichText::new(shown).color(tok::MUTED)).truncate());
    });
    ui.horizontal(|ui| {
        if kit::button(ui, "Choose file\u{2026}", Tone::Plain).clicked() {
            chat.fx.push(Fx::Pick(PickFor::KeyFile));
        }
        if kit::button(ui, "Clear", Tone::Plain).clicked() {
            chat.enc.import_file = None;
            chat.enc.import_pass.clear();
            chat.enc.import_error = None;
            chat.enc.import_result = None;
        }
    });
    kit::caption(ui, "Passphrase");
    let mut shown = false;
    password_field(ui, &mut chat.enc.import_pass, &mut shown);
    chat.enc.import_pass.truncate(256);
    let busy = chat.enc.import_busy;
    if button(
        ui,
        if busy { "Importing\u{2026}" } else { "Import keys" },
        Tone::Plain,
        !busy,
    )
    .clicked()
    {
        chat.enc.import_result = None;
        match chat.enc.import_file.clone() {
            None => chat.enc.import_error = Some(st::CHOOSE_KEY_FILE.to_owned()),
            Some((_, file)) => {
                chat.enc.import_error = None;
                chat.enc.import_busy = true;
                let passphrase = std::mem::take(&mut chat.enc.import_pass);
                chat.send(MatrixCommand::ImportKeys { file, passphrase });
            }
        }
    }
    if let Some(e) = &chat.enc.import_error {
        error_line(ui, e);
    }
    if let Some(r) = &chat.enc.import_result {
        muted(ui, r);
    }
    dim(ui, st::IMPORT_HINT);
}

/// A key file arrived from the chooser.
pub fn key_file_picked(chat: &mut Chat, name: String, bytes: Vec<u8>) {
    chat.enc.import_result = None;
    if bytes.len() > MAX_KEY_FILE_BYTES {
        chat.enc.import_error = Some(st::KEY_FILE_TOO_LARGE.to_owned());
        return;
    }
    chat.enc.import_error = None;
    chat.enc.import_file = Some((name, bytes));
}

/// The notification preferences (MATRIX-93). The browser build shows only the typing row, as the
/// TypeScript does; the desktop shows all three.
pub fn notifications(ui: &mut Ui, chat: &mut Chat) {
    if widgets::sub_head(ui, "\u{1f514} Notifications", "Back to chats") {
        chat.nav.go_root();
        return;
    }
    let mut p = chat.prefs;
    let desktop = cfg!(not(target_arch = "wasm32"));
    if desktop {
        kit::toggle(ui, &mut p.notify, "Notify me about new messages");
        dim(ui, NOTIFY_HINT);
        ui.add_enabled_ui(p.notify, |ui| {
            kit::toggle(ui, &mut p.notify_body, "Show the message text");
        });
        dim(ui, BODY_HINT);
    }
    kit::toggle(ui, &mut p.send_typing, "Let others see when I\u{2019}m typing");
    dim(ui, TYPING_HINT);
    if p != chat.prefs {
        if p.notify && !chat.prefs.notify {
            chat.fx.push(Fx::AskNotifyPermission);
        }
        chat.prefs = p;
        chat.send(MatrixCommand::SetPrefs(p));
    }
}

const NOTIFY_HINT: &str = "Mentions and direct messages always notify. Other rooms only notify while this window is closed or the app is in the background \u{2014} never for the room you are reading. Muted rooms stay muted: your homeserver\u{2019}s notification rules are what decide, so anything you have silenced in another client is silent here too.";
const BODY_HINT: &str = "Off by default. A notification is handed to your desktop\u{2019}s notification service, which may keep it in a log or show it on a lock screen \u{2014} so for an encrypted room this puts decrypted text somewhere outside the app. Left off, notifications say only who wrote and where.";
const TYPING_HINT: &str = "Shows a \u{201c}\u{2026}is typing\u{201d} line to the people in the room while you write, the way you see theirs. Off, you still see everyone else\u{2019}s \u{2014} this only stops yours. A per-device choice, like the rest of this page.";
