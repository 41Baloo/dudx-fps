use super::{comparison::Mismatch, *};
use crate::extract::buffer_copies::BufferCopies;
use fastrand::Rng;
use indexmap::IndexMap;
use p101_engine::abi::mesh::Light;
use std::{array, collections::HashSet, sync::Arc};

macro_rules! changes {
    (immediate: $($immediate:ident)+; delayed: $($delayed:ident)+) => {
        /// What the random scene can change.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        enum Change { $($immediate,)+ $($delayed),+ }

        impl Change {
            /// The very next frame has to show these.
            const IMMEDIATE: &[Self] = &[$(Self::$immediate),+];
            /// These may take several frames to arrive.
            const DELAYED: &[Self] = &[$(Self::$delayed),+];
        }
    };
}

changes! {
    immediate: Animate PoseFigure Detach Attach Reattach MoveCamera;
    delayed: HideNode MoveNode Material Vertices Texture FreeSystemCopies Lights AddMesh EditLight
        TurnMap Opacity SortSettings AddSystem SystemFog HideMaster ReuseNode
}

struct RandomScene {
    fixture: Fixture,
    game: &'static TestGame,
    random: Rng,
    animated_nodes: Vec<*mut Node>,
    figures: [TestFigure; 3],
    lights: [*mut Light; 3],
    detached: Vec<*mut Node>,
    made_changes: HashSet<Change>,
    /// Reports to apply later.
    reports: Vec<OwnershipChanges>,
    /// The meshes that were compared with the draws of the current draw loop.
    compared_meshes: HashSet<NodeId>,
    was_ever_ours: bool,
}

impl RandomScene {
    fn new(seed: u64) -> Self {
        let (mut fixture, game, root) = Fixture::new();
        let group = game.add_figure_root(root);
        let groups = ["NiBillboardNode", "NiLODNode", "NiSortAdjustNode"];
        let [billboard, ..] = groups.map(|class| {
            let node = game.add_node(group, class);
            fixture.add_mesh(node);
            node
        });
        fixture.add_mesh(game.add_node(billboard, "NiBillboardNode"));
        let animated_nodes = [root, root, group, group].map(|parent| {
            fixture.attach_mesh(parent, game.mesh_with_file_shader());
            let mesh = fixture.add_mesh(parent);
            game.set_transform_controller(mesh.node);
            mesh.node
        });
        fixture.add_particles(root, true, seed);
        fixture.add_particles(group, false, seed);
        let figures = [root, group, root].map(|parent| fixture.add_figure(parent, game.mesh()));
        for figure in &figures {
            fixture.add_mesh(figure.bones[2]);
        }
        for mesh in fixture.meshes.values() {
            mesh.set_alpha(1.);
        }
        let lights = [
            TestGame::AMBIENT_LIGHT,
            TestGame::DIRECTIONAL_LIGHT,
            TestGame::POINT_LIGHT,
        ];
        Self {
            fixture,
            game,
            random: Rng::with_seed(seed),
            animated_nodes: animated_nodes.to_vec(),
            figures,
            lights: lights.map(|kind| game.light(kind)),
            detached: vec![],
            made_changes: HashSet::new(),
            reports: vec![],
            compared_meshes: HashSet::new(),
            was_ever_ours: false,
        }
    }

    fn random_point(&mut self) -> Vec3 {
        Vec3::from_array(array::from_fn(|_| self.random.f32() * 40. - 20.))
    }

    fn random_node_of(
        &mut self,
        is_wanted: impl Fn(&Self, *mut Node) -> bool,
    ) -> Option<*mut Node> {
        let mut nodes: Vec<_> = self.game.walk().into_keys().collect();
        nodes.retain(|node| is_wanted(self, *node));
        self.random.choice(nodes)
    }

    /// Chooses neither the root nor a bone.
    fn random_node(&mut self) -> Option<*mut Node> {
        self.random_node_of(|scene, node| {
            let is_bone = |figure: &TestFigure| figure.bones.contains(&node);
            node != scene.game.root.get() && !scene.figures.iter().any(is_bone)
        })
    }

    fn random_mesh(&mut self) -> Option<TestMesh> {
        let node = self.random_node_of(|scene, node| scene.fixture.meshes.contains_key(&node))?;
        Some(self.fixture.meshes[&node])
    }

