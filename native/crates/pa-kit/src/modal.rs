//! The modal stack: `<dialog>.showModal()` semantics on egui. Only the topmost modal receives
//! input, lower layers are inert and stay visible beneath it, Esc and a backdrop click cancel
//! according to the modal's policy, and Enter anywhere confirms (the window-level Enter listener
//! of `ui/dialog.ts`, ui.md 3.15).

use egui::{
    Color32, Context, Frame, Id, Key, Margin, Modifiers, Pos2, Rect, Response, Shadow, Stroke, Ui,
};

use crate::KitIntent;
use crate::tokens::*;

/// How a modal reacts to Escape / backdrop clicks (ui.md §3.15).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModalPolicy {
    /// Esc closes (cancel).
    pub esc_closes: bool,
    /// A backdrop click closes.
    pub backdrop_closes: bool,
    /// The window-level Enter quirk: Enter anywhere triggers the default button.
    pub enter_submits: bool,
}

impl ModalPolicy {
    /// Esc, backdrop and Enter all act: every dialog primitive.
    pub const DIALOG: ModalPolicy = ModalPolicy {
        esc_closes: true,
        backdrop_closes: true,
        enter_submits: true,
    };
}

/// Opaque id of a pushed modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModalId(pub u64);

/// A modal's body: draws itself, reports when done.
pub trait Modal: Send {
    /// Title for the head and AccessKit.
    fn title(&self) -> String;
    /// Policy.
    fn policy(&self) -> ModalPolicy;
    /// Draws; returns `true` when the modal should close.
    fn show(&mut self, ui: &mut Ui, out: &mut Vec<KitIntent>) -> bool;
    /// Enter was pressed while this modal is on top and its policy asks for it. Returns `true` to
    /// close; intents it raises go to `out`. Default: do nothing.
    fn submit(&mut self, _out: &mut Vec<KitIntent>) -> bool {
        false
    }
    /// The modal is being dismissed by Esc or a backdrop click (it then closes). Default: nothing.
    fn cancel(&mut self) {}
    /// The modal draws its own panel (head, border, shadow) and wants no `.box` around it.
    fn bare(&self) -> bool {
        false
    }
    /// The widest the body may be, px.
    fn max_width(&self) -> f32 {
        24.0 * REM
    }
}

/// The modal stack: only the top gets input, lower layers are inert.
#[derive(Default)]
pub struct ModalStack {
    stack: Vec<(ModalId, Box<dyn Modal>)>,
    next: u64,
    /// Keys whose press was taken by a modal: their RELEASE is dropped too, so it cannot
    /// activate whatever gets focus once the modal is gone.
    swallow_release: Vec<Key>,
    /// The `openPaDialog` panel dialog currently in the stack (one at a time).
    pub(crate) pa_dialog: Option<ModalId>,
}

/// Backdrop colour (`rgba(0,0,0,.55)`).
pub const BACKDROP: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 140);

impl ModalStack {
    /// Pushes a modal.
    pub fn push(&mut self, m: Box<dyn Modal>) -> ModalId {
        let id = ModalId(self.next);
        self.next += 1;
        self.stack.push((id, m));
        id
    }

    /// Whether any modal is open (the world then gets no keyboard).
    pub fn is_open(&self) -> bool {
        !self.stack.is_empty()
    }

    /// Number of open modals.
    pub fn len(&self) -> usize {
        self.stack.len()
    }

    /// No modal is open.
    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    /// Closes a modal without it being asked (its `cancel` runs).
    pub fn close(&mut self, id: ModalId) -> bool {
        if self.pa_dialog == Some(id) {
            self.pa_dialog = None;
        }
        if let Some(i) = self.stack.iter().position(|(m, _)| *m == id) {
            let (_, mut m) = self.stack.remove(i);
            m.cancel();
            true
        } else {
            false
        }
    }

    /// Removes a modal WITHOUT its `cancel` running (the browser's `dialog.close()`): only its drop
    /// side effects, such as a panel dialog's `onClose`, happen.
    pub fn close_silent(&mut self, id: ModalId) -> bool {
        if self.pa_dialog == Some(id) {
            self.pa_dialog = None;
        }
        if let Some(i) = self.stack.iter().position(|(m, _)| *m == id) {
            self.stack.remove(i);
            true
        } else {
            false
        }
    }

