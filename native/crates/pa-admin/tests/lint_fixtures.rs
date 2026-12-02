//! EDITORS-19: the quotes lint against `checkQuotes` of the TypeScript, 458 recorded texts
//! (`native/oracle/pa-admin/gen.sh`): the count, and every rejected line with its number, text and
//! reason, exactly.

use pa_admin::{check_quotes, lint_quotes};
use serde_json::Value;

fn fixture() -> Value {
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/admin_lint.json"
    );
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixture")).expect("json")
}

#[test]
fn editors_19_lint_matches_the_typescript_on_every_row() {
    let f = fixture();
    let max = f["maxLen"].as_u64().unwrap() as usize;
    let rows = f["rows"].as_array().unwrap();
    assert!(rows.len() > 400);
    let mut with_rejects = 0;
    for (i, row) in rows.iter().enumerate() {
        let text = row["text"].as_str().unwrap();
        let got = check_quotes(text, max);
        assert_eq!(
            got.count as u64,
            row["count"].as_u64().unwrap(),
            "row {i}: count of {text:?}"
        );
        let want = row["rejected"].as_array().unwrap();
        assert_eq!(
            got.rejected.len(),
            want.len(),
            "row {i}: rejected of {text:?}"
        );
        for (g, w) in got.rejected.iter().zip(want) {
            assert_eq!(
                g.line as u64,
                w["line"].as_u64().unwrap(),
                "row {i} line of {text:?}"
            );
            assert_eq!(
                g.text,
                w["text"].as_str().unwrap(),
                "row {i} text of {text:?}"
            );
            assert_eq!(g.why, w["why"].as_str().unwrap(), "row {i} why of {text:?}");
        }
        if !want.is_empty() {
            with_rejects += 1;
        }
    }
    assert!(with_rejects > 100, "the fixture must exercise rejections");
}

#[test]
fn editors_19_trim_set_edge_cases() {
    // U+0085 is not trimmed and is a control character; U+FEFF and U+00A0 are trimmed.
    let r = check_quotes("\u{85}", 120);
    assert_eq!(r.rejected.len(), 1);
    assert_eq!(r.rejected[0].why, "contains a control character");
    assert_eq!(check_quotes("\u{feff}\u{a0}ok\u{3000}", 120).count, 1);
}

#[test]
fn editors_19_only_the_first_failing_test_and_only_accepted_lines_enter_the_table() {
    let long = "x".repeat(121);
    let r = check_quotes(&format!("{long}\n{long}\nfine\nfine\n#c\nfine"), 120);
    assert_eq!(r.count, 1);
    let whys: Vec<_> = r
        .rejected
        .iter()
        .map(|x| (x.line, x.why.as_str()))
        .collect();
    assert_eq!(
        whys,
        vec![
            (1, "121 characters, at most 120"),
            (2, "121 characters, at most 120"),
            (4, "the same quote as line 3"),
            (6, "the same quote as line 3"),
        ]
    );
}

#[test]
fn editors_19_length_counts_utf16_units() {
    // 60 astral characters are 120 units: accepted; one more unit is not.
    let ok = "\u{1F600}".repeat(60);
    assert!(check_quotes(&ok, 120).rejected.is_empty());
    assert_eq!(check_quotes(&format!("{ok}a"), 120).rejected.len(), 1);
}

#[test]
fn editors_19_problem_display_cuts_at_sixty() {
    let issues = lint_quotes(&"y".repeat(130));
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].line, 1);
    assert_eq!(
        issues[0].message,
        format!("130 characters, at most 120 — {}…", "y".repeat(60))
    );
}
