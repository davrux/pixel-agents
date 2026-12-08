//! The session's surfaces: the connection strip (MATRIX-22), the login form (MATRIX-08..11, 18,
//! 19), the encryption view (MATRIX-24..31) and the notification preferences (MATRIX-93).

use bevy_egui::egui::{self, Color32, Rect, RichText, Sense, Ui, pos2, vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::widgets::password_field;
use pa_matrix::MatrixCommand;
use pa_matrix::session::format::{fmt_fingerprint, format_kb};
use pa_matrix::session::keyfile::validate_export_passphrase;
use pa_matrix::session::texts as st;
use pa_matrix::session::{BootRefusal, CryptoState, Dot, LoginRequest};

use super::paint::{self, G};
use super::widgets::{self, button, dim, error_line, group_label, muted};
use crate::media::MediaStore;
use crate::state::{Chat, Fx, MAX_KEY_FILE_BYTES, Phase, PickFor, View};

/// `#pa-mx-top`: the strip — dot + label + `Retry now`, own avatar and MXID, 🔐 (with its marker),
/// 🔔, ⎋ — on the raised surface at `margin .5rem .6rem` (compact `.4rem`).
pub fn strip(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, g: G) {
    let Phase::Ready { user_id, .. } = chat.phase.clone() else {
        return;
    };
    let (mx, my, pad, gap, h) = if g.compact { (8.0, 8.0, 8.0, 7.0, 56.0) } else { (12.0, 10.0, 12.0, 10.0, 60.0) };
    ui.add_space(my);
    let band = paint::row(ui, g.w, h);
    ui.add_space(my);
    let rect = Rect::from_min_max(pos2(band.left() + mx, band.top()), pos2(band.right() - mx, band.bottom()));
    paint::raised(ui, rect, tok::RAISED, 9);
    let cy = rect.center().y;
    let mut x = rect.left() + tok::BORDER_W + pad;
    let right = rect.right() - tok::BORDER_W - pad;
    let (label, color, retry) = match (&chat.boot_phase, &chat.conn) {
        (Some(p), _) => (p.clone(), Color32::from_rgb(0xa8, 0x6a, 0x2e), false),
        (None, Some((s, _))) => (
            s.label().to_owned(),
            match s.dot() {
                Dot::Live => Color32::from_rgb(0x5a, 0xa3, 0x48),
                Dot::Off => Color32::from_rgb(0x7c, 0x26, 0x34),
                Dot::Warn => Color32::from_rgb(0xa8, 0x6a, 0x2e),
            },
            s.offers_retry(),
        ),
        (None, None) => (st::CONNECTING.to_owned(), Color32::from_rgb(0xa8, 0x6a, 0x2e), false),
    };
    let detail = chat.conn.as_ref().and_then(|c| c.1.clone());
    // The dot (.55 rem; `.live` also glows: 0 0 4px 1px).
    let dc = pos2(x + 5.5, cy);
    if color == Color32::from_rgb(0x5a, 0xa3, 0x48) {
        for (r, a) in [(9.5, 10u8), (8.5, 16), (7.5, 26), (6.5, 40)] {
            ui.painter().circle_filled(dc, r, Color32::from_rgba_unmultiplied(0x5a, 0xa3, 0x48, a));
        }
    }
    paint::dot(ui, dc, 11.0, color);
    let dot_r = ui.interact(Rect::from_center_size(dc, vec2(11.0, 11.0)), ui.id().with("mx-dot"), Sense::hover());
    if let Some(d) = &detail {
        dot_r.on_hover_text(d);
    }
    x += 11.0 + gap;
    x += paint::text(ui, x, cy, &label, 20.0, tok::TEXT) + gap;
    if retry {
        let w = paint::width(ui, st::RETRY_NOW, 17.0);
        let r = Rect::from_min_size(pos2(x, cy - 10.0), vec2(w, 20.0));
        let resp = ui.interact(r, ui.id().with("mx-retry"), Sense::click());
        paint::text(ui, x, cy, st::RETRY_NOW, 17.0, tok::LINK);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            chat.send(MatrixCommand::RetryNow);
        }
        x += w + gap;
    }
    // Your own picture: a button that changes it (not while an upload runs).
    let busy = chat.manage.avatar_busy;
    let own = chat.manage.own_avatar.clone();
    let av_r = Rect::from_min_size(pos2(x, cy - 17.0), vec2(34.0, 34.0));
    paint::avatar(ui, media, &mut chat.out, av_r.min, paint::Av::ME, &user_id, &user_id, own.as_deref());
    let r = ui.interact(av_r, ui.id().with("mx-me-av"), if busy { Sense::hover() } else { Sense::click() });
    let tip = if busy {
        format!("{user_id} \u{2014} uploading\u{2026}")
    } else {
        format!("{user_id} \u{2014} change your picture")
    };
    if r.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        chat.pick_avatar();
    }
    x += 34.0 + gap;
    // The buttons: 🔐 🔔 ⎋. With the MXID line (flex 1) they sit at the right edge, without it
    // (compact) they follow the avatar.
    let labels = ["\u{1f510}", "\u{1f514}", "\u{238b}"];
    let sizes: Vec<egui::Vec2> = labels.iter().map(|l| if *l == "\u{238b}" { vec2(42.2, 37.0) } else { vec2(paint::button_w(ui, l), 40.0) }).collect();
    let total: f32 = sizes.iter().map(|s| s.x).sum::<f32>() + 2.0 * gap;
    let start = if g.compact { x } else { right - total };
    if !g.compact {
        let w = (start - gap - x).max(0.0);
        let shown = paint::ellipsize(ui, &user_id, 20.0, w);
        paint::text(ui, x, cy, &shown, 20.0, tok::DIM);
    }
    let mut bx = start;
    for (i, l) in labels.iter().enumerate() {
        let r = Rect::from_center_size(pos2(bx + sizes[i].x / 2.0, cy), sizes[i]);
        bx += sizes[i].x + gap;
        match i {
            0 => {
                let on = chat.nav.top().view == View::Encryption;
                let resp = paint::button(ui, r, l, if on { Tone::Primary } else { Tone::Plain }, 17.0);
                if chat.crypto.needs_attention() {
                    let c = pos2(r.right() - 2.0 - 1.0 - 4.2, r.top() + 2.0 + 1.0 + 4.2);
                    paint::dot(ui, c, 10.4, tok::BORDER);
                    paint::dot(ui, c, 8.4, tok::PRIMARY);
                }
                if resp.on_hover_text("Encryption & keys").clicked() {
                    chat.nav.toggle_root_view(View::Encryption);
                    chat.enc.loaded = false;
                }
            }
            1 => {
                // The original never lights the bell, whatever page is open.
                let tip = if chat.prefs.notify { "Desktop notifications" } else { "Desktop notifications \u{2014} off" };
                let resp = {
                    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(r));
                    if !chat.prefs.notify {
                        inner.set_opacity(0.5);
                    }
                    paint::button(&mut inner, r, l, Tone::Plain, 17.0)
                };
                if resp.on_hover_text(tip).clicked() {
                    chat.nav.toggle_root_view(View::Notifications);
                }
            }
            _ => {
                if paint::button(ui, r, l, Tone::Plain, 17.0).on_hover_text(st::SIGN_OUT_TITLE).clicked() {
                    chat.confirm_sign_out = true;
                }
            }
        }
    }
    if let Some(w) = chat.warning.clone() {
        warn_box(ui, g, &w);
    }
    if chat.wipe_failed {
        warn_box(ui, g, st::WIPE_FAILED_BANNER);
    }
}

