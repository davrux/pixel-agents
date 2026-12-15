//! The session's surfaces: the connection strip (MATRIX-22), the login form (MATRIX-08..11, 18,
//! 19), the encryption view (MATRIX-24..31) and the notification preferences (MATRIX-93).

use bevy_egui::egui::{self, Color32, Rect, Sense, Ui, pos2, vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_matrix::MatrixCommand;
use pa_matrix::session::format::{fmt_fingerprint, format_kb};
use pa_matrix::session::keyfile::validate_export_passphrase;
use pa_matrix::session::texts as st;
use pa_matrix::session::{BootRefusal, CryptoState, Dot, LoginRequest};

use super::paint::{self, G};
use super::widgets;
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
        paint::text(ui, x, cy, st::RETRY_NOW, 17.0, if resp.hovered() { tok::TEXT } else { tok::LINK });
        if resp.clicked() {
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
    if r.hovered() && !busy {
        paint::hot(ui, av_r, paint::Av::ME.radius);
    }
    if r.on_hover_text(tip).clicked() {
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
                // The original never lights the lock either (only its marker, below).
                let resp = paint::button(ui, r, l, Tone::Plain, 17.0);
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

/// The encryption view (`EncryptionUI.ts`): the subhead pinned above a scrolling body, which is a
/// column of blocks — group labels, `.mx-lbl` captions, `.pa-input`s, `.mx-btns` rows, notes — laid
/// out at the stylesheet's measured heights with the section's gap between them.
pub fn encryption(ui: &mut Ui, chat: &mut Chat, g: G) {
    chat.load_encryption();
    if paint::subhead_pinned(ui, g, "Encryption") {
        chat.nav.go_root();
        return;
    }
    // The section has no gap of its own, but the compact column's `.4rem` rule reaches it.
    if g.compact {
        ui.add_space(g.gap());
    }
    let (top, _, bottom) = g.pad();
    let inner_h = ui.max_rect().bottom() - ui.cursor().top() - top - bottom;
    paint::section(ui, g, "enc", |ui, s| encryption_body(ui, chat, g, s, inner_h));
}

/// What a `.mx-err` / `.mx-warn` box is.
#[derive(Clone, Copy, PartialEq)]
enum Note {
    Err,
    Warn,
}

/// `.mx-lbl`: `.85rem` caption, `.5rem` above and `.15rem` below.
fn lbl(ui: &mut Ui, s: paint::Sec, text: &str, gap: bool) {
    ui.add_space(10.0);
    let r = s.row(ui, 17.0, false);
    paint::text(ui, r.left(), r.center().y, text, 17.0, tok::DIM);
    ui.add_space(3.0 + if gap { s.gap } else { 0.0 });
}

/// A `.grouplbl` that sits inside a group block (no section gap after it).
fn group_head(ui: &mut Ui, s: paint::Sec, text: &str) {
    ui.add_space(14.0);
    let r = paint::row(ui, s.iw, 15.0);
    paint::group_label(ui, r.left() + s.side + 3.0, r.center().y, text, tok::DIM);
    ui.add_space(5.0);
}

/// `.muted`: 20 px lines, wrapped.
fn muted_text(ui: &mut Ui, s: paint::Sec, text: &str, gap: bool) {
    s.text(ui, text, 20.0, 20.0, tok::DIM, gap);
}

/// `.mx-err` (the dark red box) and `.mx-warn` (the amber one): 17 px, padded `.4rem .6rem` / `.5rem .6rem`.
fn note(ui: &mut Ui, s: paint::Sec, text: &str, kind: Note, gap: bool) {
    let pad = if kind == Note::Err { 8.0 } else { 10.0 };
    let lines = kit::wrap_words(ui.painter(), text, &paint::font(17.0), s.w() - 2.0 * (12.0 + 2.0));
    let h = lines.len() as f32 * 17.0 + 2.0 * pad + 4.0;
    let r = s.row(ui, h, gap);
    let ink = if kind == Note::Err {
        paint::boxed(ui, r, tok::DANGER, 9);
        kit::paint_bevel(ui, r, tok::DANGER_TOP, tok::DANGER_BOTTOM, 9);
        Color32::from_rgb(0xf6, 0xcd, 0xd4)
    } else {
        paint::raised(ui, r, tok::INSET, 9);
        tok::WARN
    };
    for (i, l) in lines.iter().enumerate() {
        paint::text(ui, r.left() + 14.0, r.top() + 2.0 + pad + 8.5 + 17.0 * i as f32, l, 17.0, ink);
    }
}

/// `.mx-chip` in `rect`: a pill on the segment surface, `.75rem` type, green (`ok`) or amber.
fn chip_at(ui: &Ui, rect: Rect, text: &str, ok: bool) {
    paint::raised(ui, rect, tok::SEGMENT_ON, 12);
    let ink = if ok { tok::LIVE_DARK } else { tok::WARN };
    paint::text(ui, rect.left() + 12.0, rect.center().y, text, 15.0, ink);
}

/// The width of an inline `.mx-chip` for `text`.
fn chip_w(ui: &Ui, text: &str) -> f32 {
    paint::width(ui, text, 15.0) + 24.0
}

/// A `.pa-input` row (39 px). `shrink` narrows it (a `.mx-keyrow` leaves room for its second column).
#[allow(clippy::too_many_arguments)]
fn field(ui: &mut Ui, s: paint::Sec, id: &str, text: &mut String, hint: &str, password: bool, editable: bool, enabled: bool, shrink: f32, gap: bool) -> egui::Response {
    let r = s.row(ui, 39.0, gap);
    let rect = Rect::from_min_size(r.min, vec2(r.width() - shrink, 39.0));
    ui.add_enabled_ui(enabled, |ui| paint::field(ui, rect, id, text, hint, password, editable, false)).inner
}

/// `.mx-btns`: equal buttons across the row, `.5rem` apart (37 px). Reports which were clicked.
fn btns(ui: &mut Ui, s: paint::Sec, items: &[(&str, Tone, bool)], gap: bool) -> Vec<bool> {
    let r = s.row(ui, 37.0, gap);
    let n = items.len() as f32;
    let w = (r.width() - 10.0 * (n - 1.0)) / n;
    items
        .iter()
        .enumerate()
        .map(|(i, (label, tone, enabled))| {
            let rect = Rect::from_min_size(pos2(r.left() + i as f32 * (w + 10.0), r.top()), vec2(w, 37.0));
            ui.add_enabled_ui(*enabled, |ui| paint::button(ui, rect, label, *tone, 17.0).clicked()).inner
        })
        .collect()
}

/// `.pa-b.wide`: the full-width 48 px button.
fn wide(ui: &mut Ui, s: paint::Sec, label: &str, tone: Tone, enabled: bool, gap: bool) -> bool {
    let r = s.row(ui, 48.0, gap);
    ui.add_enabled_ui(enabled, |ui| paint::button(ui, r, label, tone, 20.0).clicked()).inner
}

/// `.mx-fp`: the fingerprint's `<textarea rows=2>` — a read-only box that wraps anywhere, 28.5 px
/// lines, `.08em` apart. In a column that overflows (every window shorter than the page) the
/// browser shrinks it to its own padding, 20 px, where no line shows: `h` carries that.
fn fingerprint(ui: &mut Ui, s: paint::Sec, text: &str, h: f32) {
    let r = s.row(ui, h, true);
    ui.painter().rect(r, egui::CornerRadius::same(7), tok::INSET, egui::Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
    kit::paint_bevel(ui, r, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 7);
    if h > 20.0 {
        let font = paint::font(19.0);
        let max = r.width() - 2.0 * (2.0 + 11.0);
        let mut lines: Vec<String> = vec![String::new()];
        let mut w = 0.0;
        for c in text.chars() {
            let cw = paint::width(ui, &c.to_string(), 19.0) + 1.52;
            if w + cw > max && !lines.last().is_some_and(String::is_empty) {
                lines.push(String::new());
                w = 0.0;
            }
            lines.last_mut().expect("one line").push(c);
            w += cw;
        }
        for (i, l) in lines.iter().take(2).enumerate() {
            kit::paint_spaced(ui.painter(), r.left() + 13.0, r.top() + 2.0 + 8.0 + 14.25 + 28.5 * i as f32, l, &font, tok::TEXT, 1.52);
        }
    }
    // The resize grip: two short diagonals in the bottom-right corner.
    let c = pos2(r.right() - 3.0, r.bottom() - 3.0);
    let stroke = egui::Stroke::new(1.0, tok::DIM);
    ui.painter().line_segment([c + vec2(-8.0, 0.0), c + vec2(0.0, -8.0)], stroke);
    ui.painter().line_segment([c + vec2(-4.0, 0.0), c + vec2(0.0, -4.0)], stroke);
}

/// One other device: a `.pa-list-row` with the name (which wraps, it does not ellipsise), the small
/// id and the trust chip.
fn device_row(ui: &mut Ui, g: G, s: paint::Sec, d: &pa_matrix::session::DeviceInfo) {
    let (pady, pad, gap, small_max) = if g.compact { (7.0, 2.0, 8.0, 0.28) } else { (10.0, 3.0, 11.0, 0.40) };
    let label = if d.verified { "Verified \u{2713}" } else { "Not verified" };
    let cw = chip_w(ui, label);
    let width = s.w();
    let small = paint::ellipsize(ui, &d.device_id, 16.667, width * small_max);
    let sw = paint::width(ui, &small, 16.667);
    let name = d.display_name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| d.device_id.clone());
    let lines = kit::wrap_words(ui.painter(), &name, &paint::font(20.0), width - 2.0 * pad - sw - cw - 2.0 * gap);
    let content = (lines.len() as f32 * 20.0).max(31.0);
    let h = content + 2.0 * pady + 1.0;
    let r = s.row(ui, h, false);
    paint::hairline(ui, r);
    let cy = r.top() + pady + content / 2.0;
    let chip = Rect::from_min_size(pos2(r.right() - pad - cw, cy - 15.5), vec2(cw, 31.0));
    chip_at(ui, chip, label, d.verified);
    let sx = chip.left() - gap - sw;
    paint::text(ui, sx, cy, &small, 16.667, tok::DIM);
    let top = cy - lines.len() as f32 * 10.0;
    for (i, l) in lines.iter().enumerate() {
        paint::text(ui, r.left() + pad, top + 10.0 + 20.0 * i as f32, l, 20.0, paint::NAME);
    }
}

fn encryption_body(ui: &mut Ui, chat: &mut Chat, g: G, s: paint::Sec, inner_h: f32) {
    let state = chat.crypto;
    let unavailable = state == CryptoState::Unavailable;
    let y0 = ui.cursor().top();
    match state {
        CryptoState::Unavailable => note(ui, s, st::ENCRYPTION_UNAVAILABLE_NOTICE, Note::Err, true),
        CryptoState::MemoryOnly => note(ui, s, st::MEMORY_ONLY_WARNING, Note::Warn, true),
        _ => {}
    }

    // RECOVERY: one block, whichever state the account is in.
    s.label(ui, "RECOVERY", tok::DIM);
    if state == CryptoState::Unknown {
        muted_text(ui, s, st::COULDNT_CHECK_RECOVERY, false);
        if wide(ui, s, "Retry", Tone::Plain, true, false) {
            chat.send(MatrixCommand::RefreshCrypto);
        }
    }
    if state == CryptoState::NeverSetUp && chat.enc.revealed_key.is_none() {
        muted_text(ui, s, st::NEVER_SET_UP, false);
        if chat.enc.setup_needs_password {
            lbl(ui, s, st::CONFIRM_PASSWORD, false);
            let busy = chat.enc.setup_busy;
            field(ui, s, "setup-pw", &mut chat.enc.setup_password, "", true, true, !busy, 0.0, false);
        }
        let label = if chat.enc.setup_busy { "Setting up\u{2026}" } else { "Set up recovery" };
        if wide(ui, s, label, Tone::Primary, !unavailable && !chat.enc.setup_busy, false) {
            chat.enc.setup_busy = true;
            chat.enc.setup_error = None;
            let password = (chat.enc.setup_needs_password && !chat.enc.setup_password.is_empty()).then(|| chat.enc.setup_password.clone());
            chat.send(MatrixCommand::SetUpRecovery { password });
        }
        if let Some(e) = chat.enc.setup_error.clone() {
            note(ui, s, &e, Note::Err, false);
        }
    }
    if let Some(key) = chat.enc.revealed_key.clone() {
        lbl(ui, s, st::LABEL_KEY, false);
        let copy_w = paint::button_w(ui, "Copy");
        let col = if g.compact { 9.0 } else { 12.0 };
        let mut shown = key.clone();
        field(ui, s, "revealed", &mut shown, "", false, false, true, copy_w + col, false);
        let r = Rect::from_min_size(pos2(s.side + s.w() - copy_w, ui.cursor().top() - 39.0 + 1.0), vec2(copy_w, 37.0));
        if paint::button(ui, r, "Copy", Tone::Plain, 17.0).clicked() {
            chat.fx.push(Fx::CopyText(key.clone()));
            chat.toast("Copied.");
        }
        note(ui, s, st::SAVE_KEY_WARNING, Note::Warn, false);
        let r = s.row(ui, 37.0, false);
        let saved = "I\u{2019}ve saved it";
        let r = Rect::from_min_size(r.min, vec2(paint::button_w(ui, saved), 37.0));
        if paint::button(ui, r, saved, Tone::Primary, 17.0).clicked() {
            chat.enc.revealed_key = None;
            chat.send(MatrixCommand::RefreshCrypto);
        }
    }
    if state.shows_unlock_panel() {
        let busy = chat.enc.unlock_busy || state == CryptoState::Unlocking;
        lbl(ui, s, if chat.enc.key_only { st::LABEL_KEY } else { st::LABEL_KEY_OR_PHRASE }, false);
        let r = field(ui, s, "unlock", &mut chat.enc.unlock, "", true, true, !busy && !unavailable, 0.0, false);
        if std::mem::take(&mut chat.enc.focus_unlock) {
            r.request_focus();
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let err = if state == CryptoState::WrongKey {
            Some(st::WRONG_KEY.to_owned())
        } else {
            chat.enc.unlock_error.clone()
        };
        if let Some(e) = err {
            note(ui, s, &e, Note::Err, false);
        }
        let label = if busy { "Checking\u{2026}" } else { "Unlock" };
        let hit = btns(ui, s, &[(label, Tone::Primary, !busy && !unavailable), ("Cancel", Tone::Plain, true)], false);
        if (hit[0] || enter) && !busy {
            let key = std::mem::take(&mut chat.enc.unlock);
            if !key.trim().is_empty() {
                chat.enc.unlock_busy = true;
                chat.enc.unlock_error = None;
                chat.send(MatrixCommand::Unlock(key));
            }
        }
        if hit[1] {
            chat.enc.unlock.clear();
            chat.enc.unlock_error = None;
            chat.send(MatrixCommand::CancelUnlock);
        }
    } else {
        chat.enc.focus_unlock = false;
    }
    let ready = state == CryptoState::Ready && chat.enc.revealed_key.is_none();
    if ready {
        muted_text(ui, s, st::RECOVERY_READY, false);
    }
    ui.add_space(s.gap);

    // KEY BACKUP, once the device is unlocked.
    if ready {
        group_head(ui, s, "KEY BACKUP");
        let chip = chat.enc.backup.as_ref().map(|b| b.chip()).unwrap_or_else(|| "Not connected".into());
        let active = chat.enc.backup.as_ref().is_some_and(|b| b.active);
        let r = s.row(ui, 31.0, false);
        chip_at(ui, Rect::from_min_size(r.min, vec2(chip_w(ui, &chip), 31.0)), &chip, active);
        let busy = chat.enc.backup_busy;
        let restore = match chat.enc.restore {
            None => "Restore from backup".to_owned(),
            Some(None) => "Restoring\u{2026}".to_owned(),
            Some(Some(p)) => format!("Restoring\u{2026} {p}%"),
        };
        let hit = btns(
            ui,
            s,
            &[
                (if busy { "Connecting\u{2026}" } else { "Connect backup" }, Tone::Plain, !busy),
                (&restore, Tone::Plain, active && chat.enc.restore.is_none() && !busy),
            ],
            false,
        );
        if hit[0] {
            chat.enc.backup_busy = true;
            chat.send(MatrixCommand::ConnectBackup);
        }
        if hit[1] {
            chat.enc.restore = Some(None);
            chat.enc.restore_result = None;
            chat.send(MatrixCommand::RestoreBackup);
        }
        if let Some(r) = chat.enc.restore_result.clone() {
            muted_text(ui, s, &r, false);
        }
        ui.add_space(s.gap);
    }

    import_keys(ui, chat, g, s);
    export_keys(ui, chat, s);
    devices(ui, chat, g, s, y0, inner_h);
}

fn import_keys(ui: &mut Ui, chat: &mut Chat, g: G, s: paint::Sec) {
    let off = chat.crypto == CryptoState::Unavailable || chat.enc.import_busy;
    s.label(ui, "ROOM KEY FILE", tok::DIM);
    lbl(ui, s, "Key file", true);
    let mut shown = chat
        .enc
        .import_file
        .as_ref()
        .map(|(n, b)| format!("{n} ({})", format_kb(b.len() as f64)))
        .unwrap_or_default();
    let col = if g.compact { 9.0 } else { 12.0 };
    field(ui, s, "keyfile", &mut shown, "(none selected)", false, false, true, col, true);
    let hit = btns(ui, s, &[("Choose file\u{2026}", Tone::Plain, !off), ("Clear", Tone::Plain, !off)], true);
    if hit[0] {
        chat.fx.push(Fx::Pick(PickFor::KeyFile));
    }
    if hit[1] {
        chat.enc.import_file = None;
        chat.enc.import_pass.clear();
        chat.enc.import_error = None;
        chat.enc.import_result = None;
    }
    lbl(ui, s, "Passphrase", true);
    field(ui, s, "import-pass", &mut chat.enc.import_pass, "", true, true, !off, 0.0, true);
    chat.enc.import_pass.truncate(256);
    let label = if chat.enc.import_busy { "Importing\u{2026}" } else { "Import keys" };
    if wide(ui, s, label, Tone::Primary, !off, true) {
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
    s.text(ui, st::IMPORT_HINT, 16.0, 16.0, tok::DIM, true);
    if let Some(e) = chat.enc.import_error.clone() {
        note(ui, s, &e, Note::Err, true);
    }
    if let Some(r) = chat.enc.import_result.clone() {
        muted_text(ui, s, &r, true);
    }
}

fn export_keys(ui: &mut Ui, chat: &mut Chat, s: paint::Sec) {
    let off = chat.crypto == CryptoState::Unavailable || chat.enc.export_busy;
    s.label(ui, "EXPORT", tok::DIM);
    lbl(ui, s, "Passphrase", true);
    field(ui, s, "export-pass", &mut chat.enc.export_pass, "", true, true, !off, 0.0, true);
    lbl(ui, s, "Confirm", true);
    field(ui, s, "export-confirm", &mut chat.enc.export_confirm, "", true, true, !off, 0.0, true);
    let label = if chat.enc.export_busy { "Encrypting\u{2026}" } else { "Export room keys" };
    if wide(ui, s, label, Tone::Plain, !off, true) {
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
    note(ui, s, st::EXPORT_WARNING, Note::Warn, true);
    if let Some(e) = chat.enc.export_error.clone() {
        note(ui, s, &e, Note::Err, true);
    }
}

/// THIS DEVICE and OTHER DEVICES, then the persistent verification line.
fn devices(ui: &mut Ui, chat: &mut Chat, g: G, s: paint::Sec, y0: f32, inner_h: f32) {
    let unavailable = chat.crypto == CryptoState::Unavailable;
    let d = chat.enc.devices.clone();
    let own = d.as_ref().map(|d| d.own.clone());
    s.label(ui, "THIS DEVICE", tok::DIM);
    lbl(ui, s, "Device", true);
    let mut id = own.as_ref().map(|o| o.device_id.clone()).unwrap_or_default();
    field(ui, s, "device-id", &mut id, "", false, false, true, 0.0, true);
    lbl(ui, s, "Fingerprint", true);
    // The textarea is the one block that gives way when the page is taller than the window.
    let memo = egui::Id::new("pa-mx-enc-rest");
    let rest = ui.ctx().data(|m| m.get_temp::<f32>(memo));
    let fp_h = rest.map_or(20.0, |r| (inner_h - r).clamp(20.0, 77.0));
    fingerprint(ui, s, &own.as_ref().map(|o| fmt_fingerprint(&o.ed25519)).unwrap_or_default(), fp_h);
    let verified = own.as_ref().is_some_and(|o| o.verified);
    let r = s.row(ui, 31.0, true);
    chip_at(ui, r, if verified { "Verified \u{2713}" } else { "Not verified" }, verified);
    muted_text(ui, s, &format!("This device belongs to {}.", chat.identity), true);
    let hit = btns(ui, s, &[("Verify this device", Tone::Primary, !unavailable), ("Sign out", Tone::Danger, true)], true);
    if hit[0] {
        chat.enc.focus_unlock = true;
    }
    if hit[1] {
        chat.confirm_sign_out = true;
    }

    let others = d.as_ref().map(|d| d.others.clone()).unwrap_or_default();
    s.label(ui, &format!("OTHER DEVICES ({})", others.len()), tok::DIM);
    for o in &others {
        device_row(ui, g, s, o);
    }
    let pending = s.gap;
    if d.is_none() || others.is_empty() {
        ui.add_space(pending);
        muted_text(ui, s, if d.is_none() { "Loading devices\u{2026}" } else { st::ONLY_DEVICE }, false);
    }
    if chat.enc.verification_line {
        ui.add_space(pending);
        muted_text(ui, s, st::VERIFICATION_REQUESTED, false);
    }
    let total = ui.cursor().top() - y0;
    let rest = total - fp_h;
    if rest_changed(ui, memo, rest) {
        ui.ctx().request_repaint();
    }
}

/// Remembers the height of everything but the fingerprint; whether it changed.
fn rest_changed(ui: &Ui, memo: egui::Id, rest: f32) -> bool {
    let old = ui.ctx().data(|m| m.get_temp::<f32>(memo));
    ui.ctx().data_mut(|m| m.insert_temp(memo, rest));
    old.is_none_or(|o| (o - rest).abs() > 0.5)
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
