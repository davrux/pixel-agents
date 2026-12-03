//! tvScreen.int.test.ts (pure parts): the shared geometry and the action a map carries. (Tickets,
//! uploads and the store are the server's.)

mod support;

use std::collections::HashMap;

use pa_sim::layout::furniture_catalog::action_from_props;
use pa_sim::tv_screen::*;
use pa_world::layout::{Action, TvScreenRect};
use serde_json::{Value, json};

/// The shared geometry: delays, grid and the glass rect.
#[test]
fn the_shared_geometry_delays_grid_and_the_glass_rect() {
    assert_eq!(tv_frame_delay(0.0), 100);
    assert_eq!(tv_frame_delay(10.0), 100);
    assert_eq!(tv_frame_delay(40.0), 40);
    assert_eq!(tv_frame_delay(1e9), 10_000);
    assert_eq!(tv_frame_delay(f64::NAN), 100);
    assert_eq!(
        tv_grid(128, 96, 48),
        (16, 3, 2048, 288),
        "wraps at the sheet width, row-major"
    );
    assert_eq!(tv_grid(40, 30, 1), (1, 1, 40, 30));
    assert_eq!(
        parse_tv_screen_rect("5,14,38,25"),
        Some(TvScreenRect {
            x: 5.0,
            y: 14.0,
            w: 38.0,
            h: 25.0
        })
    );
    for bad in ["", "1,2,3", "1,2,0,4", "-1,2,3,4", "1.5,2,3,4", "a,b,c,d"] {
        assert_eq!(parse_tv_screen_rect(bad), None, "{bad:?}");
    }
    let glass = TvScreenRect {
        x: 5.0,
        y: 14.0,
        w: 38.0,
        h: 25.0,
    };
    assert_eq!(
        tv_screen_world_rect((100.0, 50.0), 96.0, 96.0, 48.0, 48.0, Some(&glass)),
        (110.0, 78.0, 76.0, 50.0)
    );
    assert_eq!(
        tv_screen_world_rect((0.0, 0.0), 48.0, 48.0, 48.0, 48.0, None),
        (0.0, 0.0, 48.0, 48.0)
    );
    assert!(is_tv_screen_key(&tv_screen_key(12, 7)));
    assert!(!is_tv_screen_key("12,7,1") && !is_tv_screen_key("12345,1") && !is_tv_screen_key("a,1"));
}

/// The map carries the action and its rect.
#[test]
fn the_map_carries_the_action_and_its_rect() {
    let kind = json!("tvScreen");
    let screen = json!("5,14,38,25");
    let empty = json!("");
    let props: HashMap<&str, &Value> = HashMap::from([("actionKind", &kind), ("actionScreen", &screen)]);
    assert_eq!(
        action_from_props(&props, "action"),
        Some(Action::TvScreen {
            screen: Some(TvScreenRect {
                x: 5.0,
                y: 14.0,
                w: 38.0,
                h: 25.0
            })
        })
    );
    let props: HashMap<&str, &Value> = HashMap::from([("actionKind", &kind), ("actionScreen", &empty)]);
    assert_eq!(
        action_from_props(&props, "action"),
        Some(Action::TvScreen { screen: None })
    );
}

/// The bundled CRT television is a television out of the box, its glass inside the art.
#[test]
fn the_bundled_crt_television_is_a_television_out_of_the_box() {
    let cat = support::catalog();
    let tv = cat.get("CRT_TV").expect("CRT_TV is in furniture-electronics");
    let Some(Action::TvScreen { screen: Some(s) }) = &tv.action else {
        panic!("{:?}", tv.action)
    };
    assert!(
        s.x + s.w <= tv.width && s.y + s.h <= tv.height,
        "the glass is inside the art"
    );
}
