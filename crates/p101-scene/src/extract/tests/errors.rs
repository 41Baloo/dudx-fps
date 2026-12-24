use super::*;
use crate::extract::scene::{SceneTree, Units};

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn recovers_from_too_large_worlds() {
    let (mut fixture, game, small_world) = Fixture::new();
    fixture.add_mesh(small_world);
    let wide_world = game.node("NiNode");
    game.add_nodes(wide_world, "NiBillboardNode", Units::MAX_UNITS + 1);
    let deep_world = (0..=SceneTree::MAX_DEPTH).fold(game.node("NiNode"), |child, _| {
        let parent = game.node("NiNode");
        game.attach(parent, child);
        parent
    });
    let too_large_worlds = [
        (wide_world, ExtractError::TooManyUnits),
        (deep_world, ExtractError::TreeTooDeep),
    ];
    for (world, error) in too_large_worlds {
        game.root.set(world);
        for _ in 0..2 {
            assert_eq!(fixture.run_until_error(), error);
        }
        game.root.set(small_world);
        TestClock::advance(Extractor::SNAPSHOT_PAUSE * 9 / 10);
        fixture.run_frames(20);
        assert!(!fixture.extractor.has_snapshot(), "no pause after {error}");
        TestClock::advance(Extractor::SNAPSHOT_PAUSE);
        fixture.run_until(|fixture| fixture.extractor.has_snapshot());
        fixture.run_until_synced();
    }
    assert_eq!(fixture.extractor.lost_snapshots, 4);
}
