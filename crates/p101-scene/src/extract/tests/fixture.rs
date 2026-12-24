use super::*;
use crate::{
    Simulation,
    extract::{
        buffer_copies::BufferCopies, edits::EditQueue, test_engine::TestObject, view::WorldViewCall,
    },
    stream::{Blob, MADE_ON_THREAD, StreamReceiver, StreamSender, TransformsChanged},
};
use p101_engine::abi::ClientObject;
use p101_hooks::{Game, HookSet, Shutdown};
use p101_mirror::{Mirror, plan::FramePlan};
use std::{
    cell::Cell,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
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
    /// Every update is late when it first looks at the time.
    pub const LATE: Duration = Extractor::FRAME_BUDGET;
    /// No update of a small scene is late, and none has time left for background work.
    pub const NO_BACKGROUND: Duration = Extractor::MIN_BACKGROUND_BUDGET;
    /// No update of a small scene is late, and each can look at the time three times during its background
    /// work.
    pub const LITTLE_BACKGROUND: Duration =
        Extractor::MIN_BACKGROUND_BUDGET.checked_div(3).unwrap();
    /// Every update does all that there is to do.
    pub const NEVER_LATE: Duration = Duration::from_nanos(1);

    pub fn now() -> Duration {
        NOW.get()
    }

    pub fn set_step(step: Duration) {
        STEP.set(step);
    }

    pub fn advance(time: Duration) {
        NOW.set(NOW.get() + time);
    }

    /// Moves on by one step and returns the time.
    fn read() -> Duration {
        Self::advance(STEP.get());
        NOW.get()
    }
}

/// A figure whose object animates its three bones.
pub struct TestFigure {
    pub object: TestObject,
    pub root: *mut Node,
    pub bones: [*mut Node; 3],
    pub mesh: TestMesh,
}

/// Why a mesh or a figure is left to the game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fallback {
    /// The engine has not picked a shader for the mesh yet.
    WaitsForShader,
    Mesh(MeshFallback),
    Figure(FigureFallback),
}

/// Makes the blob anew for the mirror, which was built with another copy of this crate.
fn to_mirror_blob(blob: &Arc<Blob>) -> Arc<p101_scene::stream::Blob> {
    use p101_scene::stream::{Blob, BlobId};
    let hash = blob.id.hash;
    Blob::with_id(BlobId { hash }, blob.bytes.clone())
}

/// The scene of a game, the extractor that reads it, and a mirror that receives the stream.
///
/// A frame is [`Self::update`], [`Self::deliver`] and [`Self::split`]. No draw thread compares our
/// draws with the game's here: a test says itself which of them are equal.
pub struct Fixture {
    pub game: &'static TestGame,
    objects: Vec<*mut ClientObject>,
    pub meshes: HashMap<*mut Node, TestMesh>,
    pub particle_systems: HashMap<*mut Node, TestParticleSystem>,
    pub extractor: Extractor,
    pub receiver: StreamReceiver,
    mirror: Mirror,
    /// What the last delivery planned, or `None` if it brought no frame.
    pub plan: Option<FramePlan>,
    /// Another number stands for a new draw loop, whose draws nobody has compared yet.
    pub loop_id: u32,
    _lock: MutexGuard<'static, ()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        BufferCopies::forget_all();
    }
}

impl Fixture {
    pub const MAX_FRAMES: usize = 4000;
    /// A check takes much longer than a frame.
    const FRAMES_PER_CHECK: usize = 20;
    /// More frames than a node has to stand still until it is no longer read in each of them.
    pub const IDLE_FRAMES: usize = 300;
    pub const NO_ROOM_FOR_MESHES: usize = 9;
    pub const NO_ROOM_FOR_POSES: usize = 12;

    /// Makes an empty scene and returns it with its game and its root. A test can have only one fixture at
    /// a time.
    pub fn new() -> (Self, &'static TestGame, *mut Node) {
        Self::with_stream(StreamSender::channel())
    }

    pub fn with_stream(
        (stream, receiver): (StreamSender, StreamReceiver),
    ) -> (Self, &'static TestGame, *mut Node) {
        static TEST_LOCK: Mutex<()> = Mutex::new(());
        static HOOKS: OnceLock<HookSet> = OnceLock::new();
        let lock = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(!Shutdown::is_requested(), "an earlier test shut us down");
        let game = TestGame::from_supported_image();
        let hooks = HOOKS.get_or_init(|| {
            let hooks = SceneExtraction::hooks(game.engine).unwrap();
            hooks.install().unwrap();
            hooks
        });
        TestClock::set_step(TestClock::NORMAL);
        let edits = EditQueue::new(hooks);
        let clock = TestClock::read;
        let extractor = Extractor::new(clock, edits, stream, thread::current());
        let fixture = Self {
            game,
            objects: vec![],
            meshes: HashMap::new(),
            particle_systems: HashMap::new(),
            extractor,
            receiver,
            mirror: Mirror::new(1),
            plan: None,
            loop_id: 7,
            _lock: lock,
        };
        (fixture, game, game.root.get())
    }