    /// Draws all layers, input only to the top; returns the ids that closed this frame.
    pub fn show(&mut self, ctx: &Context, out: &mut Vec<KitIntent>) -> Vec<ModalId> {
        let mut closed: Vec<ModalId> = Vec::new();
        // Whether the last input was the keyboard is only learnt when a control asks. Asking here,
        // every frame, lets the click that raised a dialog count: its buttons then take their
        // initial focus without a ring, as a browser draws none for focus set by a script.
        let _ = crate::draw::focus_visible(ctx);
        if !self.swallow_release.is_empty() {
            let keys = &mut self.swallow_release;
            ctx.input_mut(|inp| {
                inp.events.retain(|e| {
                    !matches!(e, egui::Event::Key { key, pressed: false, .. } if keys.contains(key))
                });
            });
            // A release that never comes (focus lost) must not eat the next one forever.
            let held = ctx.input(|inp| keys.iter().any(|k| inp.key_down(*k)));
            if !held {
                keys.clear();
            }
        }
        let last = self.stack.len().checked_sub(1);
        // Window-level keys, for the top modal only, taken BEFORE any widget can see them: a
        // focused Cancel button must not turn Enter into a cancel, and a TextEdit must not
        // swallow Escape.
        if let Some(i) = last {
            let (id, m) = &mut self.stack[i];
            let pol = m.policy();
            if pol.enter_submits
                && ctx.input_mut(|inp| inp.consume_key(Modifiers::NONE, Key::Enter))
            {
                self.swallow_release.push(Key::Enter);
                if m.submit(out) {
                    closed.push(*id);
                }
            }
            if closed.is_empty()
                && pol.esc_closes
                && ctx.input_mut(|inp| inp.consume_key(Modifiers::NONE, Key::Escape))
            {
                self.swallow_release.push(Key::Escape);
                m.cancel();
                closed.push(*id);
            }
        }
        for (i, (id, m)) in self.stack.iter_mut().enumerate() {
            if closed.contains(id) {
                continue;
            }
            let top = Some(i) == last;
            let max_w = m.max_width();
            let title = m.title();
            let pol = m.policy();
            let resp = egui::Modal::new(Id::unique(("pa-kit/modal", id.0)))
                .backdrop_color(BACKDROP)
                .frame(Frame::NONE)
                .show(ctx, |ui| {
                    if !top {
                        ui.disable();
                    }
                    if m.bare() {
                        let out = ui.scope(|ui| m.show(ui, out));
                        name_dialog(ui, &out.response, &title);
                        out.inner
                    } else {
                        box_frame(ui, max_w, &title, |ui| m.show(ui, out))
                    }
                });
            if resp.inner {
                closed.push(*id);
            } else if top && pol.backdrop_closes && resp.backdrop_response.clicked() {
                m.cancel();
                closed.push(*id);
            }
        }
        self.stack.retain(|(id, _)| !closed.contains(id));
        if self.pa_dialog.is_some_and(|p| closed.contains(&p)) {
            self.pa_dialog = None;
        }
        closed
    }
}

/// The dialog box: `.box` of `ui/dialog.ts` (panel look, padding 1.1 x 1.2 rem), named for
/// AccessKit as a dialog.
fn box_frame<R>(ui: &mut Ui, max_w: f32, title: &str, f: impl FnOnce(&mut Ui) -> R) -> R {
    let frame = Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
        .corner_radius(PANEL_RADIUS)
        .inner_margin(Margin::symmetric(24, 22))
        .shadow(Shadow {
            offset: [0, 12],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(140),
        });
    let out = frame.show(ui, |ui| {
        ui.set_max_width(max_w);
        f(ui)
    });
    name_dialog(ui, &out.response, title);
    bevel_panel(ui, out.response.rect);
    out.inner
}

fn name_dialog(ui: &Ui, resp: &Response, title: &str) {
    let id = resp.id.with("dialog");
    let named = ui.interact(resp.rect, id, egui::Sense::hover());
    named.widget_info(|| egui::WidgetInfo::labeled(egui::Role::GenericContainer, true, title));
    ui.ctx().accesskit_node_builder(id, |n| {
        n.set_role(egui::accesskit::Role::Dialog);
    });
}

/// `inset 0 2px 0 #292725, inset 0 -3px 0 #030303` on a panel-like rect.
pub(crate) fn bevel_panel(ui: &Ui, rect: Rect) {
    let inner = rect.shrink(BORDER_WIDTH);
    let inset = PANEL_RADIUS * 0.55;
    ui.painter().rect_filled(
        Rect::from_min_max(
            Pos2::new(inner.left() + inset, inner.top()),
            Pos2::new(inner.right() - inset, inner.top() + 2.0),
        ),
        0.0,
        PANEL_BEVEL_TOP,
    );
    ui.painter().rect_filled(
        Rect::from_min_max(
            Pos2::new(inner.left() + inset, inner.bottom() - 3.0),
            Pos2::new(inner.right() - inset, inner.bottom()),
        ),
        0.0,
        PANEL_BEVEL_BOTTOM,
    );
}
