//! Golden tables generated from the TypeScript original (`native/oracle/pa-ui-menus/gen.sh`).

use pa_ui_menus::HELP_SECTIONS;
use serde_json::Value;

#[test]
fn ui_36_the_help_table_equals_what_render_help_panel_writes() {
    let fx: Value = serde_json::from_str(include_str!("fixtures/ui-menus.json")).unwrap();
    let want = fx["help"].as_array().unwrap();
    assert_eq!(want.len(), HELP_SECTIONS.len(), "section count");
    for (w, (title, rows)) in want.iter().zip(HELP_SECTIONS) {
        assert_eq!(w["title"].as_str().unwrap(), *title);
        let wr = w["rows"].as_array().unwrap();
        assert_eq!(wr.len(), rows.len(), "{title}: row count");
        for (a, (k, v)) in wr.iter().zip(*rows) {
            assert_eq!(a[0].as_str().unwrap(), *k, "{title}");
            assert_eq!(a[1].as_str().unwrap(), *v, "{title}: {k}");
        }
    }
}
