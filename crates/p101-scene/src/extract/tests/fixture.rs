use super::*;
use crate::{
    extract::{SceneExtraction, edits::EditQueue, extractor::Extractor, view::WorldViewCall},
    stream::{Blob, StreamReceiver, StreamSender},
    world_split::WorldFallback,
};
use p101_engine::abi::ClientObject;
use p101_hooks::HookSet;
use p101_mirror::{Mirror, plan::FramePlan};
use std::{
    sync::{Arc, OnceLock},
    thread,
};

thread_local! {
    static NOW: Cell<Duration> = const { Cell::new(Duration::from_nanos(1)) };
    static STEP: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// A clock that moves on by one step whenever the extractor reads it.
pub struct TestClock;

impl TestClock {
    /// So short a step that no frame of a small scene is late. Copies of buffers, a new scene and
    /// background work can still take several frames.
    pub const NORMAL: Duration = Duration::from_micros(2);

    pub fn set_step(step: Duration) {
        STEP.set(step);
    }

    fn read() -> Duration {
        NOW.set(NOW.get() + STEP.get());
        NOW.get()
    }
}

pub struct TestFigure {
    pub root: *mut Node,
    pub bones: [*mut Node; 3],
    pub mesh: TestMesh,
}

/// Makes the blob anew for the mirror, which was built with another copy of this crate.
fn to_mirror_blob(blob: &Blob) -> Arc<p101_scene::stream::Blob> {
    use p101_scene::stream::{Blob, BlobId};
    let hash = blob.id.hash;
    Blob::with_id(BlobId { hash }, blob.bytes.clone())
}

/// A frame is [`Self::update`], [`Self::deliver`] and [`Self::split`]. No draw thread compares our
/// draws with the game's here: the test says itself which of them are equal.
pub struct Fixture {
    pub game: &'static TestGame,
    objects: Vec<*mut ClientObject>,
    pub meshes: HashMap<*mut Node, TestMesh>,
    pub particle_systems: HashMap<*mut Node, TestParticleSystem>,
    pub are_particles_changing: bool,
    pub extractor: Extractor,
    receiver: StreamReceiver,
    mirror: Mirror,
    pub plan: Option<FramePlan>,
    /// Another number stands for a new draw loop, whose draws nobody has compared yet.
    pub loop_id: u32,
}

impl Fixture {
    pub fn new() -> Self {
        static HOOKS: OnceLock<HookSet> = OnceLock::new();
        let game = TestGame::new();
        let hooks = HOOKS.get_or_init(|| {
            let hooks = SceneExtraction::hooks(game.engine).unwrap();
            hooks.install().unwrap();
            hooks
        });
        let edits = EditQueue::new(hooks);
        let (stream, receiver) = StreamSender::channel();
        TestClock::set_step(TestClock::NORMAL);
        Self {
            game,
            objects: vec![],
            meshes: HashMap::new(),
            particle_systems: HashMap::new(),
            are_particles_changing: false,
            extractor: Extractor::new(TestClock::read, edits, stream, thread::current()),
            receiver,
            mirror: Mirror::new(1),
            plan: None,
            loop_id: 7,
        }
    }

    pub fn add_mesh(&mut self, parent: *mut Node) -> TestMesh {
        self.attach_mesh(parent, self.game.mesh(TestGame::STATIC_ACCESS))
    }

    fn attach_mesh(&mut self, parent: *mut Node, mesh: TestMesh) -> TestMesh {
        self.meshes.insert(mesh.node, mesh);
        self.game.attach(parent, mesh.node);
        mesh
    }

    pub fn add_figure(&mut self, parent: *mut Node) -> TestFigure {
        let mut mesh = self.game.mesh(TestGame::STATIC_ACCESS);
        let root = self.game.add_node(parent, "NiNode");
        let bones = [(); 3].map(|()| self.game.add_node(root, "NiNode"));
        self.game.skin(&mut mesh, root, bones);
        self.attach_mesh(root, mesh);
        self.add_mesh(bones[2]);
        self.objects.push(self.game.object_of_figure(root, &bones));
        self.game.set_objects(&self.objects);
        TestFigure { root, bones, mesh }
    }

    pub fn add_particles(&mut self, parent: *mut Node, seed: u64) {
        let particles = TestParticleSystem::new(self.game, seed);
        self.game.attach(parent, particles.node);
        self.particle_systems.insert(particles.node, particles);
    }

    /// Does what the game does when it draws the meshes and particles that are not ours: it ranks the
    /// meshes and picks the shaders of the particles.
    fn imitate_game_draws(&self) {
        for mesh in self.meshes.values() {
            if !self.is_ours(mesh.node) {
                self.game.assign_rank(mesh);
            }
        }
        for (system, particles) in &self.particle_systems {
            if !self.is_ours(*system) {
                for particle in &particles.particles {
                    particle.mesh.instance.edit(|instance| instance.state = 2);
                }
            }
        }
    }

    pub fn update(&mut self) {
        self.imitate_game_draws();
        let call = WorldViewCall {
            camera: self.game.camera,
            root: self.game.root.get(),
        };
        on_game_thread(|game| {
            self.extractor.begin_particle_search(game, call);
            while let Some(simulation) = self.extractor.next_simulation(game) {
                if let Some(particles) = self.particle_systems.get_mut(&simulation.system) {
                    particles.complete_simulation(self.are_particles_changing);
                }
            }
            self.extractor.update(game, call);
        });
        assert_eq!(self.extractor.lost_snapshots, 0);
    }

    pub fn deliver(&mut self) {
        let mirror = &mut self.mirror;
        self.receiver.drain_into(|records, blobs| {
            mirror.receive_blobs(blobs.map(|blob| to_mirror_blob(&blob)));
            records.into_iter().for_each(|part| mirror.receive(part));
            Ok(())
        });
        self.plan = mirror.advance().unwrap();
    }

    pub fn split(&mut self) -> Result<WorldSplit, WorldFallback> {
        let frame = on_game_thread(|game| self.extractor.prepare_split(game, self.loop_id))?;
        Ok(self.extractor.scene.units.to_world_split(frame))
    }

    pub fn run_until_synced(&mut self) {
        const FRAMES_PER_CHECK: usize = 20;
        const MAX_CHECKS: usize = 200;
        TestClock::set_step(TestClock::NORMAL);
        self.are_particles_changing = false;
        for _ in 0..MAX_CHECKS {
            let frames = (0..FRAMES_PER_CHECK).map(|_| {
                self.update();
                self.deliver();
                self.split()
            });
            if let Some(Ok(split)) = frames.last() {
                self.check_split(&split);
                if self.compare_plan().is_ok() {
                    return;
                }
            }
        }
        panic!(
            "never synced: {:?}, {:?}",
            self.split(),
            self.compare_plan()
        );
    }

    pub fn is_ours(&self, node: *mut Node) -> bool {
        self.extractor.scene.is_drawn_by_us(node)
    }

    pub fn id(&self, node: *mut Node) -> Option<NodeId> {
        let tree = &self.extractor.scene.tree;
        tree.find_complete(node).map(NodeId::from)
    }
}
