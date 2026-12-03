//! The pure halves against the TypeScript's own output (`tools/gen-fixtures.mts`).

use pa_matrix::text::emoji;
use pa_matrix::text::fmt::{self, FixedOffset, LinkSeg};
use pa_matrix::text::markdown;
use pa_matrix::text::mentions::{self, Candidate, Mention};
use pa_matrix::text::richhtml::{self, Element, Node};
use serde_json::Value;

fn load(name: &str) -> Value {
    let p = format!("{}/tests/fixtures/text/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixture")).expect("json")
}

fn s(v: &Value) -> &str {
    v.as_str().expect("string")
}

fn u16_to_char(text: &str, units: usize) -> Option<usize> {
    let mut u = 0;
    for (i, c) in text.chars().enumerate() {
        if u == units {
            return Some(i);
        }
        u += c.len_utf16();
        if u > units {
            return None;
        }
    }
    (u == units).then(|| text.chars().count())
}

fn char_to_u16(text: &str, chars: usize) -> usize {
    text.chars().take(chars).map(char::len_utf16).sum()
}

fn mention_of(v: &Value) -> Mention {
    Mention {
        user_id: s(&v["userId"]).into(),
        name: s(&v["name"]).into(),
        token: s(&v["token"]).into(),
    }
}

fn candidate(v: &Value) -> Candidate {
    Candidate {
        user_id: s(&v["userId"]).into(),
        name: s(&v["name"]).into(),
        avatar_mxc: None,
    }
}

#[test]
#[ignore = "native/crates/pa-matrix-timeline/tests/fixtures/*.json are committed EMPTY; regenerate them with tools/gen-fixtures.sh (needs jsdom), then run with --ignored"]
fn markdown_matches_typescript() {
    let cases = load("markdown");
    let mut checked = 0;
    let mut hangs = 0;
    for c in cases.as_array().unwrap() {
        let src = s(&c["src"]);
        let mentions: Vec<Mention> = c["mentions"].as_array().unwrap().iter().map(mention_of).collect();
        let got = markdown::to_html(src, &mentions);
        if c["hang"].as_bool().unwrap() {
            // DEV-TL-01: the TypeScript never returns here; the port must (it got this far).
            hangs += 1;
            assert!(got.is_some(), "{src:?}");
            continue;
        }
        let want = c["html"].as_str().map(str::to_owned);
        assert_eq!(got, want, "src {src:?} mentions {mentions:?}");
        checked += 1;
    }
    assert!(checked > 1800 && hangs > 0);
}

#[test]
#[ignore = "native/crates/pa-matrix-timeline/tests/fixtures/*.json are committed EMPTY; regenerate them with tools/gen-fixtures.sh (needs jsdom), then run with --ignored"]
fn markdown_stall_inputs_become_paragraphs() {
    // The TypeScript loops forever on a fence opener with words after the language (DEV-TL-01).
    assert_eq!(
        markdown::to_html("```a b\nx", &[]).as_deref(),
        Some("<p>```a b<br />x</p>")
    );
    assert_eq!(
        markdown::to_html("```a b\nx\n```", &[]).as_deref(),
        Some("<p>```a b<br />x</p><pre><code></code></pre>")
    );
    // A real fence is untouched.
    assert_eq!(
        markdown::to_html("```rs\nlet a = 1;\n```", &[]).as_deref(),
        Some("<pre><code class=\"language-rs\">let a = 1;</code></pre>")
    );
}

#[test]
#[ignore = "native/crates/pa-matrix-timeline/tests/fixtures/*.json are committed EMPTY; regenerate them with tools/gen-fixtures.sh (needs jsdom), then run with --ignored"]
fn mention_queries_match() {
    let d = load("mentions");
    for c in d["query"].as_array().unwrap() {
        let text = s(&c["text"]);
        let caret16 = c["caret"].as_u64().unwrap() as usize;
        let Some(caret) = u16_to_char(text, caret16) else {
            continue;
        };
        let got = mentions::query_at(text, caret);
        match (&c["out"], got) {
            (Value::Null, None) => {}
            (want, Some(g)) => {
                assert_eq!(
                    char_to_u16(text, g.start),
                    want["start"].as_u64().unwrap() as usize,
                    "{text:?} @{caret16}"
                );
                assert_eq!(g.query, s(&want["query"]), "{text:?} @{caret16}");
            }
            (want, None) => panic!("{text:?} @{caret16}: want {want}, got none"),
        }
    }
}