    pub fn with_mesh() -> (Self, &'static TestGame, TestMesh) {
        let (mut fixture, game, root) = Self::new();
        let mesh = fixture.add_mesh(root);
        fixture.run_until_synced();
        (fixture, game, mesh)
    }

    pub fn with_figure() -> (Self, &'static TestGame, TestFigure) {
        let (mut fixture, game, root) = Self::new();
        let figure = fixture.add_figure(root, game.mesh());
        fixture.run_until_synced();
        (fixture, game, figure)
    }

    pub fn with_particles() -> (Self, &'static TestGame, *mut Node) {
        let (mut fixture, game, root) = Self::new();
        let system = fixture.add_particles(root, true, 1);
        fixture.run_until_synced();
        (fixture, game, system)
    }

    /// Makes a mesh below the parent.
    pub fn add_mesh(&mut self, parent: *mut Node) -> TestMesh {
        self.attach_mesh(parent, self.game.mesh())
    }

    /// Attaches the mesh, which every check compares from now on.
    pub fn attach_mesh(&mut self, parent: *mut Node, mesh: TestMesh) -> TestMesh {
        self.meshes.insert(mesh.node, mesh);
        self.game.attach(parent, mesh.node);
        mesh
    }

    /// Adds a figure that wears the mesh.
    pub fn add_figure(&mut self, parent: *mut Node, mut mesh: TestMesh) -> TestFigure {
        let root = self.game.add_node(parent, "NiNode");
        let bones = [(); 3].map(|()| self.game.add_node(root, "NiNode"));
        self.game.skin(&mut mesh, root, bones);
        self.attach_mesh(root, mesh);
        let object = self.game.object_of_figure(root, &bones);
        self.objects.push(object.address);
        self.game.set_objects(&self.objects);
        TestFigure {
            object,
            root,
            bones,
            mesh,
        }
    }

    /// Adds a system that shows one particle of each master.
    pub fn add_particles(
        &mut self,
        parent: *mut Node,
        has_rotations: bool,
        seed: u64,
    ) -> *mut Node {
        let particles = TestParticleSystem::new(self.game, has_rotations, seed);
        let system = particles.node;
        self.particle_systems.insert(system, particles);
        self.game.attach(parent, system);
        system
    }

    /// Adds so many nodes that the check of all nodes in turn does not come by within a few frames.
    pub fn add_idle_nodes(&self) {
        let game = self.game;
        game.add_nodes(game.root.get(), "NiNode", 10_000);
    }

    /// Shows one new particle of each of these masters from the next frame on, instead of the old ones.
    pub fn show_particles(&mut self, system: *mut Node, masters: &[usize]) {
        let particles = self.particle_systems.get_mut(&system).unwrap();
        particles.next = Some((vec![], masters.to_vec()));
    }

    fn view_call(&self) -> WorldViewCall {
        WorldViewCall {
            camera: self.game.camera.get(),
            root: self.game.root.get(),
        }
    }