    fn random_system(&mut self) -> Option<&mut TestParticleSystem> {
        let node =
            self.random_node_of(|scene, node| scene.fixture.particle_systems.contains_key(&node))?;
        self.fixture.particle_systems.get_mut(&node)
    }

    /// Chooses a mesh of the scene or of a master, never a particle's copy of one.
    fn random_original(&mut self) -> Option<TestMesh> {
        if self.random.bool() {
            return self.random_mesh();
        }
        let masters = self.random_system()?.masters;
        self.random.choice(masters).map(|master| master.mesh)
    }

    /// Attaches a skinned mesh to its figure, which it never leaves in the game, and any other subtree
    /// to a random node.
    fn attach(&mut self, subtree: *mut Node) {
        let mut figures = self.figures.iter();
        let parent = if let Some(figure) = figures.find(|it| it.mesh.node == subtree) {
            figure.root
        } else {
            let inside = self.game.subtree(subtree);
            let is_outside = |it| !inside.contains(&it);
            let parent =
                self.random_node_of(|scene, it| scene.game.has_child_list(it) && is_outside(it));
            parent.unwrap()
        };
        if self.random.bool() {
            self.game.attach(parent, subtree);
        } else {
            self.game.attach_in_hole(parent, subtree);
        }
        self.detached.retain(|node| *node != subtree);
    }

    /// Makes one of the changes. Returns `None` if the scene has nothing that it could change.
    fn apply_change(&mut self, changes: &[Change]) -> Option<()> {
        let game = self.game;
        let change = *self.random.choice(changes)?;
        match change {
            Change::Animate => {
                let nodes = game.walk();
                for node in self.animated_nodes.clone() {
                    if nodes.get(&node).is_some_and(|node| node.is_shown) {
                        game.move_node(node, self.random_point());
                    }
                }
            }
            Change::PoseFigure => {
                let &TestFigure { root, bones, .. } = self.random.choice(&self.figures)?;
                if game.is_hidden(root) {
                    return None;
                }
                for node in bones.into_iter().chain([root]) {
                    game.move_node(node, self.random_point());
                }
            }
            Change::Detach => {
                let node = self.random_node()?;
                game.detach(game.engine.node.parent.get(node), node);
                self.detached.push(node);
            }
            Change::Attach => {
                let subtree = self.random.choice(self.detached.clone())?;
                self.attach(subtree);
            }
            Change::Reattach => {
                let node = self.random_node()?;
                self.attach(node);
            }
            Change::MoveCamera => {
                game.move_camera(self.random_point());
                game.set_time(self.random.f64());
            }
            Change::HideNode => {
                let node = self.random_node()?;
                game.set_hidden(node, self.random.u8(0..3) == 0);
            }
            Change::MoveNode => {
                let node = self.random_node()?;
                game.move_node(node, self.random_point());
            }
            Change::Material => {
                let properties = self.random_mesh()?.properties;
                let diffuse = array::from_fn(|_| self.random.f32());
                let new = TestGame::material(diffuse, self.random.choice([0.75, 1.])?);
                TestGame::overwrite(properties.get().material);
                properties.edit(|properties| properties.material = new);
            }
            Change::Vertices => {
                let mesh = self.random_original()?;
                let bytes = TestGame::vertex_bytes(self.random.u8(..));
                game.rewrite(mesh.vertices, &bytes);
            }
            Change::Texture => TestGame::replace_device_texture(self.random_original()?.texture()),
            Change::FreeSystemCopies => self.random_original()?.free_static_copies(),
            Change::Lights => {
                let count = self.random.usize(0..=self.lights.len());
                let effects = TestGame::effects(&self.lights[..count]);
                let mesh = self.random_mesh()?.draw_state;
                let system = self.random_system()?.draw_state;
                match self.random.u8(0..3) {
                    0 => mesh.edit(|state| state.effects = effects),
                    1 => mesh.get().effects.set(effects.get()),
                    _ => system.get().effects.set(effects.get()),
                }
            }
            Change::AddMesh => {
                let access = self
                    .random
                    .choice([TestGame::STATIC_ACCESS, TestGame::DYNAMIC_ACCESS])?;
                let mut mesh = game.mesh_with_access(access);
                if self.random.bool() {
                    mesh = game.with_file_shader(mesh);
                }
                self.fixture.meshes.insert(mesh.node, mesh);
                self.attach(mesh.node);
            }
            Change::EditLight => {
                let light = self.random.choice(self.lights)?;
                let position = self.random_point().to_array();
                light.edit(|light| {
                    light.is_on = self.random.u8(0..2);
                    light.dimmer = self.random.f32();
                    light.position = position;
                });
            }
            Change::TurnMap => {
                let transform = self.random_mesh()?.texture_transform;
                let row = array::from_fn(|_| self.random.f32());
                transform.edit(|transform| {
                    transform.rows[0] = row;
                    transform.angle = self.random.f32();
                    transform.is_dirty = self.random.u8(0..2);
                });
            }
            Change::Opacity => {
                let inputs = self.random_mesh()?.file_inputs?;
                let layout = &game.engine.extra_data.float;
                layout.set(inputs.opacity, self.random.f32());
            }
            Change::SortSettings => {
                let mesh = self.random_mesh()?;
                let properties = mesh.properties.get();
                let changes = [(); 2].map(|()| self.random.u16(0..2));
                (properties.depth).edit(|depth| depth.flags ^= changes[0] << 1);
                (properties.alpha).edit(|alpha| alpha.flags ^= changes[1]);
                game.remove_rank(&mesh);
            }
            Change::AddSystem => {
                if self.fixture.particle_systems.len() == 4 {
                    return None;
                }
                let (has_rotations, seed) = (self.random.bool(), self.random.u64(..));
                let root = game.root.get();
                self.fixture.add_particles(root, has_rotations, seed);
            }
            Change::SystemFog => {
                let depth = self.random.f32();
                let properties = self.random_system()?.draw_state.get().properties;
                properties.get().fog.edit(|fog| fog.depth = depth);
            }
            Change::HideMaster => {
                let masters = self.random_system()?.masters;
                game.set_hidden(self.random.choice(masters)?.root, self.random.bool());
            }
            Change::ReuseNode => self.reuse_memory()?,
        }
        println!("{change:?}");
        self.made_changes.insert(change);
        Some(())
    }