#[test]
#[ignore = "native/crates/pa-matrix-timeline/tests/fixtures/*.json are committed EMPTY; regenerate them with tools/gen-fixtures.sh (needs jsdom), then run with --ignored"]
fn ranking_matches() {
    let d = load("mentions");
    let members: Vec<Candidate> = d["members"].as_array().unwrap().iter().map(candidate).collect();
    let big: Vec<Candidate> = d["big"].as_array().unwrap().iter().map(candidate).collect();
    for c in d["rank"].as_array().unwrap() {
        let roster = if c.get("roster").is_some() { &big } else { &members };
        let recent: Vec<String> = c["recent"].as_array().unwrap().iter().map(|v| s(v).into()).collect();
        let got: Vec<&str> =
            mentions::rank_candidates(roster, s(&c["query"]), &recent, c["limit"].as_u64().unwrap() as usize)
                .iter()
                .map(|m| m.user_id.as_str())
                .collect();
        let want: Vec<&str> = c["out"].as_array().unwrap().iter().map(s).collect();
        assert_eq!(got, want, "query {:?} recent {recent:?}", c["query"]);
    }
}

#[test]
#[ignore = "native/crates/pa-matrix-timeline/tests/fixtures/*.json are committed EMPTY; regenerate them with tools/gen-fixtures.sh (needs jsdom), then run with --ignored"]
fn finding_mentions_matches() {
    let d = load("mentions");
    let members: Vec<Candidate> = d["members"].as_array().unwrap().iter().map(candidate).collect();
    for c in d["find"].as_array().unwrap() {
        let got = mentions::find_mentions(s(&c["body"]), &members);
        let want: Vec<Mention> = c["out"].as_array().unwrap().iter().map(mention_of).collect();
        assert_eq!(got, want, "body {:?}", c["body"]);
    }
}

#[test]
#[ignore = "native/crates/pa-matrix-timeline/tests/fixtures/*.json are committed EMPTY; regenerate them with tools/gen-fixtures.sh (needs jsdom), then run with --ignored"]
fn token_matching_matches() {
    let d = load("mentions");
    for c in d["tokens"].as_array().unwrap() {
        let tokens: Vec<&str> = c["tokens"].as_array().unwrap().iter().map(s).collect();
        let text = s(&c["text"]);
        let m = mentions::token_matcher(&tokens);
        match (&c["matches"], m) {
            (Value::Null, None) => {}
            (want, Some(m)) => {
                let got: Vec<(usize, String)> = m
                    .find_all(text)
                    .into_iter()
                    .map(|(at, t)| (text[..at].encode_utf16().count(), t.to_owned()))
                    .collect();
                let want: Vec<(usize, String)> = want
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| (p[0].as_u64().unwrap() as usize, s(&p[1]).to_owned()))
                    .collect();
                assert_eq!(got, want, "{tokens:?} on {text:?}");
            }
            (want, None) => panic!("{want}"),
        }
    }
}

#[test]
#[ignore = "native/crates/pa-matrix-timeline/tests/fixtures/*.json are committed EMPTY; regenerate them with tools/gen-fixtures.sh (needs jsdom), then run with --ignored"]
fn permalinks_hrefs_and_texts_match() {
    let d = load("mentions");
    for c in d["permalink"].as_array().unwrap() {
        let got = mentions::user_id_from_permalink(s(&c["href"]));
        assert_eq!(got.as_deref(), c["out"].as_str(), "{:?}", c["href"]);
    }
    for c in d["href"].as_array().unwrap() {
        assert_eq!(mentions::mention_href(s(&c["id"])), s(&c["out"]));
    }
    for c in d["text"].as_array().unwrap() {
        let cand = Candidate {
            user_id: s(&c["userId"]).into(),
            name: s(&c["name"]).into(),
            avatar_mxc: None,
        };
        assert_eq!(mentions::mention_text(&cand), s(&c["out"]));
    }
}

fn tree_of(v: &Value) -> Vec<Node> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|n| {
            if s(&n["t"]) == "text" {
                Node::Text(s(&n["v"]).into())
            } else {
                let a = &n["attrs"];
                Node::Element(Element {
                    tag: s(&n["tag"]).into(),
                    href: a.get("href").map(|v| s(v).into()),
                    class: a.get("class").map(|v| s(v).into()),
                    start: a.get("start").map(|v| s(v).parse().unwrap()),
                    children: tree_of(&n["kids"]),
                })
            }
        })
        .collect()
}

