//! The two things that sit above every view: the sign-in form of a signed-out panel
//! (`buildLoginView`) and the connection strip of a signed-in one (`buildTopStrip`,
//! `#pa-mx-top`). Both are laid out as the original's boxes measure
//! (`native/tools/ui-compare/shots/matrix.mts`) and return the session crate's intents.

use egui::{Id, Key, Pos2, Rect, Role, Sense, Stroke, Ui, WidgetInfo, vec2};
use pa_kit::tokens::*;
use pa_kit::{ButtonKind, FieldLayout, FieldLook, HOVER_FILL, TextField, bevel, btn};
use pa_matrix_session::views::{
    AVATAR_TITLE, ENCRYPTION_NAME, ENCRYPTION_TITLE, NOTIFICATIONS_NAME, NOTIFICATIONS_OFF_TITLE,
    NOTIFICATIONS_TITLE, SIGN_OUT_NAME, StripView,
};
use pa_matrix_session::views::{LoginDrafts, LoginView};
use pa_matrix_session::{Dot, Intent as S, LoginRequest, texts};

use crate::look::{glow, notice_box, paint_caption, paint_text, rect_at, text_w};
use crate::widgets::avatar_box_ex;

/// `.pa-input` (0.95 rem, 39 px tall).
pub(crate) const INPUT: FieldLook = FieldLook::SKIN;

/// Debounce of the background discovery (MATRIX-09).
pub const DISCOVERY_DEBOUNCE_SECS: f64 = 0.3;

/// What the sign-in form remembers besides what was typed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoginLocal {
    edited_at: Option<f64>,
    discovered: String,
}

fn login_id(name: &str) -> Id {
    Id::unique("pa-matrix-ui/login").with(name)
}

/// A `.grouplbl` heading: 14.4 px, letter-spaced, margin `0.7rem 0.15rem 0.25rem`.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.add_space(14.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 15.0), Sense::hover());
    paint_caption(ui, rect.min + vec2(3.0, 0.0), text, 14.4, DIM);
    ui.add_space(5.0);
}

/// A `.muted` line at the page's own 20 px.
fn muted_line(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    paint_text(ui, rect.min, text, 20.0, DIM, false);
}

/// `.mx-err`: the red notice under a form (padding `0.4rem 0.6rem`, 0.85 rem).
pub fn err_box(ui: &mut Ui, text: &str) {
    let w = ui.available_width();
    let inner_w = w - 2.0 * (12.0 + BORDER_WIDTH);
    let host = pa_kit::TextHost::of(ui.ctx());
    let layout = host.layout(
        ui.ctx(),
        &pa_kit::RichText::plain(text),
        17.0,
        17.0,
        pa_kit::ERROR_TEXT,
        Some(inner_w),
        pa_text::Align::Start,
    );
    let (_, th) = layout.size();
    let h = th.ceil() + 2.0 * 8.0 + 2.0 * BORDER_WIDTH;
    let r = Rect::from_min_size(ui.cursor().min, vec2(w, h));
    let resp = ui.allocate_rect(r, Sense::hover());
    notice_box(ui.painter(), r, DANGER, DANGER_TOP, DANGER_BOTTOM);
    host.paint(
        ui.painter(),
        r.min + vec2(BORDER_WIDTH + 12.0, BORDER_WIDTH + 8.0),
        &layout,
        None,
    );
    resp.widget_info(|| WidgetInfo::labeled(Role::Alert, true, text));
}

/// `.mx-warn`: the amber notice of the strip's banners.
fn warn_box(ui: &mut Ui, text: &str, margin_x: f32) {
    let w = ui.available_width() - 2.0 * margin_x;
    let inner_w = w - 2.0 * (12.0 + BORDER_WIDTH);
    let host = pa_kit::TextHost::of(ui.ctx());
    let layout = host.layout(
        ui.ctx(),
        &pa_kit::RichText::plain(text),
        17.0,
        17.0,
        WARN,
        Some(inner_w),
        pa_text::Align::Start,
    );
    let (_, th) = layout.size();
    let h = th.ceil() + 2.0 * 10.0 + 2.0 * BORDER_WIDTH;
    let r = Rect::from_min_size(
        Pos2::new(ui.max_rect().left() + margin_x, ui.cursor().top()),
        vec2(w, h),
    );
    let resp = ui.allocate_rect(r, Sense::hover());
    notice_box(ui.painter(), r, INSET, BEVEL_TOP, BEVEL_BOTTOM);
    host.paint(
        ui.painter(),
        r.min + vec2(BORDER_WIDTH + 12.0, BORDER_WIDTH + 10.0),
        &layout,
        None,
    );
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    ui.add_space(10.0);
}

