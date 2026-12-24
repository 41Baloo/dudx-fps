use super::*;
use crate::{extract::clock::Budget, world_split::UpdatePart};

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn follows_node_that_begins_to_blink() {
    let (mut fixture, game, mesh) = Fixture::with_mesh();
    fixture.run_frames(Fixture::IDLE_FRAMES);
    game.set_hidden(mesh.node, true);
    fixture.run_until(|fixture| !fixture.is_planned(&mesh));
    game.set_hidden(mesh.node, false);
    fixture.check_next_frame();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn follows_hidden_node_with_controller() {
    let (mut fixture, game, root) = Fixture::new();
    let parent = game.add_node(root, "NiNode");
    game.set_hidden(parent, true);
    let mesh = fixture.add_mesh(parent);
    game.set_transform_controller(mesh.node);
    fixture.run_until_synced();
    fixture.run_frames(Fixture::IDLE_FRAMES);
    game.set_hidden(parent, false);
    fixture.run_until(|fixture| fixture.is_planned(&mesh));
    game.move_node(mesh.node, Vec3::X);
    fixture.check_next_frame();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn sends_node_that_moves_back_after_late_frames() {
    const OTHERS: usize = 1700;
    const LATE_FRAMES: usize = 100;
    let (mut fixture, game, mesh) = Fixture::with_mesh();
    fixture.run_frames(Fixture::IDLE_FRAMES);
    game.add_nodes(game.root.get(), "NiNode", OTHERS);
    fixture.run_until_synced();
    game.move_node(mesh.node, Vec3::X);
    fixture.run_until(|fixture| fixture.compare_plan().is_ok());
    game.move_node(mesh.node, Vec3::Y);
    TestClock::set_step(Extractor::FRAME_BUDGET / 200);
    fixture.run_frames(LATE_FRAMES);
    let late = WorldFallback::OutOfTime(UpdatePart::Nodes);
    assert_eq!(fixture.split().unwrap_err(), late);
    game.move_node(mesh.node, Vec3::X);
    TestClock::set_step(TestClock::NORMAL);
    fixture.check_next_frame();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn idle_nodes_change_at_once() {
    let (mut fixture, game, root) = Fixture::new();
    let moving = fixture.add_mesh(root).node;
    game.set_transform_controller(moving);
    let [blinking, billboard] = ["NiNode", "NiBillboardNode"].map(|class| {
        let node = game.add_node(root, class);
        fixture.add_mesh(node);
        node
    });
    game.set_controller(blinking, &game.engine.controller.visibility_vtable);
    let blinking_bone = fixture.add_figure(root, game.mesh()).bones[2];
    fixture.add_mesh(blinking_bone);
    fixture.run_until_synced();
    fixture.run_frames(Fixture::IDLE_FRAMES);
    let modes = [
        TestGame::RIGID_SCREEN_ALIGNED,
        TestGame::UNKNOWN_BILLBOARD_MODE,
    ];
    for frame in 1..=6_u8 {
        let is_odd = frame % 2 == 1;
        let mode = 8 + modes[usize::from(is_odd)];
        game.engine.node.billboard_mode.set(billboard, mode);
        game.set_hidden(blinking, is_odd);
        game.set_hidden(blinking_bone, is_odd);
        game.move_node(moving, Vec3::X * f32::from(frame));
        fixture.check_next_frame();
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn idle_nodes_are_not_read_every_frame() {
    const NODES: usize = 400;
    const STEP: Duration = Duration::from_micros(20);
    let (mut fixture, game, root) = Fixture::new();
    let meshes = [(); NODES].map(|()| fixture.add_mesh(root).node);
    fixture.run_until_synced();
    for mesh in meshes {
        game.move_node(mesh, Vec3::X);
    }
    fixture.run_until_synced();
    TestClock::set_step(STEP);
    let time_of_frame = |fixture: &mut Fixture| {
        let start = TestClock::now();
        fixture.run_frame();
        TestClock::now() - start
    };
    let moving = time_of_frame(&mut fixture);
    fixture.run_frames(Fixture::IDLE_FRAMES);
    let idle = time_of_frame(&mut fixture);
    let saved = NODES as u32 / Budget::STEPS_PER_CHECK * STEP;
    assert!(
        idle + saved <= moving,
        "an idle frame takes {idle:?}, one with moving nodes {moving:?}"
    );
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn new_mesh_follows_parents_that_moved_before() {
    let (mut fixture, game, root) = Fixture::new();
    let outer = game.add_node(root, "NiNode");
    let inner = game.add_node(outer, "NiNode");
    fixture.add_idle_nodes();
    fixture.run_until_synced();
    fixture.run_frames(Fixture::IDLE_FRAMES);
    game.move_node(outer, Vec3::X);
    let mesh = fixture.add_mesh(inner);
    fixture.run_until(|fixture| fixture.is_planned(&mesh));
    fixture.compare_plan().unwrap();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn draws_no_frame_without_all_moving_nodes() {
    const TOO_MANY: usize = (1 << 15) + 1;
    let (mut fixture, game, root) = Fixture::new();
    let subtree = game.node("NiNode");
    for node in game.add_nodes(subtree, "NiNode", TOO_MANY) {
        game.set_controller(node, &game.engine.controller.visibility_vtable);
    }
    game.attach(root, subtree);
    TestClock::set_step(TestClock::NEVER_LATE);
    assert_eq!(fixture.run_until_error(), ExtractError::TooManyMovingNodes);
    assert!(fixture.plan.is_none());
}