/// Adjacent text nodes are one run (the DOM keeps them separate, a reader cannot tell).
fn merge(nodes: Vec<Node>) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::new();
    for n in nodes {
        match n {
            Node::Text(t) => match out.last_mut() {
                Some(Node::Text(p)) => p.push_str(&t),
                _ => out.push(Node::Text(t)),
            },
            Node::Element(mut e) => {
                e.children = merge(e.children);
                out.push(Node::Element(e));
            }
        }
    }
    out
}

#[test]
#[ignore = "native/crates/pa-matrix-timeline/tests/fixtures/*.json are committed EMPTY; regenerate them with tools/gen-fixtures.sh (needs jsdom), then run with --ignored"]
fn rich_html_tree_matches_typescript() {
    let d = load("richhtml");
    let mut kept = 0;
    for c in d["cases"].as_array().unwrap() {
        let html = s(&c["html"]);
        let got = richhtml::sanitize(html);
        match (&c["out"], got) {
            (Value::Null, None) => {}
            (want, Some(g)) => {
                assert_eq!(merge(g.nodes), merge(tree_of(&want["nodes"])), "html {html:.200?}");
                assert_eq!(g.truncated, want["truncated"].as_bool().unwrap(), "html {html:.200?}");
                kept += 1;
            }
            (want, None) => panic!("html {html:.200?}: want {want:.300}, got none"),
        }
    }
    assert!(kept > 900);
    for c in d["has"].as_array().unwrap() {
        let content: Value = c["content"].clone();
        assert_eq!(
            richhtml::has_formatted_body(&content),
            c["out"].as_bool().unwrap(),
            "{content}"
        );
    }
}

#[test]
#[ignore = "native/crates/pa-matrix-timeline/tests/fixtures/*.json are committed EMPTY; regenerate them with tools/gen-fixtures.sh (needs jsdom), then run with --ignored"]
fn relative_and_day_labels_match() {
    let d = load("fmt");
    for c in d["relative"].as_array().unwrap() {
        let clock = FixedOffset(c["tz"].as_i64().unwrap() as i32);
        let got = fmt::fmt_relative(c["ts"].as_i64().unwrap(), c["now"].as_i64().unwrap(), &clock);
        assert_eq!(got, s(&c["out"]), "{c}");
    }
    for c in d["day"].as_array().unwrap() {
        let clock = FixedOffset(c["tz"].as_i64().unwrap() as i32);
        let got = fmt::day_label(c["ts"].as_i64().unwrap(), c["now"].as_i64().unwrap(), &clock);
        assert_eq!(got, s(&c["out"]), "{c}");
    }
}

#[test]
#[ignore = "native/crates/pa-matrix-timeline/tests/fixtures/*.json are committed EMPTY; regenerate them with tools/gen-fixtures.sh (needs jsdom), then run with --ignored"]
fn bytes_files_links_reactions_match() {
    let d = load("fmt");
    for c in d["bytes"].as_array().unwrap() {
        let n = match s(&c["kind"]) {
            "nan" => f64::NAN,
            "inf" => f64::INFINITY,
            "-inf" => f64::NEG_INFINITY,
            _ => c["n"].as_f64().unwrap(),
        };
        assert_eq!(fmt::fmt_bytes(n), s(&c["out"]), "{c}");
    }
    for c in d["describe"].as_array().unwrap() {
        let f = pa_matrix::model::attach::FileContent {
            msgtype: s(&c["msgtype"]).into(),
            body: "f".into(),
            mimetype: s(&c["mimetype"]).into(),
            size: c["size"].as_f64().unwrap(),
            url: Some("mxc://s/f".into()),
            file: None,
        };
        assert_eq!(fmt::describe_file(&f), s(&c["out"]), "{c}");
    }
    for c in d["linkify"].as_array().unwrap() {
        let mut html = String::new();
        for seg in fmt::linkify(s(&c["text"])) {
            match seg {
                LinkSeg::Text(t) => html.push_str(&fmt::esc(&t)),
                LinkSeg::Link(u) => {
                    let e = fmt::esc(&u);
                    html.push_str(&format!(
                        "<a class=\"mx-link\" href=\"{e}\" target=\"_blank\" rel=\"noopener noreferrer nofollow\">{e}</a>"
                    ));
                }
            }
        }
        assert_eq!(html, s(&c["out"]), "{c}");
    }
    for c in d["reaction"].as_array().unwrap() {
        assert_eq!(fmt::reaction_label(s(&c["key"])), s(&c["out"]));
    }
}

