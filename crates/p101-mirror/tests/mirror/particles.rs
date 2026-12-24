use crate::{
    assert_plan, drawn_meshes,
    test_scene::{QUARTER_TURN, TestScene, bound, particle, translated_x},
};
use glam::Vec3;
use p101_mirror::plan::{FallbackReasons, Transform as PlannedTransform};
use p101_scene::{stream::*, world_split::DrawId};

fn transform(rows: [f32; 9], translation: [f32; 3], scale: f32) -> Transform {
    Transform {
        rotation: rows.as_chunks().0.try_into().unwrap(),
        translation,
        scale,
    }
}

impl TestScene {
    fn add_quad_system(&mut self) -> NodeId {
        let kind = NodeKind::QuadParticleSystem;
        let system = self.add_node(kind, Some(self.world), translated_x(0.));
        self.send(Mesh {
            submesh_count: 0,
            bound: None,
            strides: &[],
            buffers: &[],
            submesh_ranges: &[],
            ..Self::point_mesh(system, 1.)
        });
        self.send_state(system, |_| {});
        system
    }

    fn send_quads(&mut self, system: NodeId, world: Transform, particles: &[QuadParticle]) {
        self.send(QuadParticles {
            system,
            bound: bound([10., 0., 0.], 1.),
            world,
            particles,
        });
    }
}

/// The client computed these transforms for two particles facing an unrotated camera.
#[test]
fn transforms_particles_like_the_engine() {
    #[rustfmt::skip]
    let (container, locals) = (
        transform([
            -0.35664, -0.82508, 0.43824, 0.45984, -0.56336, -0.68642, 0.81324, -0.04329, 0.58032,
        ], [60., 5., -3.], 0.8),
        [
            transform([
                0.60611, -0.77149, -0.19348, -0.78978, -0.61259, -0.03146, -0.09425, 0.17187, -0.9806,
            ], [2.66014, 0.89385, 2.4054], 0.66981),
            transform([
                -0.50168, -0.39123, 0.77153, 0.06966, 0.87072, 0.48683, -0.86225, 0.29797, -0.40957,
            ], [-2.92131, -1.69962, -1.32311], 1.87452),
            transform([
                0.07576, -0.19558, 0.97776, -0.38374, -0.91077, -0.15245, 0.92033, -0.36365, -0.14405,
            ], [0.70472, -2.2398, -2.98935], 1.80711),
        ],
    );
    #[rustfmt::skip]
    let expected = [
        ([
            0.05622, 0.9929, 0.10485, 0.64149, 0.04455, -0.76584, -0.76507, 0.11032, -0.63443,
        ], [76.16716, -8.24333, -3.7333], 4.61134),
        ([
            -0.94247, -0.33385, -0.01688, 0.15743, -0.48785, 0.85861, -0.29489, 0.80656, 0.51235,
        ], [57.40601, -0.58989, 8.42477], 2.17044),
    ];
    let mut scene = TestScene::new();
    let system = scene.add_particle_system();
    let master = scene.add_node(NodeKind::Node, Some(system), locals[0]);
    let billboard = scene.add_node(NodeKind::BillboardNode, Some(master), locals[1]);
    let mesh = scene.add_node(NodeKind::Mesh, Some(billboard), locals[2]);
    scene.send_mesh(mesh);
    scene.send(BillboardModeSet {
        node: billboard,
        mode: Some(BillboardMode::RotateAboutUp),
    });
    let mut particles = [
        particle(master, [-5.22979, -5.12134, 8.68358], 1.70162),
        particle(master, [3.43155, 8.39816, 7.08735], 0.80091),
    ];
    let rotations = [
        ([0.39258, -0.40559, 0.82546], 1.06698),
        ([-0.30059, -0.28782, 0.90929], -2.00426),
    ];
    for (particle, (axis, angle)) in particles.iter_mut().zip(rotations) {
        (particle.axis, particle.angle) = (axis, angle);
    }
    scene.send(Particles {
        system,
        bound: bound([60., 0., 0.], 1.),
        world: container,
        has_rotations: true,
        particles: &particles,
    });
    let plan = scene.plan();
    let worlds: Vec<_> = plan.draws().map(|draw| draw.world).collect();
    assert_eq!(worlds.len(), 2);
    for (world, (rotation, translation, scale)) in worlds.iter().zip(expected) {
        let expected = PlannedTransform::from(transform(rotation, translation, scale));
        let is_near = world.rotation.abs_diff_eq(expected.rotation, 1e-4)
            && world.translation.abs_diff_eq(expected.translation, 1e-3)
            && (world.scale - scale).abs() < 1e-4;
        assert!(is_near, "{world:?}");
    }
}

