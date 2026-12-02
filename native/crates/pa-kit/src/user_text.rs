//! `user_text`: pa-text layouts of server- and user-written strings, painted as egui meshes, with
//! selection (within a block and across blocks), links, copy, and an AccessKit label carrying the
//! LOGICAL string. Every such string goes through here, never `ui.label` (egui has no bidi).

use egui::{
    Color32, CursorIcon, Event, Key, Pos2, Rect, Response, Role, Sense, Ui, WidgetInfo, vec2,
};
use pa_text::{Align, BlockSelection, Direction, RichText};

use crate::KitIntent;
use crate::host::TextHost;
use crate::tokens::*;

/// How a block of user text is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UserTextOpts {
    /// Font size, px.
    pub size: f32,
    /// Line height px; 0 = the font's own.
    pub line_height: f32,
    /// Default colour.
    pub color: Color32,
    /// Wrap at the available width.
    pub wrap: bool,
    /// The pointer can select it.
    pub selectable: bool,
    /// Alignment inside the wrap width.
    pub align: Align,
}

impl Default for UserTextOpts {
    fn default() -> Self {
        UserTextOpts {
            size: 19.0,
            line_height: 0.0,
            color: TEXT,
            wrap: true,
            selectable: true,
            align: Align::Start,
        }
    }
}

/// Selection state shared by consecutive blocks (a chat log, a timeline): the user drags from one
/// block into another and copies the logical text between.
#[derive(Debug, Clone, Default)]
pub struct SelectionScope {
    /// The selection, `(block, byte)` ends.
    pub selection: BlockSelection,
    dragging: bool,
    active: bool,
    claimed_press: bool,
    texts: Vec<String>,
    copied_pass: u64,
}

impl SelectionScope {
    /// Call once per frame before the first block.
    pub fn begin_frame(&mut self) {
        self.texts.clear();
        self.claimed_press = false;
    }

    /// Logical text of the selection over the blocks shown this frame.
    pub fn selected_text(&self) -> String {
        self.selection.copy_text(&self.texts)
    }

    /// Handles what only the whole scope can: Ctrl+A, Ctrl+C, and a press outside every block
    /// (which clears). Call after the last block.
    pub fn finish(&mut self, ui: &Ui, out: &mut Vec<KitIntent>) {
        let pressed = ui.input(|i| i.pointer.any_pressed());
        if pressed && !self.claimed_press {
            self.selection.clear();
            self.active = false;
        }
        if ui.input(|i| i.pointer.any_released()) {
            self.dragging = false;
        }
        if !self.active {
            return;
        }
        let pass = ui.ctx().cumulative_pass_nr();
        let (copy, all) = ui.input(|i| {
            (
                i.events.iter().any(|e| matches!(e, Event::Copy)),
                i.modifiers.command && i.key_pressed(Key::A),
            )
        });
        if all {
            let lens: Vec<usize> = self.texts.iter().map(String::len).collect();
            self.selection.select_all(&lens);
        }
        if copy && self.copied_pass != pass {
            self.copied_pass = pass;
            let t = self.selected_text();
            if !t.is_empty() {
                out.push(KitIntent::Copy(t));
            }
        }
    }
}

fn is_openable(target: &str) -> bool {
    let t = target.trim_start().to_ascii_lowercase();
    t.starts_with("https://") || t.starts_with("http://")
}

/// Paints one paragraph of user text (default look) and handles selection, links and copy.
pub fn user_text(ui: &mut Ui, text: &RichText, out: &mut Vec<KitIntent>) -> Response {
    user_text_ext(ui, text, &UserTextOpts::default(), out)
}

/// [`user_text`] with a look.
pub fn user_text_ext(
    ui: &mut Ui,
    text: &RichText,
    opts: &UserTextOpts,
    out: &mut Vec<KitIntent>,
) -> Response {
    let scope_id = ui.next_auto_id().with("pa-kit/ut-scope");
    let mut scope: SelectionScope = ui.data(|d| d.get_temp(scope_id)).unwrap_or_default();
    scope.begin_frame();
    let r = user_text_in(ui, &mut scope, 0, text, opts, out);
    scope.finish(ui, out);
    ui.data_mut(|d| d.insert_temp(scope_id, scope));
    r
}