#[test]
#[ignore = "native/crates/pa-matrix-timeline/tests/fixtures/*.json are committed EMPTY; regenerate them with tools/gen-fixtures.sh (needs jsdom), then run with --ignored"]
fn emoji_table_and_search_match() {
    let d = load("emoji");
    // The 422-entry table, verbatim and in order.
    let table = d["table"].as_array().unwrap();
    let cats = emoji::categories();
    assert_eq!(cats.len(), table.len());
    let mut total = 0;
    for (c, t) in cats.iter().zip(table) {
        assert_eq!(c.label, s(&t["label"]));
        let entries = t["entries"].as_array().unwrap();
        assert_eq!(c.entries.len(), entries.len(), "{}", c.label);
        for (e, w) in c.entries.iter().zip(entries) {
            assert_eq!(e.0, s(&w[0]));
            assert_eq!(e.1, s(&w[1]));
        }
        total += c.entries.len();
    }
    assert_eq!(total, 422);
    for c in d["search"].as_array().unwrap() {
        let raw = s(&c["raw"]);
        if fmt_trim(raw).is_empty() {
            continue;
        }
        let want_hits: Vec<(String, String)> = c["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| (s(&h[0]).into(), s(&h[1]).into()))
            .collect();
        match emoji::body(raw, &[]) {
            emoji::Body::Sections(secs) => {
                assert_eq!(secs.len(), 1);
                assert_eq!(secs[0].label, "Results");
                assert_eq!(secs[0].entries, want_hits, "{raw:?}");
            }
            emoji::Body::Nothing(line) => {
                assert!(want_hits.is_empty(), "{raw:?}");
                assert_eq!(line, s(&c["none"]), "{raw:?}");
            }
        }
        assert_eq!(emoji::looks_like_emoji(fmt_trim(raw)), c["looks"].as_bool().unwrap());
    }
    for c in d["looks"].as_array().unwrap() {
        assert_eq!(emoji::looks_like_emoji(s(&c["q"])), c["out"].as_bool().unwrap());
    }
}

fn fmt_trim(s: &str) -> &str {
    pa_matrix::text::js::trim(s)
}

#[test]
#[ignore = "native/crates/pa-matrix-timeline/tests/fixtures/*.json are committed EMPTY; regenerate them with tools/gen-fixtures.sh (needs jsdom), then run with --ignored"]
fn message_actions_match() {
    use pa_matrix::model::{DecryptError, EventVm, RowKind, SendState};
    use pa_matrix::text::actions::message_actions;
    let d = load("fmt");
    let mut n = 0;
    for c in d["actions"].as_array().unwrap() {
        let msgtype = c["msgtype"].as_str();
        let mut content = serde_json::json!({ "body": s(&c["body"]) });
        if let Some(t) = msgtype {
            content["msgtype"] = t.into();
        }
        if c["url"].as_bool().unwrap() {
            content["url"] = "mxc://s/i".into();
        }
        let decrypting = c["decrypting"].as_bool().unwrap();
        let failed = c["decryptErr"].as_bool().unwrap();
        let kind = if decrypting || failed {
            RowKind::Encrypted {
                decrypting,
                error: (!decrypting).then(|| DecryptError {
                    code: "c".into(),
                    text: "t".into(),
                    action: None,
                }),
            }
        } else {
            RowKind::Message {
                msgtype: msgtype.unwrap_or("m.text").into(),
                body: s(&c["body"]).into(),
                formatted: None,
                image: pa_matrix::model::attach::image_content_of(&content).map(Box::new),
                file: None,
                content,
            }
        };
        let ev = EventVm {
            event_id: c["hasId"].as_bool().unwrap().then(|| "$e".to_owned()),
            txn_id: None,
            sender: "@a:b".into(),
            sender_name: "a".into(),
            ts: 0,
            echo: match c["echo"].as_str() {
                None => SendState::Sent,
                Some("pending") => SendState::Sending,
                Some(_) => SendState::Failed("x".into()),
            },
            redacted: c["redacted"].as_bool().unwrap(),
            edited: false,
            in_thread: c["inThread"].as_bool() == Some(true),
            kind,
            reactions: vec![],
            reply: None,
            thread: None,
            can_edit: c["canEdit"].as_bool().unwrap(),
            can_redact: !c["canEdit"].as_bool().unwrap(),
        };
        let a = message_actions(&ev);
        let w = &c["out"];
        let got = [
            a.react,
            a.copy,
            a.copy_image,
            a.reply,
            a.thread,
            a.edit,
            a.remove,
            a.any,
        ];
        let want =
            ["react", "copy", "copyImage", "reply", "thread", "edit", "remove", "any"].map(|k| w[k].as_bool().unwrap());
        assert_eq!(got, want, "{c}");
        n += 1;
    }
    assert!(n > 1000);
}