/// The client's own quad generator computed these corners.
#[test]
fn faces_quads_like_the_engine() {
    let particle = |angle| QuadParticle {
        position: [3., -4., 5.],
        size: 3.,
        angle,
        color: 0x8040_2010,
    };
    let world = transform(
        [0., 0., 1., 0.24, 0.28, 0.93, -0.8, 0.6, 0.],
        [10., 0., 0.],
        1.,
    );
    let mut scene = TestScene::new();
    let system = scene.add_quad_system();
    scene.send_quads(system, world, &[particle(0.7), particle(0.)]);
    let plan = scene.plan();
    assert_eq!(drawn_meshes(&plan), [system]);
    let turned = [
        [4.304022, -3.033514, 8.931277],
        [6.294894, -6.637632, 4.663457],
        [1.695978, -4.966486, 1.068723],
        [-0.294894, -1.362368, 5.336543],
    ];
    let upright = [
        [6.12, -4.96, 7.79],
        [4.68, -6.64, 2.21],
        [-0.12, -3.04, 2.21],
        [1.32, -1.36, 7.79],
    ];
    let texture_corners = [[0., 0.], [0., 1.], [1., 1.], [1., 0.]];
    let draw = plan.draw(0).unwrap();
    assert_eq!(draw.center, Vec3::X * 10.);
    let planned = draw.quads().unwrap();
    assert_eq!(planned.len(), 2);
    for (quad, expected) in planned.zip([turned, upright]) {
        assert_eq!(
            quad.map(|vertex| vertex.texture_coordinates),
            texture_corners
        );
        for (vertex, expected) in quad.iter().zip(expected) {
            for (ours, expected) in [
                (vertex.position, expected),
                (vertex.normal, [0.558, 0.744, -0.368]),
            ] {
                assert!(
                    Vec3::from(ours).abs_diff_eq(expected.into(), 1e-4),
                    "{vertex:?}"
                );
            }
            assert_eq!(vertex.color, 0x8040_2010);
        }
    }
}

#[test]
fn draws_no_empty_or_nan_quads() {
    let mut scene = TestScene::new();
    let system = scene.add_quad_system();
    scene.send_quads(system, translated_x(10.), &[]);
    for _ in 0..2 {
        assert_plan(&scene.plan(), &[], &[]);
    }
    let particle = QuadParticle {
        position: [0.; 3],
        size: 1.,
        angle: 0.,
        color: 0,
    };
    scene.send_quads(system, translated_x(f32::NAN), &[particle]);
    let fallbacks = [(system, FallbackReasons::NON_FINITE_TRANSFORM)];
    assert_plan(&scene.plan(), &[], &fallbacks);
}