/// The sign-in form (MATRIX-09, 10, 11, 18-20): `HOMESERVER`, `ACCOUNT`, the button, the error.
pub fn login_form(
    ui: &mut Ui,
    view: &LoginView,
    drafts: &mut LoginDrafts,
    local: &mut LoginLocal,
) -> Vec<S> {
    let mut out = Vec::new();
    if view.sso_only {
        crate::widgets::muted(ui, texts::SSO_ONLY);
        ui.add_space(10.0);
        if btn(ui, texts::SSO_ONLY_BUTTON, ButtonKind::Normal, false).clicked() {
            out.push(S::TryDifferentServer);
        }
        return out;
    }
    let editable = !view.busy;
    let mut submit = false;
    ui.add_enabled_ui(editable, |ui| {
        caption(ui, "HOMESERVER");
        let before = drafts.homeserver.clone();
        let tf = TextField {
            placeholder: "https://matrix.org".into(),
            max_utf16: None,
            password: false,
            label: "Homeserver".into(),
        };
        let (resp, _) = tf.show_look(
            ui,
            &mut drafts.homeserver,
            FieldLayout {
                id: Some(login_id("homeserver")),
                width: None,
            },
            INPUT,
        );
        if drafts.homeserver != before {
            local.edited_at = Some(ui.input(|i| i.time));
        }
        submit |= resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        // Discovery: on blur, or once the field has been quiet for 300 ms.
        let now = ui.input(|i| i.time);
        let quiet = local
            .edited_at
            .is_some_and(|t| now - t >= DISCOVERY_DEBOUNCE_SECS);
        if let Some(t) = local.edited_at
            && !quiet
        {
            let wait = (DISCOVERY_DEBOUNCE_SECS - (now - t)).max(0.01);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
        if (quiet || resp.lost_focus())
            && !drafts.homeserver.trim().is_empty()
            && local.discovered != drafts.homeserver
        {
            local.edited_at = None;
            local.discovered = drafts.homeserver.clone();
            out.push(S::Discover(drafts.homeserver.clone()));
        }
        muted_line(ui, "Enter your homeserver's address. HTTPS required.");
        if let Some(h) = &view.hint {
            muted_line(ui, h);
        }

        caption(ui, "ACCOUNT");
        let tf = TextField {
            placeholder: "user".into(),
            max_utf16: None,
            password: false,
            label: "User name".into(),
        };
        let (r, _) = tf.show_look(
            ui,
            &mut drafts.user,
            FieldLayout {
                id: Some(login_id("user")),
                width: None,
            },
            INPUT,
        );
        submit |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let tf = TextField {
            placeholder: "password".into(),
            max_utf16: None,
            password: true,
            label: "Password".into(),
        };
        let (r, _) = tf.show_look(
            ui,
            &mut drafts.password,
            FieldLayout {
                id: Some(login_id("password")),
                width: None,
            },
            INPUT,
        );
        submit |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let text = if view.busy {
            "Signing in…"
        } else {
            "Sign in"
        };
        if btn(ui, text, ButtonKind::Primary, true).clicked() {
            submit = true;
        }
    });
    if submit && editable {
        out.push(S::Login(LoginRequest {
            homeserver: drafts.homeserver.clone(),
            user: drafts.user.clone(),
            password: drafts.password.clone(),
        }));
    }
    // The section's `gap:0.5rem` separates the form from what follows it.
    if view.refusal.is_some() || view.error.is_some() {
        ui.add_space(10.0);
    }
    if let Some(r) = &view.refusal {
        err_box(ui, &r.message());
        if matches!(r, pa_matrix_session::BootRefusal::WipePending) {
            ui.add_space(10.0);
            if btn(ui, texts::START_FRESH, ButtonKind::Primary, true).clicked() {
                out.push(S::StartFresh);
            }
            ui.add_space(10.0);
            crate::widgets::hint(ui, texts::START_FRESH_HINT);
        }
    } else if let Some(e) = &view.error {
        err_box(ui, e);
    }
    out
}

/// One `.pa-b` of the strip at `rect`: the bevel, a centred glyph, the keyboard ring.
fn strip_button(
    ui: &mut Ui,
    rect: Rect,
    glyph: &str,
    name: &str,
    tooltip: &str,
    dim: bool,
) -> egui::Response {
    let resp = ui.interact(rect, ui.scope_id().with(("mx-strip", name)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let fill = if resp.hovered() { HOVER_FILL } else { INSET };
    let opacity = if dim { 0.5 } else { 1.0 };
    let p = ui.painter();
    let _ = opacity;
    bevel(p, rect, 0.35 * REM, fill.gamma_multiply(opacity));
    let w = text_w(ui, glyph, 17.0, false);
    paint_text(
        ui,
        Pos2::new(rect.center().x - w / 2.0, rect.center().y - 8.5),
        glyph,
        17.0,
        TEXT.gamma_multiply(opacity),
        false,
    );
    resp.on_hover_text(tooltip)
}

/// `#pa-mx-top` and the two banners under it. Returns the intents.
pub fn strip(ui: &mut Ui, view: &StripView) -> Vec<S> {
    let mut out = Vec::new();
    let compact = view.compact;
    let (mx, my, pad_x, pad_y, gap) = if compact {
        (8.0, 8.0, 8.0, 6.0, 7.0)
    } else {
        (12.0, 10.0, 12.0, 8.0, 10.0)
    };
    let left = ui.max_rect().left();
    let width = ui.max_rect().width() - 2.0 * mx;
    let h = 2.0 * BORDER_WIDTH + 2.0 * pad_y + 40.0;
    ui.add_space(my);
    let top = ui.cursor().top();
    let rect = Rect::from_min_size(Pos2::new(left + mx, top), vec2(width, h));
    ui.allocate_rect(rect, Sense::hover());
    ui.add_space(my);
    let p = ui.painter();
    bevel(p, rect, 0.45 * REM, RAISED);
    let cy = rect.center().y;
    let mut x = rect.left() + BORDER_WIDTH + pad_x;

    // The dot: 0.55 rem.
    let dot_c = Pos2::new(x + 5.5, cy);
    match view.status.dot() {
        Dot::Live => {
            glow(p, dot_c, 5.5, LIVE_DARK);
            p.circle_filled(dot_c, 5.5, LIVE_DARK);
        }
        Dot::Off => {
            p.circle_filled(dot_c, 5.5, DANGER);
        }
        Dot::Warn => {
            p.circle_filled(dot_c, 5.5, WARN);
        }
    }
    x += 11.0 + gap;
    x += paint_text(ui, Pos2::new(x, cy - 10.0), view.label(), 20.0, TEXT, false) + gap;
    if view.phase.is_none() && view.status.offers_retry() {
        let w = text_w(ui, texts::RETRY_NOW, 20.0, false);
        let r = rect_at(Pos2::new(x, cy - 10.0), w, 20.0);
        let resp = ui.interact(r, ui.scope_id().with("mx-retry"), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, texts::RETRY_NOW));
        paint_text(ui, r.min, texts::RETRY_NOW, 20.0, LINK, false);
        if resp.clicked() {
            out.push(S::RetryNow);
        }
        x += w + gap;
    }

    // The buttons end at the strip's padding edge; the avatar and the id take what is left.
    let (sign_w, bell_w) = (42.2, 53.2);
    let right = rect.right() - BORDER_WIDTH - pad_x;
    let sign_x = if compact {
        x + 34.0 + gap + 2.0 * (bell_w + gap)
    } else {
        right - sign_w
    };
    let sign = rect_at(Pos2::new(sign_x, cy - 18.5), sign_w, 37.0);
    let bell = rect_at(
        Pos2::new(sign.left() - gap - bell_w, cy - 20.0),
        bell_w,
        40.0,
    );
    let lock = rect_at(
        Pos2::new(bell.left() - gap - bell_w, cy - 20.0),
        bell_w,
        40.0,
    );

    // Your own square: 1.5 rem inside a 2 px border; it is the control for changing it.
    let av = rect_at(Pos2::new(x, cy - 17.0), 34.0, 34.0);
    let r = ui.interact(av, ui.scope_id().with("mx-me-av"), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, AVATAR_TITLE));
    avatar_box_ex(
        ui,
        av,
        0.3 * REM,
        12.0,
        true,
        &view.own_mxid,
        &view.own_mxid,
        view.avatar,
    );
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if r.clicked() {
        out.push(S::ChangePicture);
    }
    if compact && !view.own_mxid.is_empty() {
        r.on_hover_text(format!("{AVATAR_TITLE}\n{}", view.own_mxid));
    } else {
        r.on_hover_text(AVATAR_TITLE);
    }
    x += 34.0 + gap;
    if !compact && !view.own_mxid.is_empty() {
        let room = (lock.left() - gap - x).max(0.0);
        crate::look::paint_line(
            ui,
            Pos2::new(x, cy - 10.0),
            &view.own_mxid,
            20.0,
            DIM,
            false,
            room,
        );
    }

    if strip_button(
        ui,
        lock,
        "\u{1f510}",
        ENCRYPTION_NAME,
        ENCRYPTION_TITLE,
        false,
    )
    .clicked()
    {
        out.push(S::OpenEncryption);
    }
    if view.crypto.needs_attention() {
        // `.attn::after`: 0.42 rem, `top:0.05rem; right:0.05rem` of the padding box.
        let c = Pos2::new(
            lock.right() - BORDER_WIDTH - 1.0 - 4.2,
            lock.top() + BORDER_WIDTH + 1.0 + 4.2,
        );
        ui.painter().circle_filled(c, 5.2, BORDER);
        ui.painter().circle_filled(c, 4.2, PRIMARY);
    }
    let (bell_tip, dim) = if view.notifications_on {
        (NOTIFICATIONS_TITLE, false)
    } else {
        (NOTIFICATIONS_OFF_TITLE, true)
    };
    if strip_button(ui, bell, "\u{1f514}", NOTIFICATIONS_NAME, bell_tip, dim).clicked() {
        out.push(S::OpenNotifications);
    }
    if strip_button(
        ui,
        sign,
        "\u{238b}",
        SIGN_OUT_NAME,
        texts::SIGN_OUT_TITLE,
        false,
    )
    .clicked()
    {
        out.push(S::AskSignOut);
    }

    if let Some(w) = &view.warning {
        warn_box(ui, w, 12.0);
    }
    if view.wipe_failed {
        warn_box(ui, texts::WIPE_FAILED_BANNER, 12.0);
    }
    let _ = Stroke::NONE;
    out
}