/// One block of a [`SelectionScope`]. Blocks must be shown in index order, `index` counting from
/// 0 each frame.
pub fn user_text_in(
    ui: &mut Ui,
    scope: &mut SelectionScope,
    index: usize,
    text: &RichText,
    opts: &UserTextOpts,
    out: &mut Vec<KitIntent>,
) -> Response {
    let host = TextHost::of(ui.ctx());
    let max_w = opts.wrap.then(|| ui.available_width().max(1.0));
    let layout = host.layout(
        ui.ctx(),
        text,
        opts.size,
        opts.line_height,
        opts.color,
        max_w,
        opts.align,
    );
    let (w, h) = layout.size();
    let w = match (max_w, layout.direction()) {
        (Some(m), Direction::Rtl) => m,
        _ => w,
    };
    let has_links = !layout.links().is_empty();
    let sense = if opts.selectable {
        Sense::click_and_drag()
    } else if has_links {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(w.ceil(), h.ceil().max(1.0)), sense);
    let logical = layout.text().to_owned();
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, ui.is_enabled(), &logical));
    scope.texts.push(logical.clone());
    debug_assert_eq!(
        scope.texts.len(),
        index + 1,
        "blocks must be shown in order"
    );

    let local = |p: Pos2| p - rect.min;
    if opts.selectable {
        let ptr = ui.input(|i| i.pointer.interact_pos());
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        if let Some(p) = ptr.filter(|p| rect.contains(*p)) {
            let l = local(p);
            if pressed {
                scope.selection.begin(index, layout.hit(l.x, l.y).byte);
                scope.dragging = true;
            } else if scope.dragging && ui.input(|i| i.pointer.primary_down()) {
                scope.selection.extend(index, layout.hit(l.x, l.y).byte);
            }
        }
        if resp.double_clicked()
            && let Some(p) = ptr
        {
            let l = local(p);
            let r = layout.word_at(l.x, l.y);
            scope.selection.anchor = Some((index, r.start));
            scope.selection.focus = Some((index, r.end));
        }
        if pressed && ptr.is_some_and(|p| rect.contains(p)) {
            scope.claimed_press = true;
            scope.active = true;
            resp.request_focus();
        }
    }

    let hovered_link = resp
        .hover_pos()
        .and_then(|p| layout.link_at(p.x - rect.left(), p.y - rect.top()))
        .map(str::to_owned);
    if let Some(target) = &hovered_link {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        if resp.clicked() && is_openable(target) {
            out.push(KitIntent::OpenLink(target.clone()));
        }
    } else if opts.selectable && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Text);
    }

    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect.expand(2.0));
        if let Some(r) = scope.selection.range_in(index, logical.len()) {
            for s in layout.selection_rects(r) {
                painter.rect_filled(
                    Rect::from_min_max(rect.min + vec2(s[0], s[1]), rect.min + vec2(s[2], s[3])),
                    0.0,
                    ui.visuals().selection.bg_fill,
                );
            }
        }
        host.paint(&painter, rect.min, &layout, None);
    }
    resp
}

/// A non-interactive, non-selectable single line or wrapped paragraph in the house font. For
/// strings the CODE wrote (labels, headings); server or user text uses [`user_text`].
pub fn house_label(ui: &mut Ui, text: &str, size: f32, color: Color32) -> Response {
    let mut sink = Vec::new();
    user_text_ext(
        ui,
        &RichText::plain(text),
        &UserTextOpts {
            size,
            color,
            selectable: false,
            wrap: false,
            ..UserTextOpts::default()
        },
        &mut sink,
    )
}

/// A heading the code wrote, in the bold the original's `<h4>` has (`font-weight:600`).
pub fn house_title(ui: &mut Ui, text: &str, size: f32, color: Color32) -> Response {
    let mut sink = Vec::new();
    user_text_ext(
        ui,
        &RichText {
            spans: vec![pa_text::Span {
                text: text.to_owned(),
                style: pa_text::SpanStyle {
                    bold: true,
                    ..pa_text::SpanStyle::default()
                },
            }],
        },
        &UserTextOpts {
            size,
            color,
            selectable: false,
            wrap: false,
            ..UserTextOpts::default()
        },
        &mut sink,
    )
}

/// Wrapped variant of [`house_label`].
pub fn house_paragraph(ui: &mut Ui, text: &str, size: f32, color: Color32) -> Response {
    let mut sink = Vec::new();
    user_text_ext(
        ui,
        &RichText::plain(text),
        &UserTextOpts {
            size,
            color,
            selectable: false,
            wrap: true,
            ..UserTextOpts::default()
        },
        &mut sink,
    )
}
