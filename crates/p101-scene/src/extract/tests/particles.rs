use super::*;
use p101_engine::abi::mesh::ParticleArrays;
use p101_scene::stream::QuadParticle;
use std::array;

impl Fixture {
    fn edit_arrays(&mut self, system: *mut Node, edit: fn(&mut ParticleArrays)) {
        self.particle_systems.get_mut(&system).unwrap().edit_arrays = edit;
    }

    /// Adds a system of quads and waits until it is planned. It has the two modifiers that quads need, and
    /// a third one that is off.
    fn add_quads<const N: usize>(&mut self, quads: [QuadParticle; N]) -> TestMesh {
        let game = self.game;
        let (nodes, layout) = (&game.engine.node, &game.engine.particles);
        let mesh = game.mesh();
        let system = mesh.node;
        let vtable: *mut usize = system.cast();
        vtable.set(TestGame::vtable("NiPSParticleSystem"));
        nodes.world.set(system, nodes.local.get(system));
        let mut arrays = layout.arrays.get(system);
        arrays.count = N as u32;
        arrays.positions = TestGame::leak_array(&quads.map(|quad| quad.position));
        arrays.sizes = TestGame::leak_array(&quads.map(|quad| 2. * quad.size));
        arrays.scales = TestGame::leak_array(&[0.5; N]);
        arrays.angles = TestGame::leak_array(&quads.map(|quad| quad.angle));
        arrays.colors = TestGame::leak_array(&quads.map(|quad| quad.color));
        layout.arrays.set(system, arrays);
        let generator = layout.quad_generator_vtable.address().addr();
        let simulator = layout.complete.vtable().addr();
        let other = TestGame::vtable("NiCamera");
        mesh.draw_state.edit(|state| {
            for (index, vtable) in [generator, simulator, other].into_iter().enumerate() {
                state.modifiers[index] = TestGame::allocate(vtable, 0x100);
            }
            state.modifier_count = 3;
            state.enabled_modifiers = QUAD_MODIFIERS;
        });
        game.attach(game.root.get(), system);
        self.run_until(|fixture| fixture.planned_draws().count() == 1);
        mesh
    }
}

