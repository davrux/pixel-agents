//! The flattening of a sanitised body into pa-text blocks and spans.

use pa_matrix_timeline::richhtml::{self, Block};

fn text(html: &str) -> String {
    richhtml::render(html).expect("renders").text()
}

#[test]
fn paragraphs_and_breaks() {
    assert_eq!(text("<p>a</p><p>b</p>"), "a\nb");
    assert_eq!(text("a<br>b<br/>c"), "a\nb\nc");
    assert_eq!(text("<div>x</div>tail"), "x\ntail");
}

#[test]
fn whitespace_collapses_like_css() {
    assert_eq!(text("<p>a   b\n c</p>"), "a b c");
    assert_eq!(text("<p>  lead</p>\n<p>trail  </p>\n"), "lead\ntrail");
    assert_eq!(text("<b>a </b>b"), "a b");
    assert_eq!(text("a<b> b</b>"), "a b");
}

#[test]
fn lists_are_marked() {
    assert_eq!(
        text("<ul><li>one</li><li>two</li></ul>"),
        "\u{2022} one\n\u{2022} two"
    );
    assert_eq!(
        text("<ol start=\"3\"><li>x</li><li>y</li></ol>"),
        "3. x\n4. y"
    );
    assert_eq!(
        text("<ul><li>a<ul><li>b</li></ul></li><li>c</li></ul>"),
        "\u{2022} a\n  \u{2022} b\n\u{2022} c"
    );
    assert_eq!(text("<ul><li></li></ul>"), "\u{2022} ");
}

#[test]
fn quotes_are_prefixed() {
    assert_eq!(
        text("<blockquote>q1<br>q2</blockquote>after"),
        "> q1\n> q2\nafter"
    );
}

#[test]
fn styles_and_links_land_on_spans() {
    let t = richhtml::to_spans(
        "<b>b</b><i>i</i><s>s</s><code>c</code><a href=\"https://e.org\">l</a><a href=\"https://matrix.to/#/@ann:x.org\">Ann</a>",
    );
    let by = |s: &str| {
        t.spans
            .iter()
            .find(|x| x.text == s)
            .unwrap_or_else(|| panic!("{s} in {t:?}"))
            .style
            .clone()
    };
    assert!(by("b").bold && !by("b").italic);
    assert!(by("i").italic);
    assert!(by("s").strike);
    assert!(by("c").code);
    assert_eq!(
        by("l").link.as_deref(),
        Some("https://e.org/"),
        "serialised like URL.toString()"
    );
    assert!(by("l").mention.is_none());
    assert_eq!(by("Ann").mention.as_deref(), Some("@ann:x.org"));
}

#[test]
fn code_blocks_are_their_own_block_with_the_language() {
    let r = richhtml::render(
        "<p>before</p><pre><code class=\"language-rs\">fn x() {}\n</code></pre><p>after</p>",
    )
    .unwrap();
    assert_eq!(r.blocks.len(), 3);
    assert!(matches!(&r.blocks[0], Block::Text(t) if t.text() == "before"));
    assert_eq!(
        r.blocks[1],
        Block::Code {
            text: "fn x() {}\n".into(),
            lang: Some("language-rs".into())
        }
    );
    assert!(matches!(&r.blocks[2], Block::Text(t) if t.text() == "after"));
    // The flat form joins the blocks with newlines and draws the code as a code span.
    let t = richhtml::to_spans("<pre><code>a\nb\n</code></pre>");
    assert_eq!(t.text(), "a\nb");
    assert!(t.spans[0].style.code);
}

#[test]
fn urls_in_text_are_linked_but_not_in_code() {
    let t = richhtml::to_spans("see https://e.org/x. and <code>https://e.org/y</code>");
    let linked: Vec<&str> = t
        .spans
        .iter()
        .filter_map(|s| s.style.link.as_deref())
        .collect();
    assert_eq!(linked, ["https://e.org/x"]);
}

#[test]
fn headings_are_bold_and_tables_are_columns() {
    let t = richhtml::to_spans("<h1>Title</h1>");
    assert!(t.spans[0].style.bold);
    assert_eq!(
        text("<table><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>"),
        "a  b\nc  d"
    );
}

#[test]
fn nothing_renderable_is_nothing() {
    assert!(richhtml::render("").is_none());
    assert!(richhtml::render("<script>x</script>").is_none());
    assert!(richhtml::to_spans("<script>x</script>").spans.is_empty());
    // Whitespace-only markup shows nothing and the caller falls back to the plain body (DEV-TL-02).
    assert!(richhtml::render("<p> </p>").is_none());
}

#[test]
fn a_hostile_body_stays_inert() {
    let t = richhtml::to_spans(
        "<img src=x onerror=alert(1)><a href=\"javascript:alert(1)\">click</a><iframe src=\"http://e\"></iframe><style>*{display:none}</style>ok",
    );
    assert_eq!(t.text(), "[image]clickok");
    assert!(t.spans.iter().all(|s| s.style.link.is_none()));
}
