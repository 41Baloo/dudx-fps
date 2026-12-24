use crate::{
    test_scene::{TestScene, particle, translated_x},
    x_of,
};
use glam::{Mat3, Vec3};
use p101_mirror::plan::FramePlan;
use p101_scene::stream::{Camera, NodeKind, Particle};

/// Plans two frames between which only the camera moves along the x-axis and turns. It is tilted.
fn camera_plans(seconds: f64, x: f32, angle: f32) -> [FramePlan; 2] {
    let mut scene = TestScene::new();
    scene.frame_rate = 1. / seconds;
    [(0., 0.), (x, angle)].map(|(x, angle)| {
        scene.camera.translation = [x, 0., 0.];
        scene.camera.rotation = tilted(angle).transpose().to_cols_array_2d();
        scene.plan()
    })
}

fn tilted(angle: f32) -> Mat3 {
    Mat3::from_rotation_y(angle) * Mat3::from_rotation_z(0.5)
}

/// One draw is missing in the second frame, so the others lie at another place in it.
#[test]
fn extrapolation_moves_meshes_and_bones() {
    let mut scene = TestScene::new();
    let figure = scene.add_child(scene.world, 4.);
    let bone = scene.add_child(figure, 5.);
    let gone = scene.add_skinned_mesh(figure, &[figure, bone]);
    let mesh = scene.add_mesh(figure, 3.);
    scene.add_skinned_mesh(figure, &[bone]);
    scene.frame_rate = 100.;
    let first = scene.plan();
    scene.set_hidden(gone, true);
    scene.set_local_transform(figure, translated_x(6.));
    let second = scene.plan();
    let next = second.extrapolate(&first, 0.015).unwrap();
    assert_eq!(x_of(&next, mesh), 12.);
    let moved = next.draw(0).unwrap();
    assert_eq!(moved.center.x, 12.);
    assert!((moved.time - 0.035).abs() < 1e-6);
    let between = second.extrapolate(&first, -0.005).unwrap();
    assert_eq!(x_of(&between, mesh), 8.);
    assert_eq!(
        next.draw(1).unwrap().skin_matrices()[0][0][3],
        second.draw(1).unwrap().skin_matrices()[0][0][3] + 6.
    );
}

#[test]
fn bones_of_new_geometry_stay() {
    let mut scene = TestScene::new();
    scene.frame_rate = 100.;
    let bone = scene.add_child(scene.world, 5.);
    let mesh = scene.add_skinned_mesh(scene.world, &[bone]);
    let bone_x = |plan: &FramePlan| plan.draw(0).unwrap().skin_matrices()[0][0][3];
    let mut last = scene.plan();
    for (is_new, x, expected) in [(false, 6., 7.), (true, 7., 7.), (false, 8., 9.)] {
        if is_new {
            scene.send_skin(mesh, scene.skin_root(), &[(bone, Some(1.))]);
        }
        scene.set_local_transform(bone, translated_x(x));
        let now = scene.plan();
        assert_eq!(bone_x(&now.extrapolate(&last, 0.01).unwrap()), expected);
        last = now;
    }
}

#[test]
fn meshes_that_jump_stay() {
    let mut scene = TestScene::new();
    scene.frame_rate = 100.;
    let mesh = scene.add_mesh(scene.world, 20.);
    for (x, expected) in [(44., 68.), (46., 46.)] {
        scene.set_local_transform(mesh, translated_x(20.));
        let first = scene.plan();
        scene.set_local_transform(mesh, translated_x(x));
        let next = scene.plan().extrapolate(&first, 0.01).unwrap();
        assert_eq!(x_of(&next, mesh), expected);
    }
}

#[test]
fn particle_age_distinguishes_jitter_from_reuse() {
    let mut scene = TestScene::new();
    scene.frame_rate = 1. / 0.006;
    let system = scene.add_particle_system();
    let mesh = scene.add_mesh(system, 0.);
    let at = |x, age| Particle {
        age,
        ..particle(mesh, [x, 0., 0.], 1.)
    };
    for (age, expected) in [(0.108, 12.), (0.1, 11.), (0.02, 11.), (0.12, 11.)] {
        let before = scene.plan_with_particles(system, &[at(0., 0.1)]);
        let now = scene.plan_with_particles(system, &[at(1., age)]);
        let next = now.extrapolate(&before, 0.006).unwrap();
        assert!((x_of(&next, mesh) - expected).abs() < 1e-3);
    }
}

#[test]
fn extrapolates_only_from_the_frame_before() {
    let mut scene = TestScene::new();
    let last = scene.plan();
    let next = scene.plan();
    let mut other_epoch = next.clone();
    other_epoch.epoch.number += 1;
    let mut late = next.clone();
    late.time = last.time + 0.07;
    scene.frustum.far = 200.;
    let farther = scene.plan();
    scene.frustum.far = 150.;
    scene.world = scene.add_node(NodeKind::Node, None, translated_x(0.));
    let other_world = scene.plan();
    assert!(next.extrapolate(&last, 0.001).is_some());
    for other in [other_epoch, late, last.clone(), farther, other_world] {
        assert!(other.extrapolate(&last, 0.001).is_none());
    }
}

#[test]
fn camera_jumps_are_not_extrapolated() {
    for (seconds, x, angle, is_jump) in [
        (0.05, 154., 0., true),
        (1. / 144., 75., 0., true),
        (0.01, 0., 1.1, true),
        (0.011, 105., 0., false),
    ] {
        let [last, now] = camera_plans(seconds, x, angle);
        assert_eq!(now.extrapolate(&last, 0.005).is_none(), is_jump);
    }
}

#[test]
fn extra_frames_stay_in_planned_view() {
    let limit = Camera::MAX_PREDICTED_TURN;
    for (frame_time, x, angle, seconds, steps) in [
        (0.001, 1., 0., 0.028, 4.),
        (0.001, 1., 0., -0.028, -1.),
        (0.01, 2., 4. * limit, 0.01, 0.25),
        (0.01, 2., 4. * limit, -0.01, -0.25),
        (0.01, 2., 4. * limit, 0.001, 0.1),
    ] {
        let [last, now] = camera_plans(frame_time, x, angle);
        let next = now.extrapolate(&last, seconds).unwrap();
        let (camera, moves) = (next.camera().world, 1. + steps as f32);
        let expected = tilted(angle * moves);
        assert!(camera.rotation.abs_diff_eq(expected, 1e-5));
        assert!(camera.translation.abs_diff_eq(Vec3::X * x * moves, 1e-5));
        assert!((next.time - now.time - steps * frame_time).abs() < 1e-6);
    }
}
