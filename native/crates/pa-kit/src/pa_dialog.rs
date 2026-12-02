//! `openPaDialog` (`ui/paDialog.ts`, UI-68): the panel dialog that hosts arbitrary body content.
//!
//! Contract, as in the TypeScript:
//! * one at a time: [`open_pa_dialog`] removes the current panel dialog first (its `on_close`
//!   runs, its `on_cancel` does not);
//! * a 22 rem panel with a header (title, `✕` chip), the body, then a right-aligned footer;
//! * an automatic `Cancel` button unless `dismissable` is false; with `dismissable: false` there
//!   is no `✕` either and Esc and a backdrop click do nothing;
//! * Esc, backdrop, `✕`, Cancel and [`close_pa_dialog`] call `on_cancel` then close;
//! * a button handler returning `false` keeps the dialog open, anything else closes it (the
//!   handler here returns `true` to close, so `()`-like handlers read naturally as `|_| true`);
//! * `on_close` runs exactly once on every path, including the stack being dropped (it is the
//!   dialog's `Drop`);
//! * initial focus: the first control the body gave focus to, otherwise the first footer button;
//! * a dialog may name a DEFAULT button ([`PaDialog::enter`], not in the TypeScript): it takes the
//!   initial focus instead, and Enter presses it wherever the focus is, except on Cancel, where
//!   Enter cancels. Without one a `<dialog>` has no window-level Enter.
//!
//! Opening another dialog from a button handler: the handler cannot reach the stack, so it pushes
//! an intent for the app to open the next one and returns `false`; the app's `open_pa_dialog`
//! replaces this one (the "+ New room" case of ui.md 3.15 then needs no care).

use egui::{Align, Layout, Ui, vec2};

use crate::KitIntent;
use crate::modal::{Modal, ModalId, ModalPolicy, ModalStack};
use crate::tokens::*;
use crate::widgets::{BtnLook, ButtonKind, button_named, panel};

/// The panel's width, 22 rem.
pub const PA_DIALOG_WIDTH: f32 = 22.0 * REM;

type Body = Box<dyn FnMut(&mut Ui, &mut Vec<KitIntent>) + Send>;
type Handler = Box<dyn FnMut(&mut Vec<KitIntent>) -> bool + Send>;

/// One footer button.
pub struct PaDialogButton {
    /// Label.
    pub label: String,
    /// `primary` / `danger` look; `None` is the plain button.
    pub kind: Option<ButtonKind>,
    /// Click handler; returns `true` to close, `false` to keep the dialog open.
    pub on_click: Handler,
}

impl PaDialogButton {
    /// A button.
    pub fn new(
        label: impl Into<String>,
        kind: Option<ButtonKind>,
        on_click: impl FnMut(&mut Vec<KitIntent>) -> bool + Send + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            kind,
            on_click: Box::new(on_click),
        }
    }
}

/// The options of [`open_pa_dialog`].
pub struct PaDialog {
    /// Header title.
    pub title: String,
    /// Body content, drawn every frame.
    pub body: Body,
    /// Footer buttons (a Cancel is prepended unless `dismissable` is false).
    pub buttons: Vec<PaDialogButton>,
    /// Called when the dialog is cancelled (not when a button closes it).
    pub on_cancel: Option<Box<dyn FnMut() + Send>>,
    /// Called exactly once when the dialog is gone, whatever the reason.
    pub on_close: Option<Box<dyn FnOnce() + Send>>,
    /// `false`: no way out but the buttons.
    pub dismissable: bool,
    /// The default button, an index into `buttons`: it takes the initial focus and Enter presses
    /// it (while the focus is on Cancel, Enter cancels). `None`: Enter only activates the
    /// focused button, and the first footer button has the focus.
    pub enter: Option<usize>,
}

impl PaDialog {
    /// A dismissable dialog with no buttons and no callbacks.
    pub fn new(
        title: impl Into<String>,
        body: impl FnMut(&mut Ui, &mut Vec<KitIntent>) + Send + 'static,
    ) -> Self {
        Self {
            title: title.into(),
            body: Box::new(body),
            buttons: Vec::new(),
            on_cancel: None,
            on_close: None,
            dismissable: true,
            enter: None,
        }
    }
}

struct Live {
    d: PaDialog,
    pending: bool,
    /// The automatic Cancel button had the focus when the dialog was last drawn.
    cancel_focused: bool,
}

