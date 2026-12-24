use super::*;
use crate::{extract::scene::Units, world_split::UpdatePart};
use p101_engine::abi::CameraFrustum;

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn game_draws_shown_units_in_view() {
    /// The radius of a bound that is a point. The game draws a unit with such a bound, but does not enter a
    /// plain node that has one.
    const NO_RADIUS: f32 = 0.;
    let (mut fixture, game, root) = Fixture::new();
    let bound = &game.engine.node.world_bound;
    let room = game.add_node(root, "NiNode");
    let sign = game.add_node(room, "NiBillboardNode");
    game.add_node(sign, "NiMesh");
    let switch = game.add_node(room, "NiSwitchNode");
    game.add_node(switch, "NiMesh");
    let chair = game.add_node(room, "NiMesh");
    game.add_node(root, "NiPointLight");
    let [behind, beyond] = [(); 2].map(|()| game.add_node(root, "NiMesh"));
    let point = game.add_node(root, "NiPSParticleSystem");
    let group = game.add_node(root, "NiNode");
    game.add_node(group, "NiMesh");
    game.move_camera(Vec3::new(3., -8., 5.));
    let camera = game.local_matrix(game.camera.get().cast());
    let distances = [
        (behind, -50.),
        (beyond, 9500.),
        (switch, 50.),
        (point, 50.),
        (group, 50.),
    ];
    for (node, distance) in distances {
        let center = camera.transform_point3(distance * Vec3::X);
        bound.set(node, center.extend(NO_RADIUS).to_array());
    }
    fixture.run_until_synced();
    assert_eq!(fixture.next_game_subtrees(), [sign, switch, chair, point]);

    fixture.run_frame();
    game.set_hidden(chair, true);
    let split = fixture.split().unwrap();
    assert_eq!(split.game_subtrees, [sign, switch, point]);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn split_says_why_the_game_draws() {
    let (mut fixture, game, mesh) = Fixture::with_mesh();
    fixture.next_split();
    assert_eq!(fixture.split().unwrap_err(), WorldFallback::AlreadySplit);

    TestClock::set_step(TestClock::LATE);
    fixture.run_frame();
    let late = WorldFallback::OutOfTime(UpdatePart::Edits);
    assert_eq!(fixture.split().unwrap_err(), late);
    TestClock::set_step(TestClock::NORMAL);

    game.set_time(f64::NAN);
    fixture.update().unwrap();
    assert_eq!(fixture.split().unwrap_err(), WorldFallback::InvalidTime);
    game.set_time(1.);

    let (camera, node) = (game.camera.get(), game.camera.get().cast());
    let (frustums, worlds) = (&game.engine.camera.frustum, &game.engine.node.world);
    let (frustum, world) = (frustums.get(camera), worlds.get(node));
    let far = frustum.near;
    let without_depth = CameraFrustum { far, ..frustum };
    let right_half = CameraFrustum {
        left: 0.,
        ..frustum
    };
    let rotation = [1., 0., 0., 0., 1., 0., 0., 0., 0.];
    let without_right_axis = Transform { rotation, ..world };
    for (bad_frustum, bad_world) in [(without_depth, world), (right_half, without_right_axis)] {
        frustums.set(camera, bad_frustum);
        worlds.set(node, bad_world);
        fixture.update().unwrap();
        assert_eq!(fixture.split().unwrap_err(), WorldFallback::NoVolume);
    }
    frustums.set(camera, frustum);
    worlds.set(node, world);
    assert_eq!(fixture.next_game_subtrees(), [mesh.node]);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn many_returned_units_take_two_frames() {
    const SIGNS: usize = Units::MAX_SORTED_PER_FRAME + 10;
    let (mut fixture, game, root) = Fixture::new();
    let signs = game.add_nodes(root, "NiBillboardNode", SIGNS);
    fixture.run_until_synced();
    let frame = fixture.next_split().frame;
    fixture.change_owner(frame, &signs, OwnershipChange::UnitVerified);
    assert_eq!(fixture.next_split().ours.len(), SIGNS);
    fixture.run_frame();
    fixture.loop_id += 1;
    let reason = fixture.split().unwrap_err();
    assert_eq!(reason, WorldFallback::TooManyNewUnits);
    assert!(fixture.next_game_subtrees() == signs);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn new_nodes_keep_the_scene_order() {
    /// In each of the three rooms. The first update leaves more of them unread than a split allows, the
    /// second does not.
    const NEW_NODES: usize = 750;
    let (mut fixture, game, root) = Fixture::new();
    let rooms = [(); 3].map(|()| game.add_node(root, "NiNode"));
    for room in rooms {
        fixture.add_mesh(room);
    }
    let last_mesh = fixture.add_mesh(root).node;
    fixture.run_until_synced();
    for room in rooms.into_iter().rev() {
        game.add_nodes(room, "NiMesh", NEW_NODES);
    }
    let nodes = rooms.into_iter().flat_map(|room| game.children_of(room));
    let nodes: Vec<_> = nodes.chain([last_mesh]).collect();

    fixture.run_frame();
    let too_many = WorldFallback::TooManyUnreadNodes;
    assert_eq!(fixture.split().unwrap_err(), too_many);
    for _ in 0..100 {
        assert!(fixture.next_game_subtrees() == nodes);
    }
    assert!(nodes.iter().all(|node| fixture.id(*node).is_some()));
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn late_updates_remove_the_old_world() {
    let (mut fixture, game, root) = Fixture::new();
    game.add_nodes(root, "NiNode", 20);
    fixture.run_until_synced();
    let node_count = fixture.extractor.scene.tree.len();
    let new_root = game.node("NiNode");
    fixture.add_mesh(new_root);
    game.root.set(new_root);
    TestClock::set_step(TestClock::LATE);
    fixture.run_frames(2 * node_count);
    assert_eq!(fixture.extractor.scene.tree.len(), 0);
    fixture.run_until_synced();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn billboard_needs_comparisons_of_all_shown_parts() {
    let (mut fixture, game, root) = Fixture::new();
    let billboard = game.add_node(root, "NiBillboardNode");
    fixture.add_mesh(billboard);
    fixture.run_until_synced();
    TestClock::set_step(TestClock::NO_BACKGROUND);
    let part = fixture.add_mesh(billboard).node;
    let frame = fixture.next_split().frame;
    assert_eq!(fixture.id(part), None, "the part must not be read yet");
    fixture.verify(frame, billboard);
    assert!(!fixture.is_ours(billboard));

    game.set_hidden(part, true);
    fixture.run_until_synced();
    fixture.give_to_us(billboard);
    assert_eq!(fixture.next_game_subtrees(), []);
    game.set_hidden(part, false);
    assert_eq!(fixture.next_game_subtrees(), [billboard]);

    let mode = &game.engine.node.billboard_mode;
    let set_mode = || mode.set(billboard, TestGame::UNKNOWN_BILLBOARD_MODE);
    fixture.check_return(billboard, set_mode);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn returned_unit_needs_a_new_comparison() {
    let (mut fixture, game, mesh) = Fixture::with_mesh();
    let old_frame = fixture.give_to_us(mesh.node);
    fixture.change_owner(old_frame, &[game.root.get()], OwnershipChange::Returned);
    let split = fixture.next_split();
    assert_eq!(split.game_subtrees, [mesh.node]);

    let frame = split.frame;
    let mut other_frames = [old_frame, frame, frame];
    other_frames[1].epoch.number += 1;
    other_frames[2].loop_id += 1;
    for other_frame in other_frames {
        fixture.verify(other_frame, mesh.node);
        assert!(!fixture.is_ours(mesh.node), "{other_frame:?}");
    }
    fixture.verify(frame, mesh.node);
    assert!(fixture.is_ours(mesh.node));
    fixture.change_owner(frame, &[mesh.node], OwnershipChange::Returned);
    assert!(!fixture.is_ours(mesh.node));
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn late_return_leaves_newer_comparisons_valid() {
    let (mut fixture, _, mesh) = Fixture::with_mesh();
    let returned = fixture.next_split().frame;
    let compared = fixture.next_split().frame;
    fixture.run_frame();
    fixture.change_owner(returned, &[mesh.node], OwnershipChange::Returned);
    fixture.verify(returned, mesh.node);
    assert!(!fixture.is_ours(mesh.node));
    fixture.verify(compared, mesh.node);
    assert!(fixture.is_ours(mesh.node));
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn slow_update_sends_new_material() {
    let (mut fixture, game, root) = Fixture::new();
    let figures = [(); 12].map(|()| fixture.add_figure(root, game.mesh()));
    let mesh = figures[0].mesh;
    fixture.run_until_synced();
    fixture.give_to_us(mesh.node);
    TestClock::set_step(TestClock::LITTLE_BACKGROUND);
    let material = TestGame::material([0.1, 0.2, 0.3], 0.5);
    (mesh.properties).edit(|properties| properties.material = material);
    fixture.check_next_frame();
    assert!(fixture.is_ours(mesh.node));
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn mesh_in_another_state_returns_to_game() {
    let (mut fixture, game, figure) = Fixture::with_figure();
    let TestFigure { object, mesh, .. } = figure;
    let same_shader = TestGame::copy(mesh.shader);
    let fade_to = |alpha| game.engine.body.fade_alpha.set(object.body, alpha);
    let replace_texture = || TestGame::replace_device_texture(mesh.texture());
    let replace_shader = || (mesh.instance).edit(|instance| instance.shader = same_shader);
    let remove_object = || game.set_objects(&[]);
    let invalid_fade = Some(FigureFallback::InvalidFade);
    let changes: [(&str, &dyn Fn(), _); 5] = [
        ("texture", &replace_texture, None),
        ("shader", &replace_shader, None),
        ("fade", &|| fade_to(0.5), None),
        ("fade to NaN", &|| fade_to(f32::NAN), invalid_fade),
        ("gone", &remove_object, Some(FigureFallback::ObjectGone)),
    ];
    for (name, change, fallback) in changes {
        println!("{name}");
        let frame = fixture.check_return(mesh.node, change);
        let fallbacks = fallback.map(Fallback::Figure);
        assert_eq!(fixture.fallbacks(), Vec::from_iter(fallbacks));
        if fallback.is_some() {
            fixture.verify(frame, mesh.node);
            assert!(
                !fixture.is_ours(mesh.node),
                "a unit that only the game can draw must not become ours"
            );
        }
        fade_to(1.);
        game.set_objects(&[object.address]);
        fixture.run_until_synced();
    }
}
