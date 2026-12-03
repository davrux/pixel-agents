//! Formatted bodies (richHtml.ts, matrix.md §3.5.4, MATRIX-68/103): `org.matrix.custom.html` is
//! parsed inertly with html5ever, rebuilt from an allow-list into a [`Node`] tree (nothing is ever
//! copied wholesale, so an attribute nobody thought about cannot survive), and flattened into
//! [`RichText`] blocks for pa-text. Element features the sanitiser drops (spoilers, colours,
//! custom emotes, maths) are flattened exactly as the TypeScript flattens them.
//!
//! The tree is pinned against `tests/fixtures/richhtml.json`: the TypeScript's output over an
//! Element-style corpus, a seeded tag soup and the depth and node-count limits.
//!
//! Ported from `native/crates/pa-matrix-timeline/src/richhtml.rs`.

use crate::text::rich::{RichText, SpanStyle};
use html5ever::tendril::TendrilSink;
use html5ever::{ParseOpts, parse_document};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

use crate::text::fmt::{LinkSeg, linkify};
use crate::text::markdown::safe_url;

/// Nodes visited before the message is cut short.
pub const MAX_NODES: i32 = 4000;
/// Depth of allowed elements before the message is cut short.
pub const MAX_DEPTH: usize = 32;
/// The line shown after a truncated message.
pub const TRUNCATED_NOTE: &str = "(message shortened \u{2014} it was too large to display in full)";

/// A sanitised element: one of the allow-listed tags with only the attributes that survived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// Lower-case tag (`span` for an inline image placeholder).
    pub tag: String,
    /// `a href`, validated.
    pub href: Option<String>,
    /// `code class` (`language-x`) or `mx-inline-img`.
    pub class: Option<String>,
    /// `ol start`, 1..=999999.
    pub start: Option<u32>,
    /// Children.
    pub children: Vec<Node>,
}

/// A sanitised node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    /// Text.
    Text(String),
    /// An element.
    Element(Element),
}

/// The sanitiser's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sanitized {
    /// Top-level nodes.
    pub nodes: Vec<Node>,
    /// The node or depth budget cut the message short.
    pub truncated: bool,
}

const ALLOWED: &[&str] = &[
    "p",
    "br",
    "div",
    "span",
    "b",
    "strong",
    "i",
    "em",
    "u",
    "s",
    "del",
    "sup",
    "sub",
    "code",
    "pre",
    "blockquote",
    "ul",
    "ol",
    "li",
    "hr",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "a",
    "table",
    "thead",
    "tbody",
    "tr",
    "th",
    "td",
    "caption",
    "details",
    "summary",
];

const DROP_WHOLE: &[&str] = &[
    "script", "style", "noscript", "template", "iframe", "object", "embed", "svg", "math", "mx-reply", "form", "input",
    "button", "select", "textarea", "link", "meta", "base", "title", "head",
];

/// `hasFormattedBody`: the content asks for the HTML path.
pub fn has_formatted_body(content: &serde_json::Value) -> bool {
    content.get("format").and_then(|v| v.as_str()) == Some("org.matrix.custom.html")
        && content
            .get("formatted_body")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty())
}

struct Budget {
    nodes: i32,
    truncated: bool,
}

fn attr(el: &Handle, name: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &el.data else {
        return None;
    };
    attrs
        .borrow()
        .iter()
        .find(|a| &*a.name.local == name)
        .map(|a| a.value.to_string())
}

/// `Number.parseInt(value, 10)`: leading whitespace, an optional sign, then digits.
fn parse_int(value: &str) -> Option<f64> {
    let t = value.trim_start_matches(crate::text::js::is_space);
    let (neg, rest) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    let mut n = 0f64;
    for d in digits.bytes() {
        n = n * 10.0 + f64::from(d - b'0');
    }
    Some(if neg { -n } else { n })
}

/// `^language-([A-Za-z0-9_+#.-]{1,32})$` on the trimmed class.
fn language_class(value: &str) -> Option<String> {
    let t = crate::text::js::trim(value);
    let lang = t.strip_prefix("language-")?;
    let n = lang.chars().count();
    let ok = (1..=32).contains(&n)
        && lang
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '#' | '.' | '-'));
    ok.then(|| format!("language-{lang}"))
}

fn push_text(dest: &mut Vec<Node>, text: String) {
    dest.push(Node::Text(text));
}