    /// Makes a new node in the memory of a detached one.
    fn reuse_memory(&mut self) -> Option<()> {
        let game = self.game;
        let subtree = self.random.choice(self.detached.clone())?;
        let freed = game.subtree(subtree);
        if (self.figures.iter()).any(|figure| freed.contains(&figure.root)) {
            return None;
        }
        for node in &freed {
            if let Some(mesh) = self.fixture.meshes.remove(node) {
                game.delete_buffers(&mesh);
            }
            if let Some(particles) = self.fixture.particle_systems.remove(node) {
                particles.delete();
            }
        }
        game.free(subtree);
        self.animated_nodes.retain(|node| !freed.contains(node));
        game.init_node(subtree, "NiNode");
        self.fixture.add_mesh(subtree);
        self.attach(subtree);
        Some(())
    }

    /// Makes changes in frames of any speed, with a mirror that is often late.
    fn run(&mut self) {
        for _ in 0..self.random.usize(5..40) {
            for _ in 0..self.random.usize(0..4) {
                let changes = self.random.choice([Change::IMMEDIATE, Change::DELAYED]);
                self.apply_change(changes.unwrap());
            }
            let step = self.random.choice([2, 10, 40, 200]).unwrap();
            TestClock::set_step(Duration::from_micros(step));
            let systems = self.fixture.particle_systems.values_mut();
            systems.for_each(TestParticleSystem::show_random);
            if self.random.u8(0..30) == 0 {
                self.fixture.loop_id += 1;
                self.compared_meshes.clear();
                self.reports.clear();
            }
            self.fixture.update().unwrap();
            if self.random.u8(0..4) == 0 {
                self.apply_change(Change::IMMEDIATE);
            }
            let split = self.fixture.split();
            if self.random.bool() {
                self.fixture.deliver();
            }
            if let Ok(split) = split {
                self.fixture.check_split(&split);
                self.change_owners(&split);
            }
        }
    }

