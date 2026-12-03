//! Tick cost on uponu (AGENTS.md measured ~0.06 ms per tick for the TypeScript). Ignored by
//! default; run with `cargo test -p pa-sim --release --test perf -- --ignored --nocapture`.

mod common;

use std::time::Instant;

use common::{catalog, layout};
use pa_sim::OfficeState;
use pa_sim::sprites::registry::{PetTemplate, SkinTemplate};

#[test]
#[ignore]
fn tick_cost_on_uponu() {
    let mut os = OfficeState::new(Some(layout("uponu")), catalog(), 7);
    os.sprites.set_character_templates(
        (0..7)
            .map(|i| SkinTemplate {
                id: format!("char_{i}"),
                spec: None,
            })
            .collect(),
    );
    let cfg = serde_json::json!({ "active": true, "minSec": 5, "maxSec": 10, "maxConcurrent": 2 });
    let pet = || PetTemplate {
        columns: Some(6),
        pet_config: Some(cfg.clone()),
        ..PetTemplate::default()
    };
    os.sprites
        .set_pet_templates(vec![pet(), pet()], vec![pet(), pet()], vec![pet(), pet()]);
    os.use_pet_brain();
    for a in 1..=20 {
        os.add_agent(a, None, None, true, Some("owner"));
        if a % 3 == 0 {
            os.set_agent_active(a, false);
        }
    }
    for p in 0..5 {
        os.add_player(None, Some(&format!("p{p}")), None, Some(&format!("p{p}")));
    }
    // Warm up until the pets have spawned.
    for t in 0..1200 {
        os.update(0.05, t as f64 * 50.0);
    }
    let mut best = f64::MAX;
    for round in 0..10 {
        let start = Instant::now();
        for t in 0..400 {
            os.update(0.05, (1200 + round * 400 + t) as f64 * 50.0);
        }
        best = best.min(start.elapsed().as_secs_f64() * 1000.0 / 400.0);
    }
    println!(
        "uponu: {} characters, {} pets — best {best:.4} ms per tick",
        os.characters.len(),
        os.pets.len()
    );
}