fn push_linkified(dest: &mut Vec<Node>, text: &str) {
    for seg in linkify(text) {
        match seg {
            LinkSeg::Text(t) => push_text(dest, t),
            LinkSeg::Link(u) => dest.push(Node::Element(Element {
                tag: "a".into(),
                href: Some(u.clone()),
                class: None,
                start: None,
                children: vec![Node::Text(u)],
            })),
        }
    }
}

fn copy_children(src: &Handle, dest: &mut Vec<Node>, depth: usize, budget: &mut Budget, literal: bool) {
    let kids: Vec<Handle> = src.children.borrow().clone();
    for child in kids {
        if budget.nodes <= 0 {
            budget.truncated = true;
            return;
        }
        budget.nodes -= 1;
        match &child.data {
            NodeData::Text { contents } => {
                let text = contents.borrow().to_string();
                if text.is_empty() {
                    continue;
                }
                if literal {
                    push_text(dest, text);
                } else {
                    push_linkified(dest, &text);
                }
            }
            NodeData::Element { name, .. } => {
                let local: &str = &name.local;
                let tag = local.to_ascii_lowercase();
                if DROP_WHOLE.contains(&tag.as_str()) {
                    continue;
                }
                if tag == "img" {
                    let alt = attr(&child, "alt")
                        .filter(|s| !s.is_empty())
                        .or_else(|| attr(&child, "title").filter(|s| !s.is_empty()))
                        .unwrap_or_default();
                    let text = if alt.is_empty() {
                        "[image]".to_owned()
                    } else {
                        format!("[{alt}]")
                    };
                    dest.push(Node::Element(Element {
                        tag: "span".into(),
                        href: None,
                        class: Some("mx-inline-img".into()),
                        start: None,
                        children: vec![Node::Text(text)],
                    }));
                    continue;
                }
                if !ALLOWED.contains(&tag.as_str()) {
                    if depth < MAX_DEPTH {
                        copy_children(&child, dest, depth + 1, budget, literal);
                    }
                    continue;
                }
                if depth >= MAX_DEPTH {
                    budget.truncated = true;
                    continue;
                }
                let mut clean = Element {
                    tag: tag.clone(),
                    href: None,
                    class: None,
                    start: None,
                    children: Vec::new(),
                };
                match tag.as_str() {
                    "a" => {
                        clean.href = attr(&child, "href").and_then(|v| safe_url(&v));
                    }
                    "code" => {
                        clean.class = attr(&child, "class").and_then(|v| language_class(&v));
                    }
                    "ol" => {
                        clean.start = attr(&child, "start")
                            .and_then(|v| parse_int(&v))
                            .filter(|n| *n > 0.0 && *n < 1_000_000.0)
                            .map(|n| n as u32);
                    }
                    _ => {}
                }
                if tag == "a" && clean.href.is_none() {
                    copy_children(&child, dest, depth + 1, budget, literal);
                    continue;
                }
                let now_literal = literal || tag == "pre" || tag == "code";
                copy_children(&child, &mut clean.children, depth + 1, budget, now_literal);
                dest.push(Node::Element(clean));
            }
            _ => {}
        }
    }
}

fn find_body(doc: &Handle) -> Option<Handle> {
    let html = doc.children.borrow().iter().find_map(|c| match &c.data {
        NodeData::Element { name, .. } if &*name.local == "html" => Some(c.clone()),
        _ => None,
    })?;
    html.children.borrow().iter().find_map(|c| match &c.data {
        NodeData::Element { name, .. } if &*name.local == "body" => Some(c.clone()),
        _ => None,
    })
}

/// `renderFormattedBody`: `None` when nothing is renderable (the caller falls back to the plain body).
pub fn sanitize(html: &str) -> Option<Sanitized> {
    let mut opts = ParseOpts::default();
    // DOMParser parses with scripting disabled.
    opts.tree_builder.scripting_enabled = false;
    let dom = parse_document(RcDom::default(), opts).from_utf8().one(html.as_bytes());
    let body = find_body(&dom.document)?;
    let mut budget = Budget {
        nodes: MAX_NODES,
        truncated: false,
    };
    let mut nodes = Vec::new();
    copy_children(&body, &mut nodes, 0, &mut budget, false);
    if nodes.is_empty() {
        return None;
    }
    Some(Sanitized {
        nodes,
        truncated: budget.truncated,
    })
}