    /// Checks that a frame that is not late shows a change at once, except for meshes that are not sent yet.
    fn check_change(&mut self) {
        let is_fast = self.random.bool();
        let step = if is_fast { 2 } else { 40 };
        TestClock::set_step(Duration::from_micros(step));
        self.apply_change(Change::IMMEDIATE);
        let systems = self.fixture.particle_systems.values_mut();
        systems.for_each(TestParticleSystem::show_random);
        self.fixture.run_frame();
        match self.fixture.split() {
            Ok(split) => {
                self.fixture.check_split(&split);
                let check = self.fixture.compare_plan();
                assert_matches!(check, Ok(()) | Err(Mismatch::Waiting));
                self.change_owners(&split);
            }
            Err(reason) => assert_matches!(reason, WorldFallback::OutOfTime(_) if !is_fast),
        }
    }

    /// Checks our units of the frame, compares its draws and applies any of the reports.
    fn change_owners(&mut self, split: &WorldSplit) {
        self.was_ever_ours |= !split.ours.is_empty();
        let plan = self.fixture.plan.as_ref();
        if plan.is_some_and(|plan| plan.number == split.frame.number) {
            let report = self.compare_draws(split);
            self.reports.push(report);
        }
        if self.random.bool() && !self.reports.is_empty() {
            let index = self.random.usize(0..self.reports.len());
            let report = self.reports.swap_remove(index);
            self.fixture.apply_ownership_changes(&report);
            let compared = report.changes.iter().filter_map(|change| match change {
                OwnershipChange::MeshVerified(mesh) => Some(*mesh),
                _ => None,
            });
            self.compared_meshes.extend(compared);
        }
    }

    /// Reports each unit of the frame as right or wrong at random, and checks that all meshes of ours
    /// were compared before.
    fn compare_draws(&mut self, split: &WorldSplit) -> OwnershipChanges {
        let (mut changes, mut units) = (vec![], IndexMap::new());
        for (id, draw) in self.fixture.planned_draws() {
            let (unit, mesh) = (id.unit, draw.mesh.into());
            assert!(
                self.compared_meshes.contains(&mesh) || !split.ours.contains(&unit),
                "we draw {id:?}, which nobody has compared"
            );
            let is_equal = units.entry(unit);
            if *is_equal.or_insert_with(|| self.random.u8(0..8) != 0) {
                changes.push(OwnershipChange::MeshVerified(mesh));
            }
        }
        changes.extend(units.into_iter().map(|(unit, is_equal)| {
            if is_equal {
                OwnershipChange::UnitVerified(unit)
            } else {
                OwnershipChange::Returned(unit)
            }
        }));
        let frame = split.frame;
        OwnershipChanges { frame, changes }
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn mirror_matches_game_after_random_changes() {
    const BUFFERS_OF_LAST_READ_MESH: usize = 2;
    let mut made_changes = HashSet::new();
    for seed in 0..10 {
        println!("seed {seed}");
        let mut scene = RandomScene::new(seed);
        for _ in 0..10 {
            scene.run();
            scene.fixture.run_until_synced();
            (0..10).for_each(|_| scene.check_change());
        }

        assert!(scene.was_ever_ours);
        made_changes.extend(scene.made_changes);
        let (mut fixture, game) = (scene.fixture, scene.game);
        let mut copies = vec![];
        for (_, mesh) in fixture.meshes.drain() {
            let buffers = [mesh.vertices, mesh.indices].into_iter();
            let buffer_copies = buffers.filter_map(|buffer| BufferCopies::get(buffer).ok());
            copies.extend(buffer_copies.map(|copy| Arc::downgrade(&copy)));
            game.delete_buffers(&mesh);
        }
        for (_, particles) in fixture.particle_systems.drain() {
            particles.delete();
        }
        game.set_objects(&[]);
        game.root.set(game.node("NiNode"));
        TestClock::set_step(TestClock::NORMAL);
        fixture.run_until(|fixture| {
            let used_copies = copies.iter().filter(|copy| copy.strong_count() > 0);
            fixture.extractor.meshes.counts() == [0; 2]
                && used_copies.count() <= BUFFERS_OF_LAST_READ_MESH
        });
        assert_eq!(fixture.extractor.lost_snapshots, 0);
    }
    let all_changes = [Change::IMMEDIATE, Change::DELAYED].concat();
    assert_eq!(made_changes, HashSet::from_iter(all_changes));
}