    /// Runs `work` as the game thread and fails if it allocates more than the new blobs.
    pub fn on_game_thread<T>(&mut self, work: impl FnOnce(&mut Extractor, Game<'_>) -> T) -> T {
        let extractor = &mut self.extractor;
        let made_before = MADE_ON_THREAD.get();
        let mut result = None;
        let work = |game: Game<'_>| result = Some(work(extractor, game));
        let counts = allocation_counter::measure(|| unsafe { Game::run_as_game_thread(work) });
        let made_count = MADE_ON_THREAD.get() - made_before;
        assert!(counts.count_total <= 2 * made_count, "{counts:?}");
        result.unwrap()
    }

    /// Runs `work` and fails if it takes longer than the budget.
    fn run_in_time<T>(&mut self, budget: Duration, work: impl FnOnce(&mut Self) -> T) -> T {
        /// The most readings of the clock that no budget counts, those of an update: the start, the late
        /// check, the timestamp, the time of the frame, the start and the late check of the background
        /// tasks, and the end.
        const OTHER_READINGS: u32 = 7;
        let start = TestClock::now();
        let result = work(self);
        let spent = TestClock::now() - start;
        assert!(
            spent <= budget + OTHER_READINGS * STEP.get(),
            "the work takes {spent:?}, its budget is {budget:?}"
        );
        result
    }

    pub fn begin_particle_search(&mut self) {
        let call = self.view_call();
        self.on_game_thread(|extractor, game| extractor.begin_particle_search(game, call));
    }

    pub fn next_simulation(&mut self) -> Option<Simulation> {
        self.on_game_thread(|extractor, game| extractor.next_simulation(game))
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
                    particle.mesh.set_shader_picked(true);
                }
            }
        }
    }

    fn complete_simulations(&mut self) {
        let budget = Extractor::SNAPSHOT_BUDGET + Extractor::PARTICLE_BUDGET;
        self.run_in_time(budget, |fixture| {
            fixture.begin_particle_search();
            while let Some(simulation) = fixture.next_simulation() {
                if let Some(particles) = fixture.particle_systems.get_mut(&simulation.system) {
                    particles.complete_simulation();
                }
            }
        });
    }

    /// Runs the simulations, then reads the scene and sends the changes. Fails if the snapshot was lost.
    pub fn update(&mut self) -> Result<(), ExtractError> {
        self.imitate_game_draws();
        self.complete_simulations();
        let call = self.view_call();
        let budget = Extractor::FRAME_BUDGET + Extractor::MIN_BACKGROUND_BUDGET;
        self.run_in_time(budget, |fixture| {
            fixture.on_game_thread(|extractor, game| extractor.update(game, call))
        })
    }

    /// Makes the batch so large that new nodes and meshes wait for the next update.
    pub fn fill_batch(&mut self) {
        let stream = &mut self.extractor.stream;
        while !stream.is_batch_large() {
            stream.push(&TransformsChanged { transforms: &[] });
        }
    }

    /// Fills a part of the queue: with [`Self::NO_ROOM_FOR_MESHES`] half of it, with
    /// [`Self::NO_ROOM_FOR_POSES`] three quarters.
    pub fn fill_queue(&mut self, batch_count: usize) {
        for _ in 0..batch_count {
            self.fill_batch();
            self.extractor.stream.flush().unwrap();
        }
    }

    /// Lets the mirror plan the newest frame.
    pub fn deliver(&mut self) {
        let mirror = &mut self.mirror;
        self.receiver.drain_into(|records, blobs| {
            mirror.receive_blobs(blobs.map(|blob| to_mirror_blob(&blob)));
            records.into_iter().for_each(|part| mirror.receive(part));
            Ok(())
        });
        self.plan = mirror.advance().unwrap();
    }

    /// Checks what a new mirror plans with the records.
    pub fn replay(&mut self, records: &[u8], blobs: &[Arc<Blob>]) {
        self.mirror = Mirror::new(1);
        self.mirror.receive_blobs(blobs.iter().map(to_mirror_blob));
        self.mirror.receive(records);
        self.plan = self.mirror.advance().unwrap();
        self.compare_plan().unwrap();
    }

    /// Decides who draws what in the frame of the last update.
    pub fn split(&mut self) -> Result<WorldSplit, WorldFallback> {
        let loop_id = self.loop_id;
        let frame =
            self.on_game_thread(|extractor, game| extractor.prepare_split(game, loop_id))?;
        Ok(self.extractor.scene.units.to_world_split(frame))
    }

    /// Runs a frame without its split. Fails if the snapshot was lost.
    pub fn try_frame(&mut self) -> Result<(), ExtractError> {
        let result = self.update();
        self.deliver();
        result
    }

    /// Runs a frame without its split.
    #[track_caller]
    pub fn run_frame(&mut self) {
        self.try_frame().unwrap();
    }

    /// Runs a frame and checks that its plan already shows all changes.
    #[track_caller]
    pub fn check_next_frame(&mut self) {
        self.run_frame();
        self.compare_plan().unwrap();
    }

    #[track_caller]
    pub fn run_frames(&mut self, count: usize) {
        for _ in 0..count {
            self.run_frame();
        }
    }

    /// Runs a frame and returns its split.
    #[track_caller]
    pub fn next_split(&mut self) -> WorldSplit {
        self.run_frame();
        self.split().unwrap()
    }

    #[track_caller]
    pub fn next_game_subtrees(&mut self) -> Vec<*mut Node> {
        self.next_split().game_subtrees
    }

    #[track_caller]
    pub fn run_until(&mut self, mut is_met: impl FnMut(&Self) -> bool) {
        for _ in 0..Self::MAX_FRAMES {
            if is_met(self) {
                return;
            }
            self.run_frame();
        }
        panic!("condition never met, {}", self.state());
    }

    /// Runs frames until the plan and the split match the game's scene, and panics if they never do.
    /// Brings back [`TestClock::NORMAL`] and waits so long that the last error no longer counts.
    #[track_caller]
    pub fn run_until_synced(&mut self) {
        TestClock::set_step(TestClock::NORMAL);
        TestClock::advance(2 * Extractor::SNAPSHOT_PAUSE);
        let mut last_split = Ok(());
        for frame in 1..=Self::MAX_FRAMES {
            self.run_frame();
            let split = self.split();
            if frame % Self::FRAMES_PER_CHECK == 0 {
                let check = split.map(|split| self.check_split(&split));
                if check.is_ok() && self.compare_plan().is_ok() {
                    return;
                }
                last_split = check;
            }
        }
        panic!("never synced, split: {last_split:?}, {}", self.state());
    }

    /// Describes for a failure how the plan differs and what is left to the game.
    fn state(&self) -> String {
        format!(
            "plan: {:?}, left to the game: {:?}",
            self.compare_plan(),
            self.fallbacks()
        )
    }

    #[track_caller]
    pub fn run_until_error(&mut self) -> ExtractError {
        let error = (0..Self::MAX_FRAMES).find_map(|_| self.try_frame().err());
        error.expect("the extraction never fails")
    }

    /// Reports the same about each of these nodes, as found by comparing the draws of this frame.
    pub fn change_owner(
        &mut self,
        frame: FrameId,
        nodes: &[*mut Node],
        change: impl Fn(NodeId) -> OwnershipChange,
    ) {
        let nodes = nodes.iter().map(|node| self.id(*node).unwrap());
        let changes = nodes.map(change).collect();
        self.apply_ownership_changes(&OwnershipChanges { frame, changes });
    }

    pub fn apply_ownership_changes(&mut self, changes: &OwnershipChanges) {
        self.on_game_thread(|extractor, _| extractor.apply_ownership_changes(changes));
    }

    /// Reports that the draws of these meshes and of this unit were equal to the game's in this frame.
    pub fn verify_meshes(&mut self, frame: FrameId, unit: *mut Node, meshes: &[*mut Node]) {
        self.change_owner(frame, meshes, OwnershipChange::MeshVerified);
        self.change_owner(frame, &[unit], OwnershipChange::UnitVerified);
    }

    /// Reports that all draws of the unit were equal to the game's in this frame.
    pub fn verify(&mut self, frame: FrameId, unit: *mut Node) {
        let particles = self.particle_systems.get(&unit);
        let masters = particles.map(|it| it.masters.map(|master| master.mesh.node));
        let masters: Vec<_> = masters.into_iter().flatten().collect();
        self.verify_meshes(frame, unit, &masters);
    }

    /// Runs a frame and reports its draws of the unit as right, so that the unit becomes ours. Returns the
    /// frame.
    #[track_caller]
    pub fn give_to_us(&mut self, unit: *mut Node) -> FrameId {
        let frame = self.next_split().frame;
        self.verify(frame, unit);
        assert!(self.is_ours(unit));
        frame
    }

    /// Makes the only unit of the scene ours, changes something and checks that the very next frame leaves
    /// the unit to the game, also after a comparison from before the change. Returns that frame.
    #[track_caller]
    pub fn check_return(&mut self, unit: *mut Node, change: impl FnOnce()) -> FrameId {
        self.give_to_us(unit);
        let before = self.next_split();
        assert_eq!(before.game_subtrees, []);
        assert_ne!(self.planned_draws().count(), 0);
        change();
        let after = self.next_split();
        assert_eq!(after.game_subtrees, [unit]);
        self.verify(before.frame, unit);
        assert!(
            !self.is_ours(unit),
            "a comparison from before the change must not count"
        );
        after.frame
    }

    /// Returns why we cannot draw the meshes and figures that are left to the game.
    pub fn fallbacks(&self) -> Vec<Fallback> {
        let extractor = &self.extractor;
        let waiting = self.meshes.keys();
        let waiting = waiting.filter(|mesh| extractor.scene.waits_for_shader(**mesh));
        let waiting = waiting.map(|_| Fallback::WaitsForShader);
        let of_meshes = extractor.meshes.fallbacks().map(Fallback::Mesh);
        let of_figures = extractor.scene.tree.figure_fallbacks();
        let of_figures = of_figures.map(Fallback::Figure);
        waiting.chain(of_meshes).chain(of_figures).collect()
    }

    pub fn is_ours(&self, node: *mut Node) -> bool {
        self.extractor.scene.is_drawn_by_us(node)
    }

    pub fn id(&self, node: *mut Node) -> Option<NodeId> {
        let tree = &self.extractor.scene.tree;
        tree.find_complete(node).map(NodeId::from)
    }
}
