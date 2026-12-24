use super::*;
use crate::extract::scene::PoseTracker;
use p101_engine::abi::AnimationTarget;
use zerocopy::IntoBytes;

impl Fixture {
    /// Checks that a bone moves at once after standing still for long.
    #[track_caller]
    fn check_pose(&mut self, bone: *mut Node) {
        self.run_until_synced();
        self.run_frames(Self::IDLE_FRAMES);
        self.game.move_node(bone, Vec3::X);
        self.check_next_frame();
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn skins_follow_palettes_and_lost_bones() {
    let (mut fixture, game, figure) = Fixture::with_figure();
    let (root, hand) = (game.root.get(), figure.bones[0]);
    let mut second = game.mesh();
    game.skin(&mut second, root, figure.bones);
    fixture.attach_mesh(root, second);
    let palette: [u16; 5] = [1, 2, 0, 2, 1];
    game.rewrite(figure.mesh.palette, palette.as_bytes());
    fixture.run_until_synced();

    fixture.give_to_us(second.node);
    game.detach(figure.root, hand);
    fixture.run_frame();
    assert!(!fixture.is_planned(&figure.mesh));
    fixture.run_until_synced();

    fixture.add_mesh(hand);
    game.add_nodes(hand, "NiNode", 200);
    game.attach_in_hole(figure.root, hand);
    fixture.check_pose(hand);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn poses_follow_changed_animation_targets() {
    let (mut fixture, game, root) = Fixture::new();
    let figure = fixture.add_figure(root, game.mesh());
    let targets = figure.object.targets;
    let first: *mut AnimationTarget = targets.cast();
    let original = unsafe { (*targets).to_vec() };
    unsafe { first.write_bytes(0, targets.len()) };
    fixture.run_until_synced();
    unsafe { (*targets).copy_from_slice(&original) };
    fixture.check_pose(figure.bones[0]);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn figure_is_shown_again_with_its_new_pose() {
    const NO_BOUND: [f32; 4] = [-500., 0., 0., -1.];
    let (mut fixture, game, figure) = Fixture::with_figure();
    let (root, bone) = (figure.root, figure.bones[0]);
    let bound = &game.engine.node.world_bound;
    fixture.check_pose(bone);
    fixture.run_frames(Fixture::IDLE_FRAMES);
    fixture.give_to_us(figure.mesh.node);
    bound.set(root, TestGame::BEHIND);
    game.set_hidden(root, true);
    game.move_node(bone, Vec3::ZERO);
    TestClock::set_step(TestClock::NO_BACKGROUND);
    fixture.run_frame();
    TestClock::set_step(TestClock::NORMAL);
    bound.set(root, NO_BOUND);
    game.set_hidden(root, false);
    fixture.check_next_frame();
    assert!(!fixture.is_ours(figure.mesh.node));
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn finds_changed_targets_between_late_frames() {
    let (mut fixture, game, figure) = Fixture::with_figure();
    let targets = unsafe { &mut *figure.object.targets };
    let steps = [TestClock::NORMAL, Extractor::FRAME_BUDGET];
    for first_step in 0..2 {
        let bone = fixture.add_mesh(figure.root).node;
        fixture.run_until_synced();
        let is_bone = |it: &&mut AnimationTarget| it.index == AnimationTarget::NODE;
        for target in targets.iter_mut().filter(is_bone) {
            target.object = bone.cast();
        }
        for _ in 0..2 * Fixture::IDLE_FRAMES {
            let update = fixture.extractor.scene.tree.update_count as usize;
            TestClock::set_step(steps[(update + first_step) % 2]);
            fixture.run_frame();
        }
        TestClock::set_step(TestClock::NORMAL);
        game.move_node(bone, Vec3::X);
        fixture.check_next_frame();
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn poses_target_beside_its_figure() {
    let (mut fixture, game, figure) = Fixture::with_figure();
    let (world, group) = (game.root.get(), game.node("NiNode"));
    let mesh = fixture.add_mesh(group);
    let object = game.object_of_figure(figure.root, &[mesh.node, figure.bones[0]]);
    game.set_objects(&[object.address]);
    fixture.run_until_synced();
    for position in [Vec3::X, Vec3::Y] {
        game.attach(world, group);
        fixture.run_until(|fixture| fixture.is_planned(&mesh));
        game.move_node(mesh.node, position);
        fixture.check_next_frame();
        game.detach(world, group);
        fixture.run_frame();
    }
    game.attach(world, group);
    fixture.check_pose(mesh.node);
    let bound = &game.engine.node.world_bound;
    bound.set(figure.root, TestGame::BEHIND);
    game.move_node(mesh.node, Vec3::ZERO);
    fixture.check_next_frame();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn poses_figure_that_is_a_bone_of_another() {
    for is_inner_first in [false, true] {
        let (mut fixture, game, outer) = Fixture::with_figure();
        let hand = outer.bones[0];
        let finger = fixture.add_mesh(hand).node;
        let inner = game.object_of_figure(hand, &[finger]);
        let mut objects = [outer.object.address, inner.address];
        if is_inner_first {
            objects.reverse();
        }
        game.set_objects(&objects);
        fixture.check_pose(hand);
        fixture.check_pose(finger);
        fixture.check_pose(outer.bones[1]);
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn does_not_read_manager_of_unanimated_figure() {
    let (mut fixture, game, figure) = Fixture::with_figure();
    let behavior = figure.object.behavior;
    let layout = &game.engine.render_behavior;
    layout.actor_manager.set(behavior, dangling_mut());
    let vtable: *mut usize = behavior.cast();
    vtable.set(layout.tick_unanimated.vtable().addr());
    fixture.run_until_synced();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn game_draws_only_while_mirror_is_behind() {
    let (mut fixture, game, figure) = Fixture::with_figure();
    fixture.fill_batch();
    game.move_node(figure.bones[0], Vec3::X);
    fixture.check_next_frame();
    assert!(fixture.split().is_ok());

    fixture.fill_queue(Fixture::NO_ROOM_FOR_POSES);
    let set_instanced = |value| (figure.mesh.draw_state).edit(|state| state.is_instanced = value);
    set_instanced(1);
    let counts = fixture.extractor.meshes.counts();
    fixture.update().unwrap();
    assert_eq!(fixture.split().unwrap_err(), WorldFallback::MirrorBehind);
    let meshes = &fixture.extractor.meshes;
    let are_unread = meshes.counts() == counts && !meshes.has_outdated();
    assert!(
        are_unread,
        "an update must not read meshes while the mirror is behind"
    );
    set_instanced(0);
    fixture.run_until_synced();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn figure_without_object_follows_the_scene() {
    let (mut fixture, game, root) = Fixture::new();
    let figure = game.add_figure_root(root);
    let mesh = fixture.add_mesh(figure);
    mesh.remove_texture_transform();
    fixture.run_until_synced();
    fixture.give_to_us(mesh.node);
    fixture.run_frames(Fixture::IDLE_FRAMES);
    let changes: [(&str, &dyn Fn(), bool); 4] = [
        ("fade", &|| mesh.set_alpha(0.5), true),
        ("move", &|| game.move_node(figure, Vec3::X), true),
        ("hide", &|| game.set_hidden(figure, true), true),
        ("show", &|| game.set_hidden(figure, false), false),
    ];
    for (name, change, is_ours) in changes {
        println!("{name}");
        change();
        fixture.check_next_frame();
        assert_eq!(fixture.is_ours(mesh.node), is_ours);
    }
    let manager = &game.engine.controller_manager.vtable;
    fixture.check_return(mesh.node, || game.set_controller(figure, manager));
    assert!(!fixture.is_planned(&mesh));
    let reason = Fallback::Figure(FigureFallback::AnimatedWithoutObject);
    assert_eq!(fixture.fallbacks(), [reason]);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn keeps_snapshot_with_many_figures() {
    let (mut fixture, game, root) = Fixture::new();
    let objects = [(); PoseTracker::MAX_SKELETONS + 1].map(|()| {
        let figure = game.add_node(root, "NiNode");
        game.object_of_figure(figure, &[]).address
    });
    game.set_objects(&objects);
    TestClock::set_step(TestClock::NEVER_LATE);
    fixture.run_until(|fixture| fixture.extractor.has_snapshot());
    fixture.next_split();
    let mut fallbacks = fixture.extractor.scene.tree.figure_fallbacks();
    assert!(fallbacks.any(|reason| reason == FigureFallback::TooManySkeletons));
}