/// One block of a rendered body.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// Running text.
    Text(RichText),
    /// A code block: the copy button copies `text` (minus one trailing newline).
    Code {
        /// The block's text.
        text: String,
        /// `language-x` hint, if any.
        lang: Option<String>,
    },
}

/// A formatted body ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    /// Blocks in order.
    pub blocks: Vec<Block>,
    /// The note `(message shortened — ...)` is to be shown.
    pub truncated: bool,
}

impl Rendered {
    /// The plain text the body reads as (blocks joined by newlines).
    pub fn text(&self) -> String {
        self.blocks
            .iter()
            .map(|b| match b {
                Block::Text(t) => t.text(),
                Block::Code { text, .. } => text.clone(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

struct Flat {
    blocks: Vec<Block>,
    cur: RichText,
    /// A line break is owed before the next visible thing (a block ended).
    owe_break: bool,
    /// The current line has been started (its prefix is written).
    started: bool,
    /// A word has been written on the current line.
    after_word: bool,
    /// A collapsed whitespace run is waiting for the next word.
    space: bool,
    quote: usize,
    pending_prefix: Option<String>,
}

fn user_of_href(href: &str) -> Option<String> {
    crate::text::mentions::user_id_from_permalink(href)
}

impl Flat {
    fn new() -> Flat {
        Flat {
            blocks: Vec::new(),
            cur: RichText::default(),
            owe_break: false,
            started: false,
            after_word: false,
            space: false,
            quote: 0,
            pending_prefix: None,
        }
    }

    fn flush(&mut self) {
        self.cur.spans.retain(|s| !s.text.is_empty());
        if !self.cur.spans.is_empty() {
            self.blocks.push(Block::Text(std::mem::take(&mut self.cur)));
        }
        self.started = false;
        self.after_word = false;
        self.space = false;
        self.owe_break = false;
    }

    fn newline(&mut self, style: &SpanStyle) {
        self.cur.push("\n", style.clone());
        self.started = false;
        self.after_word = false;
        self.space = false;
    }

    /// Called before anything visible is written: settles an owed break and writes the line's prefix.
    fn begin_line(&mut self) {
        if self.owe_break {
            if self.started {
                self.newline(&SpanStyle::default());
            }
            self.owe_break = false;
        }
        if !self.started {
            let mut p = "> ".repeat(self.quote);
            if let Some(extra) = self.pending_prefix.take() {
                p.push_str(&extra);
            }
            if !p.is_empty() {
                self.cur.push(p, SpanStyle::default());
            }
            self.started = true;
            self.after_word = false;
        }
    }

    fn text(&mut self, t: &str, style: &SpanStyle) {
        // CSS `white-space: normal`: runs of space, tab, LF, CR and FF collapse to one space, and
        // a space at the start of a line goes away.
        let mut buf = String::new();
        for c in t.chars() {
            if matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
                self.space = true;
                continue;
            }
            if buf.is_empty() {
                self.begin_line();
            }
            if self.space {
                if self.after_word {
                    buf.push(' ');
                }
                self.space = false;
            }
            buf.push(c);
            self.after_word = true;
        }
        if !buf.is_empty() {
            self.cur.push(buf, style.clone());
        }
    }

    fn pre(&mut self, el: &Element) {
        self.flush();
        let mut text = String::new();
        collect_text(&el.children, &mut text);
        let lang = find_lang(&el.children);
        self.blocks.push(Block::Code { text, lang });
    }

    fn walk(&mut self, nodes: &[Node], style: &SpanStyle, list: &mut Vec<Option<u32>>) {
        for n in nodes {
            match n {
                Node::Text(t) => self.text(t, style),
                Node::Element(el) => self.element(el, style, list),
            }
        }
    }

    fn element(&mut self, el: &Element, style: &SpanStyle, list: &mut Vec<Option<u32>>) {
        let mut st = style.clone();
        match el.tag.as_str() {
            "br" => {
                self.begin_line();
                self.newline(style);
            }
            "hr" => {
                self.owe_break = true;
                self.begin_line();
                self.cur
                    .push("\u{2014}\u{2014}\u{2014}\u{2014}\u{2014}\u{2014}", SpanStyle::default());
                self.after_word = true;
                self.owe_break = true;
            }
            "pre" => self.pre(el),
            "p" | "div" | "details" | "caption" | "table" | "thead" | "tbody" | "tr" => {
                self.owe_break = true;
                self.walk(&el.children, &st, list);
                self.owe_break = true;
            }
            "summary" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.owe_break = true;
                st.bold = true;
                self.walk(&el.children, &st, list);
                self.owe_break = true;
            }
            "blockquote" => {
                self.owe_break = true;
                self.quote += 1;
                self.walk(&el.children, &st, list);
                self.quote -= 1;
                self.owe_break = true;
            }
            "ul" | "ol" => {
                self.owe_break = true;
                list.push(if el.tag == "ol" {
                    Some(el.start.unwrap_or(1))
                } else {
                    None
                });
                self.walk(&el.children, &st, list);
                list.pop();
                self.owe_break = true;
            }
            "li" => {
                self.owe_break = true;
                let pad = "  ".repeat(list.len().saturating_sub(1));
                let marker = match list.last_mut() {
                    Some(Some(n)) => {
                        let m = format!("{n}. ");
                        *n += 1;
                        m
                    }
                    _ => "\u{2022} ".to_owned(),
                };
                self.pending_prefix = Some(format!("{pad}{marker}"));
                self.walk(&el.children, &st, list);
                if self.pending_prefix.is_some() {
                    self.begin_line();
                }
                self.pending_prefix = None;
                self.owe_break = true;
            }
            "th" | "td" => {
                if self.after_word && !self.owe_break {
                    self.cur.push("  ", SpanStyle::default());
                    self.after_word = false;
                    self.space = false;
                }
                if el.tag == "th" {
                    st.bold = true;
                }
                self.walk(&el.children, &st, list);
            }
            "b" | "strong" => {
                st.bold = true;
                self.walk(&el.children, &st, list);
            }
            "i" | "em" => {
                st.italic = true;
                self.walk(&el.children, &st, list);
            }
            "s" | "del" => {
                st.strike = true;
                self.walk(&el.children, &st, list);
            }
            "code" => {
                st.code = true;
                self.walk(&el.children, &st, list);
            }
            "a" => {
                if let Some(href) = &el.href {
                    st.link = Some(href.clone());
                    st.mention = user_of_href(href);
                }
                self.walk(&el.children, &st, list);
            }
            _ => self.walk(&el.children, &st, list),
        }
    }
}

fn collect_text(nodes: &[Node], out: &mut String) {
    for n in nodes {
        match n {
            Node::Text(t) => out.push_str(t),
            Node::Element(e) => collect_text(&e.children, out),
        }
    }
}

fn find_lang(nodes: &[Node]) -> Option<String> {
    nodes.iter().find_map(|n| match n {
        Node::Element(e) if e.tag == "code" => e.class.clone(),
        Node::Element(e) => find_lang(&e.children),
        Node::Text(_) => None,
    })
}

/// Flattens a sanitised tree into blocks.
pub fn flatten(s: &Sanitized) -> Rendered {
    let mut f = Flat::new();
    f.walk(&s.nodes, &SpanStyle::default(), &mut Vec::new());
    f.flush();
    Rendered {
        blocks: f.blocks,
        truncated: s.truncated,
    }
}

/// `html` as blocks, or `None` when the sanitiser keeps nothing or nothing visible remains.
pub fn render(html: &str) -> Option<Rendered> {
    let r = flatten(&sanitize(html)?);
    (!r.blocks.is_empty() || r.truncated).then_some(r)
}

/// html5ever → sanitiser → spans (Element features flattened as specified). Code blocks become
/// code-styled spans; blocks are separated by a newline. Empty when nothing is renderable.
pub fn to_spans(html: &str) -> RichText {
    let Some(r) = render(html) else {
        return RichText::default();
    };
    let mut out = RichText::default();
    for (i, b) in r.blocks.iter().enumerate() {
        if i > 0 {
            out.push("\n", SpanStyle::default());
        }
        match b {
            Block::Text(t) => out.spans.extend(t.spans.clone()),
            Block::Code { text, .. } => {
                out.push(
                    text.strip_suffix('\n').unwrap_or(text).to_owned(),
                    SpanStyle {
                        code: true,
                        ..SpanStyle::default()
                    },
                );
            }
        }
    }
    out
}