impl Drop for Live {
    fn drop(&mut self) {
        if let Some(f) = self.d.on_close.take() {
            f();
        }
    }
}

impl Live {
    fn do_cancel(&mut self) {
        if let Some(f) = self.d.on_cancel.as_mut() {
            f();
        }
    }
}

impl Modal for Live {
    fn title(&self) -> String {
        self.d.title.clone()
    }
    fn policy(&self) -> ModalPolicy {
        ModalPolicy {
            esc_closes: self.d.dismissable,
            backdrop_closes: self.d.dismissable,
            // A <dialog> has no window-level Enter: Enter only activates the focused button.
            // A dialog with a default button asks for it.
            enter_submits: self.d.enter.is_some_and(|i| i < self.d.buttons.len()),
        }
    }
    fn submit(&mut self, out: &mut Vec<KitIntent>) -> bool {
        if self.cancel_focused {
            self.do_cancel();
            return true;
        }
        match self.d.enter.and_then(|i| self.d.buttons.get_mut(i)) {
            Some(b) => (b.on_click)(out),
            None => false,
        }
    }
    fn cancel(&mut self) {
        self.do_cancel();
    }
    fn max_width(&self) -> f32 {
        PA_DIALOG_WIDTH
    }
    fn bare(&self) -> bool {
        true
    }
    fn show(&mut self, ui: &mut Ui, out: &mut Vec<KitIntent>) -> bool {
        // `.pa-panel` at `width:22rem`: the panel draws its own head, border and shadow.
        ui.set_width(PA_DIALOG_WIDTH);
        let title = self.d.title.clone();
        let dismissable = self.d.dismissable;
        let mut done = false;
        let closed = panel(ui, &title, dismissable, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.4 * REM, 0.0);
            (self.d.body)(ui, out);
            ui.add_space(0.4 * REM);
            let pending = self.pending && ui.is_enabled();
            let mut first_btn = None;
            // `.pa-foot`: right-aligned, in the order Cancel, then the buttons as given.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.5 * REM;
                let mut clicked: Option<usize> = None;
                let mut cancel_clicked = false;
                // Right-to-left: draw the last button first.
                for (i, b) in self.d.buttons.iter().enumerate().rev() {
                    let kind = b.kind.unwrap_or(ButtonKind::Normal);
                    let r = button_named(ui, &b.label, &b.label, &BtnLook::of(kind, false), None);
                    if self.d.enter == Some(i) || (i == 0 && !self.d.dismissable) {
                        first_btn = Some(r.clone());
                    }
                    if r.clicked() {
                        clicked = Some(i);
                    }
                }
                if self.d.dismissable {
                    let r = button_named(
                        ui,
                        "Cancel",
                        "Cancel",
                        &BtnLook::of(ButtonKind::Normal, false),
                        None,
                    );
                    if self.d.enter.is_none() {
                        first_btn = Some(r.clone());
                    }
                    self.cancel_focused = r.has_focus();
                    cancel_clicked = r.clicked();
                }
                if cancel_clicked {
                    self.do_cancel();
                    done = true;
                } else if let Some(i) = clicked
                    && (self.d.buttons[i].on_click)(out)
                {
                    done = true;
                }
            });
            if pending {
                let any = ui.memory(|m| m.focused().is_some());
                if any {
                    self.pending = false;
                } else if let Some(r) = first_btn {
                    r.request_focus();
                }
            }
        });
        if closed {
            self.do_cancel();
            done = true;
        }
        done
    }
}

/// Opens a panel dialog, replacing the one that is open. Returns its id.
pub fn open_pa_dialog(stack: &mut ModalStack, d: PaDialog) -> ModalId {
    if let Some(cur) = stack.pa_dialog.take() {
        stack.close_silent(cur);
    }
    let id = stack.push(Box::new(Live {
        d,
        pending: true,
        cancel_focused: false,
    }));
    stack.pa_dialog = Some(id);
    id
}

/// `paDialogOpen()`.
pub fn pa_dialog_open(stack: &ModalStack) -> bool {
    stack.pa_dialog.is_some()
}

/// `closePaDialog()`: as if Cancel (`on_cancel`, then `on_close`). Returns whether one was open.
pub fn close_pa_dialog(stack: &mut ModalStack) -> bool {
    match stack.pa_dialog {
        Some(id) => stack.close(id),
        None => false,
    }
}