const QUAD_MODIFIERS: u8 = 0b11;

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn changed_master_returns_its_system() {
    let (mut fixture, game, system) = Fixture::with_particles();
    let [unchanged, changed] = fixture.particle_systems[&system].masters;
    let leaf = game.node("NiNode");
    let leave_hole = || {
        game.set_at(changed.root, 2, leaf);
        game.detach(changed.root, leaf);
    };
    let frame = fixture.check_return(system, leave_hole);
    fixture.verify_meshes(frame, system, &[unchanged.mesh.node]);
    assert!(
        !fixture.is_ours(system),
        "the changed master must be compared too"
    );
    let frame = fixture.next_split().frame;
    fixture.verify_meshes(frame, system, &[changed.mesh.node]);
    assert!(fixture.is_ours(system));
    fixture.loop_id += 1;
    let frame = fixture.next_split().frame;
    fixture.verify_meshes(frame, system, &[unchanged.mesh.node]);
    assert!(
        !fixture.is_ours(system),
        "a comparison by the last draw loop must not count"
    );
    let animate = || game.set_transform_controller(changed.mesh.node);
    let frame = fixture.check_return(system, animate);
    assert_eq!(fixture.planned_draws().count(), 0);
    fixture.verify(frame, system);
    assert!(
        !fixture.is_ours(system),
        "a unit that only the game can draw must not become ours"
    );
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn sends_quads_with_exactly_two_modifiers() {
    let (mut fixture, game, _) = Fixture::new();
    let quads: [_; 40] = array::from_fn(|index| QuadParticle {
        position: [1., 2., index as f32],
        size: index as f32 + 1.,
        angle: index as f32 / 50.,
        color: index as u32,
    });
    let mesh = fixture.add_quads(quads);
    let system = mesh.node;
    let planned_quads = |fixture: &Fixture| {
        let systems = &fixture.plan.as_ref().unwrap().quad_systems;
        let quads = systems.values().flat_map(|system| &system.particles);
        quads.copied().collect::<Vec<_>>()
    };
    assert_eq!(planned_quads(&fixture), quads);

    let layout = &game.engine.particles.arrays;
    let mut arrays = layout.get(system);
    arrays.colors = null_mut();
    layout.set(system, arrays);
    fixture.run_frame();
    let color = u32::MAX;
    let white = quads.map(|quad| QuadParticle { color, ..quad });
    assert_eq!(planned_quads(&fixture), white);
    let positions = std::mem::replace(&mut arrays.positions, null_mut());
    fixture.check_return(system, || layout.set(system, arrays));
    assert_eq!(fixture.planned_draws().count(), 0);
    arrays.positions = positions;
    layout.set(system, arrays);

    let enable = |modifiers| (mesh.draw_state).edit(|state| state.enabled_modifiers = modifiers);
    for enabled_modifiers in [0b10, 0b01, 0b110, 0b111] {
        println!("{enabled_modifiers:#b}");
        fixture.check_return(system, || enable(enabled_modifiers));
        assert_eq!(fixture.planned_draws().count(), 0);
        enable(QUAD_MODIFIERS);
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn trees_of_unknown_reach_have_no_simulation() {
    let (mut fixture, game, system) = Fixture::with_particles();
    let mesh = fixture.particle_systems[&system].masters[1].mesh;
    let transform = &game.engine.node.local;
    let local = transform.get(mesh.node);
    let mut has_simulation = || {
        fixture.begin_particle_search();
        fixture.next_simulation().is_some()
    };
    assert!(has_simulation());
    let scale = f32::INFINITY;
    transform.set(mesh.node, Transform { scale, ..local });
    assert!(!has_simulation());
    transform.set(mesh.node, local);
    assert!(has_simulation());
    mesh.draw_state.edit(|state| state.modifier_count = 1);
    assert!(!has_simulation());
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn time_and_edits_end_the_simulations() {
    let (mut fixture, game, root) = Fixture::new();
    let parent = game.add_node(root, "NiNode");
    let [_, second, _] = [1, 2, 3].map(|seed| fixture.add_particles(parent, false, seed));
    fixture.run_until_synced();
    fixture.begin_particle_search();
    assert!(fixture.next_simulation().is_some());
    TestClock::advance(Extractor::PARTICLE_BUDGET);
    assert!(fixture.next_simulation().is_none());
    fixture.begin_particle_search();
    assert!(fixture.next_simulation().is_some());
    game.detach(parent, second);
    game.free(second);
    assert!(fixture.next_simulation().is_none());
    fixture.begin_particle_search();
    assert!(fixture.next_simulation().is_some());
    game.detach_without_hook(root, parent);
    assert!(fixture.next_simulation().is_none());
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn game_draws_particles_whose_ranks_may_differ() {
    const OFF: u32 = 3 << 16;
    let (mut fixture, game, root) = Fixture::new();
    let [unsorted, shared] = [1, 2].map(|seed| fixture.add_particles(root, false, seed));
    let sort_key = &game.engine.extra_data.integer;
    for copy in &fixture.particle_systems[&unsorted].particles {
        let key = copy.mesh.sort_key;
        sort_key.set(key, sort_key.get(key) | OFF);
    }
    fixture.particle_systems[&shared].share_material();
    for _ in 0..200 {
        fixture.next_split();
    }
    let fallbacks: Vec<_> = fixture.extractor.meshes.fallbacks().collect();
    assert_eq!(fallbacks.len(), 4);
    let is_mixed = |reason: &&MeshFallback| **reason == MeshFallback::MixedSortRanks;
    assert_eq!(fallbacks.iter().filter(is_mixed).count(), 2);
    assert!(fallbacks.contains(&MeshFallback::UnsupportedSortMode));
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn game_draws_invalid_particles() {
    let (mut fixture, game, system) = Fixture::with_particles();
    let bound = &game.engine.node.world_bound;
    let valid = bound.get(system);
    let point = [50., 0., 0., 0.];
    fixture.give_to_us(system);
    fixture.show_particles(system, &[]);
    bound.set(system, point);
    assert_eq!(fixture.next_game_subtrees(), []);
    bound.set(system, valid);
    fixture.show_particles(system, &[0, 1]);
    assert_eq!(fixture.next_game_subtrees(), []);
    fixture.fill_queue(Fixture::NO_ROOM_FOR_POSES);
    fixture.run_frame();
    assert_eq!(fixture.next_game_subtrees(), []);
    for invalid in [point, [50., 0., 0., f32::NAN]] {
        println!("{invalid:?}");
        fixture.check_return(system, || bound.set(system, invalid));
        assert_eq!(fixture.planned_draws().count(), 0);
        bound.set(system, valid);
    }
    let missing_arrays: [fn(&mut ParticleArrays); 5] = [
        |arrays| arrays.generations = null_mut(),
        |arrays| arrays.positions = null_mut(),
        |arrays| arrays.sizes = null_mut(),
        |arrays| arrays.scales = null_mut(),
        |arrays| arrays.ages = null_mut(),
    ];
    for edit_arrays in missing_arrays {
        fixture.give_to_us(system);
        fixture.edit_arrays(system, edit_arrays);
        assert_eq!(fixture.next_game_subtrees(), [system]);
        assert_eq!(fixture.planned_draws().count(), 0);
        fixture.edit_arrays(system, |_| {});
    }
    let trees = fixture.particle_systems[&system].arrays.tree_parent;
    let unused_slot = TestParticleSystem::MAX_PARTICLES as u16;
    game.set_at(trees, unused_slot, game.node("NiNode"));
    fixture.edit_arrays(system, |arrays| arrays.positions = dangling_mut());
    assert_eq!(fixture.next_game_subtrees(), [system]);
    assert_eq!(fixture.planned_draws().count(), 0);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn systems_are_judged_one_by_one() {
    let (mut fixture, game, first) = Fixture::with_particles();
    let second = fixture.add_particles(game.root.get(), false, 2);
    fixture.run_until_synced();
    let masters = fixture.particle_systems[&first].masters;
    let frame = fixture.next_split().frame;
    fixture.verify_meshes(frame, second, &masters.map(|it| it.mesh.node));
    assert!(!fixture.is_ours(second));
    let changed_copy = fixture.particle_systems[&first].particles[1].root;
    game.add_node(changed_copy, "NiNode");
    fixture.run_frame();
    let meshes = fixture.extractor.scene.particles.meshes().iter();
    let systems: Vec<_> = meshes.map(|mesh| Some(mesh.system.into())).collect();
    assert_eq!(systems, [fixture.id(second); 2]);

    let bound = &game.engine.node.world_bound;
    bound.set(second, TestGame::BEHIND);
    assert_eq!(fixture.next_game_subtrees(), [first]);
    assert!(fixture.extractor.scene.particles.meshes().is_empty());
    fixture.begin_particle_search();
    assert_eq!(fixture.next_simulation().unwrap().system, first);
    assert!(fixture.next_simulation().is_none());
}