#[test]
fn draws_a_copy_for_each_particle() {
    let mut scene = TestScene::new();
    let system = scene.add_particle_system();
    let [leaf, spark] = [(); 2].map(|()| scene.add_mesh(system, 1000.));
    let hidden = scene.add_mesh(spark, 0.);
    scene.add_mesh(hidden, 0.);
    scene.set_hidden(leaf, true);
    scene.set_hidden(hidden, true);
    let faded = scene.add_mesh(spark, 0.);
    scene.set_figure_visibility(faded, FigureVisibility::Hidden);
    let turned = Transform {
        rotation: QUARTER_TURN,
        ..translated_x(0.)
    };
    scene.set_local_transform(leaf, turned);
    let particles = [
        particle(spark, [1., 0., 0.], 2.),
        particle(leaf, [2., 0., 0.], 1.),
        particle(spark, [-50., 0., 0.], 1.),
        particle(spark, [3., 0., 0.], 0.),
        particle(spark, [90., 0., 102.], 1.),
    ];
    let plan = scene.plan_with_particles(system, &particles[..4]);
    assert!(plan.lists.partly_visible.is_empty());
    let plan = scene.plan_with_particles(system, &particles);
    let draws: Vec<_> = plan.draws().collect();
    assert_plan(&plan, &[spark, leaf, spark], &[]);
    let ids = [(0, spark), (1, leaf), (4, spark)]
        .map(|(index, mesh)| DrawId::of_particle(system, index, mesh));
    assert_eq!([0, 1, 2].map(|index| draws[index].id), ids);
    let world = draws[0].world;
    assert_eq!((world.translation[0], world.scale), (11., 2.));
    let leaf_rotation = draws[1].world.rotation;
    assert_eq!(leaf_rotation.transpose().to_cols_array_2d(), QUARTER_TURN);
    assert_eq!(plan.lists.partly_visible, [system].into());
    assert_plan(&scene.plan(), &[], &[]);
    scene.send(Particles {
        system,
        bound: bound([-10., 0., 0.], 1.),
        world: translated_x(10.),
        has_rotations: false,
        particles: &particles,
    });
    assert_plan(&scene.plan(), &[], &[]);
}

#[test]
fn game_draws_whole_particle_systems() {
    let mut scene = TestScene::new();
    let system = scene.add_particle_system();
    let [leaf, spark] = [(); 2].map(|()| scene.add_mesh(system, 1000.));
    let out_of_view = [-50., 0., 0.];
    let particles = [
        particle(spark, [0.; 3], 1.),
        particle(leaf, out_of_view, 1.),
    ];
    scene.send(TestScene::point_mesh(leaf, 0.));
    let plan = scene.plan_with_particles(system, &particles);
    assert_plan(&plan, &[], &[(system, FallbackReasons::EMPTY_BOUND)]);
    let plan = scene.plan_with_particles(system, &particles[..1]);
    assert_plan(&plan, &[spark], &[]);

    for (invalid, reason) in [
        (
            particle(system, [0.; 3], 1.),
            FallbackReasons::INVALID_PARTICLES,
        ),
        (
            particle(spark, [f32::NAN, 0., 0.], 1.),
            FallbackReasons::NON_FINITE_TRANSFORM,
        ),
    ] {
        let plan = scene.plan_with_particles(system, &[invalid]);
        assert_plan(&plan, &[], &[(system, reason)]);
    }

    scene.send_mesh(leaf);
    let figure = scene.add_child(leaf, 0.);
    scene.set_figure_visibility(figure, FigureVisibility::DrawnByGame);
    let plan = scene.plan_with_particles(system, &particles);
    let fallbacks = [(system, FallbackReasons::MISSING_FIGURE_VISIBILITY)];
    assert_plan(&plan, &[], &fallbacks);
}

#[test]
fn game_draws_particle_systems_within_others() {
    for kind in [NodeKind::ParticleSystem, NodeKind::QuadParticleSystem] {
        let mut scene = TestScene::new();
        let system = scene.add_particle_system();
        let master = scene.add_mesh(system, 0.);
        scene.add_node(kind, Some(master), translated_x(0.));
        let plan = scene.plan_with_particles(system, &[particle(master, [0.; 3], 1.)]);
        assert_plan(&plan, &[], &[(system, FallbackReasons::NESTED_PARTICLES)]);
    }
}

#[test]
fn keeps_particle_system_in_one_group() {
    let mut scene = TestScene::new();
    scene.add_filler_nodes(scene.world);
    let system = scene.add_particle_system();
    let spark = scene.add_mesh(system, 0.);
    scene.plan();
    let master = scene.add_child(system, 0.);
    scene.add_filler_nodes(master);
    let last = scene.add_mesh(master, 0.);
    scene.add_filler_nodes(scene.world);
    let particles = [particle(spark, [0.; 3], 1.), particle(master, [0.; 3], 1.)];
    let plan = scene.plan_with_particles(system, &particles);
    assert_eq!(drawn_meshes(&plan), [spark, last]);
}
