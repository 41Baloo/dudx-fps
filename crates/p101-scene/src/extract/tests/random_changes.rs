use super::{comparison::Mismatch, *};
use crate::{stream::Blob, world_split::WorldFallback};
use fastrand::Rng;
use std::{array, assert_matches, collections::HashSet};

#[derive(Clone, Copy)]
enum Change {
    Animate,
    PoseFigure,
    Detach,
    Attach,
    Reattach,
    MoveCamera,
    HideNode,
    MoveNode,
    Material,
    Vertices,
    Texture,
    FreeSystemCopies,
    Lights,
    AddMesh,
    EditLight,
    TurnMap,
    Opacity,
    SortSettings,
    AddSystem,
    SystemFog,
    HideMaster,
    ReuseNode,
}

use Change::*;

/// The very next frame has to show these.
const IMMEDIATE: &[Change] = &[Animate, PoseFigure, Detach, Attach, Reattach, MoveCamera];
/// These may take several frames to arrive.
#[rustfmt::skip]
const DELAYED: &[Change] = &[
    HideNode, MoveNode, Material, Vertices, Texture, FreeSystemCopies, Lights, AddMesh, EditLight,
    TurnMap, Opacity, SortSettings, AddSystem, SystemFog, HideMaster, ReuseNode,
];

struct RandomScene {
    fixture: Fixture,
    game: &'static TestGame,
    random: Rng,
    animated_nodes: Vec<*mut Node>,
    figures: [TestFigure; 3],
    /// They never change, and are so many that the mirror puts its nodes into several groups.
    idle_nodes: HashSet<*mut Node>,
    lights: [*mut Light; 3],
    detached: Vec<*mut Node>,
    reports: Vec<OwnershipChanges>,
    /// The meshes that were compared with the draws of the current draw loop.
    compared_meshes: HashSet<NodeId>,
    was_ever_ours: bool,
}

impl RandomScene {
    fn new(seed: u64) -> Self {
        let mut fixture = Fixture::new();
        let game = fixture.game;
        let root = game.root.get();
        let group = game.add_node(root, "NiNode");
        (game.engine.node.name).set(group, game.intern("BodyNode"));
        for class in ["NiBillboardNode", "NiLODNode", "NiSortAdjustNode"] {
            fixture.add_mesh(game.add_node(group, class));
        }
        let animated_nodes = [root, group].map(|parent| {
            fixture.add_particles(parent, seed);
            let mesh = fixture.add_mesh(parent);
            game.set_transform_controller(mesh.node);
            mesh.node
        });
        let crowd = game.add_node(root, "NiNode");
        let mut idle_nodes = HashSet::new();
        let figures = [crowd, group, crowd].map(|parent| {
            idle_nodes.extend((0..200).map(|_| game.add_node(crowd, "NiNode")));
            fixture.add_figure(parent)
        });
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
            idle_nodes,
            lights: lights.map(|kind| game.light(kind)),
            detached: vec![],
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
        nodes.retain(|node| !self.idle_nodes.contains(node) && is_wanted(self, *node));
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

    fn random_system(&mut self) -> Option<&TestParticleSystem> {
        let node =
            self.random_node_of(|scene, node| scene.fixture.particle_systems.contains_key(&node))?;
        self.fixture.particle_systems.get(&node)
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
            let parent = self.random_node_of(|scene, node| {
                scene.game.has_child_list(node) && !inside.contains(&node)
            });
            parent.unwrap()
        };
        (self.game).attach_at(parent, subtree, self.random.bool());
        self.detached.retain(|node| *node != subtree);
    }

