//! agentSkins.int.test.ts: agents spread across the skins and simply repeat once they run out —
//! more variety is more art, not recoloured copies. (The sprite-sharing half is the client's.)

use pa_sim::layout::layout_serializer::empty_zone_map;
use pa_sim::sprites::registry::SkinTemplate;

mod support;

/// Agents keep spreading across the skins, and simply repeat once they run out.
#[test]
fn agents_keep_spreading_across_the_skins_and_simply_repeat_once_they_run_out() {
    let mut os = support::world_of(empty_zone_map(20, 20));
    os.sprites.set_character_templates(
        (0..3)
            .map(|i| SkinTemplate {
                id: format!("char_{i}"),
                spec: None,
            })
            .collect(),
    );
    let mut skins = Vec::new();
    for i in 0..9 {
        os.add_agent(1000 + i, None, None, true, Some(&format!("agent_{i}")));
        skins.push(os.get_character(1000 + i).expect("created").skin.clone());
    }
    let distinct: std::collections::HashSet<&String> = skins.iter().collect();
    assert_eq!(distinct.len(), 3, "every skin should be in use before any repeats");
    for i in 0..3 {
        let id = format!("char_{i}");
        assert_eq!(skins.iter().filter(|s| **s == id).count(), 3, "{id} is not evenly used");
    }
}