/// `.mx-warn`: the amber notice under the strip.
fn warn_box(ui: &mut Ui, g: G, text: &str) {
    let (mx, _, _) = if g.compact { (10.0, 0.0, 0.0) } else { (14.0, 0.0, 0.0) };
    let w = g.w - 2.0 * mx;
    let lines = kit::wrap_words(ui.painter(), text, &paint::font(17.0), w - 2.0 * (12.0 + 2.0));
    let h = lines.len() as f32 * 17.0 + 20.0 + 4.0;
    let band = paint::row(ui, g.w, h);
    ui.add_space(g.gap());
    let rect = Rect::from_min_max(pos2(band.left() + mx, band.top()), pos2(band.right() - mx, band.bottom()));
    paint::raised(ui, rect, tok::INSET, 9);
    for (i, l) in lines.iter().enumerate() {
        paint::text(ui, rect.left() + 14.0, rect.top() + 12.0 + 8.5 + 17.0 * i as f32, l, 17.0, tok::WARN);
    }
}

/// The login form: `HOMESERVER`, the address, its hint, `ACCOUNT`, user, password, `Sign in`.
pub fn login(ui: &mut Ui, chat: &mut Chat, g: G) {
    let (top, side, _) = g.pad();
    let w = g.w - 2.0 * side;
    let x = side;
    ui.add_space(top);
    let lbl = |ui: &mut Ui, s: &str| {
        ui.add_space(14.0);
        let r = paint::row(ui, g.w, 15.0);
        paint::group_label(ui, x + 3.0, r.center().y, s, tok::DIM);
        ui.add_space(5.0);
    };
    let field = |ui: &mut Ui, id: &str, text: &mut String, hint: &str, password: bool| -> egui::Response {
        let r = paint::row(ui, g.w, 39.0);
        let rect = Rect::from_min_size(pos2(x, r.top()), vec2(w, 39.0));
        kit::pa_input_id(ui, rect, Some(egui::Id::new(("pa-mx-login", id))), text, hint, password, true, 256)
    };
    if let Some(r) = chat.refusal.clone() {
        ui.add_space(14.0);
        widgets::notice(ui, &r.message(), true);
        if r == BootRefusal::WipePending {
            let rr = paint::row(ui, g.w, 48.0);
            let rect = Rect::from_min_size(pos2(x, rr.top()), vec2(w, 48.0));
            if paint::button(ui, rect, st::START_FRESH, Tone::Danger, 20.0).clicked() {
                chat.send(MatrixCommand::StartFresh);
                chat.refusal = None;
            }
        }
    }
    lbl(ui, "Homeserver");
    let f = &mut chat.login;
    let hs = field(ui, "hs", &mut f.homeserver, "https://matrix.org", false);
    if hs.changed() {
        f.typed_at = Some(chat.now);
        f.hint = None;
    }
    let muted_line = |ui: &mut Ui, s: &str| {
        let r = paint::row(ui, g.w, 20.0);
        paint::text(ui, x, r.center().y, &paint::ellipsize(ui, s, 20.0, w), 20.0, tok::DIM);
    };
    muted_line(ui, "Enter your homeserver\u{2019}s address. HTTPS required.");
    if let Some(h) = f.hint.clone() {
        muted_line(ui, &h);
    }
    lbl(ui, "Account");
    let user = field(ui, "user", &mut f.user, "user", false);
    let pw = field(ui, "pw", &mut f.password, "password", true);
    let enter = (pw.lost_focus() || user.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let ready = !f.busy && !f.homeserver.trim().is_empty() && !f.user.trim().is_empty() && !f.password.is_empty();
    let _ = ready;
    let label = if f.busy { "Signing in\u{2026}" } else { "Sign in" };
    let rr = paint::row(ui, g.w, 48.0);
    let rect = Rect::from_min_size(pos2(x, rr.top()), vec2(w, 48.0));
    let clicked = ui.add_enabled_ui(!f.busy, |ui| paint::button(ui, rect, label, Tone::Primary, 20.0).clicked());
    if (clicked.inner || enter) && ready {
        f.busy = true;
        f.error = None;
        let req = LoginRequest {
            homeserver: f.homeserver.clone(),
            user: f.user.clone(),
            password: f.password.clone(),
        };
        chat.out.push(MatrixCommand::Login(req));
    }
    if let Some(e) = chat.login.error.clone() {
        ui.add_space(10.0);
        let r = paint::row(ui, g.w, 20.0);
        paint::text(ui, x, r.center().y, &e, 17.0, tok::DANGER_TOP);
    }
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
pub fn encryption(ui: &mut Ui, chat: &mut Chat, g: G) {
    let (top, side, _) = g.pad();
    let rect = Rect::from_min_max(pos2(side, ui.cursor().top() + top), pos2(g.w - side, ui.max_rect().bottom()));
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
    inner.spacing_mut().item_spacing = vec2(8.0, 6.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("pa-mx-enc").show(&mut inner, |ui| encryption_body(ui, chat));
}

fn encryption_body(ui: &mut Ui, chat: &mut Chat) {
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
pub fn notifications(ui: &mut Ui, chat: &mut Chat, g: G) {
    if paint::subhead(ui, g, "Notifications", None) {
        chat.nav.go_root();
        return;
    }
    let (_, side, _) = g.pad();
    let (pt, pb) = if g.compact { (9.0, 12.0) } else { (12.0, 16.0) };
    ui.add_space(g.gap());
    ui.add_space(pt);
    let x = side + if g.compact { 10.0 } else { 14.0 };
    let w = g.w - 2.0 * x;
    let mut p = chat.prefs;
    let desktop = cfg!(not(target_arch = "wasm32"));
    let check = |ui: &mut Ui, on: &mut bool, label: &str, enabled: bool, hint: &str| {
        ui.add_space(4.0);
        let r = paint::row(ui, g.w, 25.2);
        let box_r = Rect::from_min_size(pos2(x + 4.0, r.top() + 3.1), vec2(19.0, 19.0));
        let label_r = Rect::from_min_size(pos2(x, r.top()), vec2(w, 25.2));
        let resp = ui.interact(label_r, ui.id().with(("mx-chk", label)), if enabled { Sense::click() } else { Sense::hover() });
        if resp.clicked() {
            *on = !*on;
        }
        let a = if enabled { 1.0 } else { 0.45 };
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(box_r));
        inner.set_opacity(a);
        kit::accent_checkbox(&mut inner, box_r, on);
        let ink = tok::TEXT.gamma_multiply(a);
        paint::text(ui, x + 4.0 + 19.0 + 10.0, r.center().y, label, 18.0, ink);
        ui.add_space(4.0 + g.gap());
        let lines = kit::wrap_words(ui.painter(), hint, &paint::font(16.0), w);
        let hr = paint::row(ui, g.w, lines.len() as f32 * 16.0);
        for (i, l) in lines.iter().enumerate() {
            paint::text(ui, x, hr.top() + 8.0 + 16.0 * i as f32, l, 16.0, tok::DIM);
        }
        ui.add_space(g.gap());
    };
    if desktop {
        check(ui, &mut p.notify, "Notify me about new messages", true, NOTIFY_HINT);
        let enabled = p.notify;
        check(ui, &mut p.notify_body, "Show the message text", enabled, BODY_HINT);
    }
    check(ui, &mut p.send_typing, "Let others see when I\u{2019}m typing", true, TYPING_HINT);
    let _ = pb;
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