    /// Returns `None` if the scene has nothing that it could change.
    fn apply_change(&mut self, changes: &[Change]) -> Option<()> {
        let game = self.game;
        match *self.random.choice(changes)? {
            Animate => {
                let nodes = game.walk();
                for node in self.animated_nodes.clone() {
                    if nodes.get(&node).is_some_and(|node| node.is_shown) {
                        game.move_node(node, self.random_point());
                    }
                }
            }
            PoseFigure => {
                let &TestFigure { root, bones, .. } = self.random.choice(&self.figures)?;
                if game.is_hidden(root) {
                    return None;
                }
                for node in bones.into_iter().chain([root]) {
                    game.move_node(node, self.random_point());
                }
            }
            Detach => {
                let node = self.random_node()?;
                game.detach(game.engine.node.parent.get(node), node);
                self.detached.push(node);
            }
            Attach => {
                let subtree = self.random.choice(self.detached.clone())?;
                self.attach(subtree);
            }
            Reattach => {
                let node = self.random_node()?;
                self.attach(node);
            }
            MoveCamera => {
                game.move_camera(self.random_point());
                game.set_time(self.random.f64());
            }
            HideNode => {
                let node = self.random_node()?;
                game.set_hidden(node, self.random.u8(0..3) == 0);
            }
            MoveNode => {
                let node = self.random_node()?;
                game.move_node(node, self.random_point());
            }
            Material => {
                let properties = self.random_mesh()?.properties;
                let diffuse = array::from_fn(|_| self.random.f32());
                let new = TestGame::material(diffuse, self.random.choice([0.75, 1.])?);
                TestGame::overwrite(properties.get().material);
                properties.edit(|properties| properties.material = new);
            }
            Vertices => {
                let mesh = self.random_original()?;
                let bytes = TestGame::vertex_bytes(self.random.u8(..));
                game.rewrite(mesh.vertices, &bytes);
            }
            Texture => TestGame::replace_device_texture(self.random_original()?.map.get().texture),
            FreeSystemCopies => {
                let mesh = self.random_original()?;
                for stream in [mesh.vertices, mesh.indices] {
                    if stream.get().access == TestGame::STATIC_ACCESS {
                        stream.edit(|stream| stream.system_copy = null_mut());
                    }
                }
            }
            Lights => {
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
            AddMesh => {
                let accesses = [TestGame::STATIC_ACCESS, TestGame::DYNAMIC_ACCESS];
                let mesh = game.mesh(self.random.choice(accesses)?);
                self.fixture.meshes.insert(mesh.node, mesh);
                self.attach(mesh.node);
            }
            EditLight => {
                let light = self.random.choice(self.lights)?;
                let position = self.random_point().to_array();
                light.edit(|light| {
                    light.is_on = self.random.u8(0..2);
                    light.dimmer = self.random.f32();
                    light.position = position;
                });
            }
            TurnMap => {
                let transform = self.random_mesh()?.map.get().transform;
                let row = array::from_fn(|_| self.random.f32());
                transform.edit(|transform| {
                    transform.rows[0] = row;
                    transform.angle = self.random.f32();
                    transform.is_dirty = self.random.u8(0..2);
                });
            }
            Opacity => {
                let opacity = self.random_mesh()?.opacity;
                (game.engine.extra_data.float).set(opacity, self.random.f32());
            }
            SortSettings => {
                let mesh = self.random_mesh()?;
                let properties = mesh.properties.get();
                let changes = [(); 2].map(|()| self.random.u16(0..2));
                (properties.depth).edit(|depth| depth.flags ^= changes[0] << 1);
                (properties.alpha).edit(|alpha| alpha.flags ^= changes[1]);
                game.remove_rank(&mesh);
            }
            AddSystem => {
                if self.fixture.particle_systems.len() == 4 {
                    return None;
                }
                (self.fixture).add_particles(game.root.get(), self.random.u64(..));
            }
            SystemFog => {
                let depth = self.random.f32();
                let properties = self.random_system()?.draw_state.get().properties;
                properties.get().fog.edit(|fog| fog.depth = depth);
            }
            HideMaster => {
                let masters = self.random_system()?.masters;
                game.set_hidden(self.random.choice(masters)?.root, self.random.bool());
            }
            ReuseNode => self.reuse_memory()?,
        }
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
        self.fixture.are_particles_changing = true;
        for _ in 0..self.random.usize(5..40) {
            for _ in 0..self.random.usize(0..4) {
                let changes = self.random.choice([IMMEDIATE, DELAYED]);
                self.apply_change(changes.unwrap());
            }
            let step = self.random.choice([2, 10, 40, 200]).unwrap();
            TestClock::set_step(Duration::from_micros(step));
            if self.random.u8(0..30) == 0 {
                self.fixture.loop_id += 1;
                self.compared_meshes.clear();
                self.reports.clear();
            }
            self.fixture.update();
            if self.random.u8(0..4) == 0 {
                self.apply_change(IMMEDIATE);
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
        self.fixture.are_particles_changing = true;
        self.apply_change(IMMEDIATE);
        self.fixture.update();
        self.fixture.deliver();
        match self.fixture.split() {
            Ok(split) => {
                self.fixture.check_split(&split);
                if let Err(Mismatch::Wrong(what)) = self.fixture.compare_plan() {
                    panic!("{what}");
                }
                self.change_owners(&split);
            }
            Err(reason) => assert_matches!(reason, WorldFallback::OutOfTime(_) if !is_fast),
        }
    }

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
            on_game_thread(|_| self.fixture.extractor.apply_ownership_changes(&report));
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
            let (unit, mesh) = (id.unit, to_node_id(draw.mesh));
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

    /// Changes the world while the nodes of the old one are still being removed.
    fn change_world(mut self) {
        const STOPS_REMOVAL_HALFWAY: Duration = Duration::from_micros(200);
        const SHADER_AND_LAST_MESH: usize = 2000;
        let (game, root) = (self.game, self.game.root.get());
        for child in game.child_slots(root) {
            game.detach(root, child);
        }
        TestClock::set_step(STOPS_REMOVAL_HALFWAY);
        self.fixture.update();
        game.root.set(game.node("NiNode"));
        let meshes = self.fixture.meshes.values();
        meshes.for_each(|mesh| game.delete_buffers(mesh));
        let systems = self.fixture.particle_systems.values();
        systems.for_each(TestParticleSystem::delete);
        game.set_objects(&[]);
        self.fixture.run_until_synced();
        assert!(
            Blob::used_bytes() < SHADER_AND_LAST_MESH,
            "buffers of the old world are kept"
        );
        let resources = &self.fixture.plan.as_ref().unwrap().resources;
        let mut slots = 0..1 << 13;
        assert!(slots.all(|slot| resources.geometries.get(slot).is_none()));
    }
}

#[test]
#[ignore = "run by `cargo xtask check-client FOLDER`"]
fn mirror_matches_game_after_random_changes() {
    for seed in 0..5 {
        println!("seed {seed}");
        let mut scene = RandomScene::new(seed);
        for _ in 0..10 {
            scene.run();
            scene.fixture.run_until_synced();
            for _ in 0..4 {
                scene.apply_change(DELAYED);
                scene.fixture.run_until_synced();
            }
            (0..10).for_each(|_| scene.check_change());
        }
        assert!(scene.was_ever_ours);
        scene.change_world();
    }
}
