//! The steps of a frame, from the particles that the game completes to the split of the world.

mod background;

use super::{
    ExtractError,
    buffer_copies::BufferCopies,
    clock::{Clock, WorkTimer},
    context::ExtractContext,
    edit_lock::EditLock,
    edits::EditQueue,
    error::{FrameError, Interrupt, LoggedKinds},
    meshes::MeshTracker,
    scene::{FigureTracker, SceneTracker, SceneView},
    view::{WorldView, WorldViewCall},
};
use crate::{
    FrustumPlanes, Simulation,
    stream::{Epoch, Frame, MirrorFailed, NodeId, StreamSender},
    world_split::{FrameId, OwnershipChanges, UpdatePart, WorldFallback},
};
use background::BackgroundTask;
use p101_engine::abi::Node;
use p101_hooks::{Game, GameMemory};
use std::{mem::replace, thread::Thread, time::Duration};

/// The search for the particle systems in view, whose simulations the game completes before the update.
#[derive(Clone, Copy)]
struct ParticleSearch {
    frustum: FrustumPlanes,
    /// Runs from the end of [`Extractor::begin_particle_search`].
    timer: WorkTimer,
}

/// Reads the scene once a frame and sends what changed. Holds all that it remembers between frames.
pub(crate) struct Extractor {
    clock: Clock,
    edits: EditQueue,
    pub scene: SceneTracker,
    pub figures: FigureTracker,
    pub meshes: MeshTracker,
    pub stream: StreamSender,
    mirror_thread: Thread,
    /// In the order of their turns.
    background_tasks: [BackgroundTask; BackgroundTask::ALL.len()],
    particle_search: Option<ParticleSearch>,
    /// The planes of the last frame until that is split, or the reason why the game draws the world.
    frame_to_split: Result<FrustumPlanes, WorldFallback>,
    /// Earliest start of the next snapshot after a loss, on the `clock`.
    next_snapshot_at: Option<Duration>,
    pub lost_snapshots: u32,
    logged_errors: LoggedKinds<ExtractError>,
}

/// Its raw pointers are addresses that only `GameMemory` reads, or that are only prefetched.
unsafe impl Send for Extractor {}

impl Extractor {
    /// Time for the edits and for reading a new snapshot, from the start of the update or of
    /// [`Self::begin_particle_search`]. The next update goes on with what is left.
    pub const SNAPSHOT_BUDGET: Duration = Duration::from_micros(1500);
    /// Time for the simulations that the game completes early, from the end of
    /// [`Self::begin_particle_search`]. The game draws the systems that are left.
    pub const PARTICLE_BUDGET: Duration = Duration::from_millis(1);
    /// Time from the start of the update for all that a frame needs. The game draws a frame that takes
    /// longer.
    pub const FRAME_BUDGET: Duration = Duration::from_millis(4);
    /// Time from the start of the update for reading changed animated meshes again and for the background
    /// tasks.
    const BACKGROUND_BUDGET: Duration = Duration::from_micros(300);
    /// Time that reading animated meshes again and the background tasks each get at least, even in a late update.
    pub const MIN_BACKGROUND_BUDGET: Duration = Duration::from_micros(100);
    /// A snapshot that is lost within this time after its earliest start delays the next one by as much.
    pub const SNAPSHOT_PAUSE: Duration = Duration::from_secs(5);

    pub fn new(
        clock: Clock,
        edits: EditQueue,
        stream: StreamSender,
        mirror_thread: Thread,
    ) -> Self {
        Self {
            clock,
            edits,
            scene: SceneTracker::new(),
            figures: FigureTracker::new(),
            meshes: MeshTracker::new(),
            stream,
            mirror_thread,
            background_tasks: BackgroundTask::ALL,
            particle_search: None,
            frame_to_split: Err(WorldFallback::NoSnapshot),
            next_snapshot_at: None,
            lost_snapshots: 0,
            logged_errors: LoggedKinds::new(),
        }
    }

    /// Starts the search for the particle systems in view. Applies the edits first, so that no system is missed.
    /// If that fails, the game draws all particle systems.
    pub fn begin_particle_search(&mut self, game: Game<'_>, call: WorldViewCall) {
        self.particle_search = None;
        self.scene.particles.begin_frame();
        self.notice_mirror_failure();
        if !self.has_snapshot() || self.scene.particles.is_empty() {
            return;
        }
        let timer = WorkTimer::start(self.clock);
        let begun = EditLock::read(game, |game| {
            let view = call.read_view(game)?;
            let budget = timer.budget(Self::SNAPSHOT_BUDGET);
            let context = &mut ExtractContext::new(game, &mut self.stream, budget);
            UpdatePart::Edits.check(self.scene.apply_edits(context, &mut self.edits, call.root))?;
            Ok(ParticleSearch {
                frustum: view.frustum,
                timer: WorkTimer::start(self.clock),
            })
        });
        match begun {
            Ok(search) => self.particle_search = Some(search),
            Err(FrameError::DrawnByGame(_)) => {}
            Err(FrameError::Failed(error)) => self.lose_snapshot(error),
        }
    }

    pub fn next_simulation(&mut self, game: Game<'_>) -> Option<Simulation> {
        let ParticleSearch { frustum, timer } = self.particle_search?;
        let mut budget = timer.budget(Self::PARTICLE_BUDGET);
        let next = self.with_unedited_scene(game, &frustum, |scene, view| {
            Ok(scene.next_simulation(view, &mut budget)?)
        });
        let next = next.ok().flatten();
        if next.is_none() {
            self.particle_search = None;
        }
        next
    }

    /// Reads the scene and sends what changed, also if the game has to draw this frame. An error has
    /// already lost the snapshot when it is returned. Only the tests look at it.
    pub fn update(&mut self, game: Game<'_>, call: WorldViewCall) -> Result<(), ExtractError> {
        let timer = WorkTimer::start(self.clock);
        let updated = EditLock::read(game, |game| self.update_scene(game, timer, call));
        let result = match updated {
            Err(FrameError::Failed(error)) => Err(error),
            Err(FrameError::DrawnByGame(fallback)) => {
                self.frame_to_split = Err(fallback);
                self.send_batch()
            }
            Ok(()) => self.send_batch(),
        };
        if let Err(error) = result {
            self.lose_snapshot(error);
        }
        result
    }

    /// Reads the scene and sends the frame, which the mirror plans while the background tasks run.
    fn update_scene(
        &mut self,
        game: GameMemory<'_>,
        timer: WorkTimer,
        call: WorldViewCall,
    ) -> Result<(), FrameError> {
        self.start_snapshot_if_needed()?;
        let view = call.read_view(game)?;
        let root = self.update_tree(game, timer, call.root)?;
        self.send_frame(game, timer, &view, root)?;
        self.send_batch()?;
        Ok(self.run_background_tasks(game, timer)?)
    }

    /// Sends the records so far and wakes the mirror.
    fn send_batch(&mut self) -> Result<(), ExtractError> {
        self.stream.flush()?;
        self.mirror_thread.unpark();
        Ok(())
    }

    /// Returns whether all nodes of the snapshot were sent. Meshes may still wait.
    pub fn has_snapshot(&self) -> bool {
        self.stream.is_open() && self.scene.tree.complete_root().is_some()
    }

    /// Starts a new snapshot if the stream needs one. Fails until the mirror is done with the last one and the
    /// pause after a loss is over.
    fn start_snapshot_if_needed(&mut self) -> Result<(), WorldFallback> {
        self.notice_mirror_failure();
        if self.stream.is_open() {
            return Ok(());
        }
        let is_paused = (self.next_snapshot_at).is_some_and(|start| (self.clock)() < start);
        if is_paused || !self.stream.try_start_snapshot() {
            return Err(WorldFallback::NoSnapshot);
        }
        self.scene.clear();
        self.meshes.clear();
        self.edits.clear();
        Ok(())
    }

    /// Applies the edits and goes on reading an incomplete snapshot. Returns the root of a complete one.
    fn update_tree(
        &mut self,
        game: GameMemory<'_>,
        timer: WorkTimer,
        game_root: *mut Node,
    ) -> Result<NodeId, FrameError> {
        let scene = &mut self.scene;
        let budget = timer.budget(Self::SNAPSHOT_BUDGET);
        let context = &mut ExtractContext::new(game, &mut self.stream, budget);
        UpdatePart::Edits.check(scene.begin_update(context, &mut self.edits, game_root))?;
        if let Some(root) = scene.tree.complete_root() {
            return Ok(root.into());
        }
        scene
            .add_new_nodes(context)
            .or_else(Interrupt::ignore_timeout)?;
        let root = scene.tree.complete_root();
        let root = root.ok_or(WorldFallback::NoSnapshot)?;
        let Epoch { number } = context.stream.epoch();
        let nodes = scene.tree.len();
        tracing::info!("scene snapshot {number} is complete: {nodes} nodes");
        Ok(root.into())
    }

    /// Sends what moved and asks for a plan. A late frame gets one too, because without it the next frame
    /// is not split.
    fn send_frame(
        &mut self,
        game: GameMemory<'_>,
        timer: WorkTimer,
        view: &WorldView,
        root: NodeId,
    ) -> Result<(), ExtractError> {
        self.frame_to_split = match self.send_moving_parts(game, timer, &view.frustum) {
            Ok(()) => Ok(view.frustum),
            Err(FrameError::DrawnByGame(fallback)) => Err(fallback),
            Err(FrameError::Failed(error)) => return Err(error),
        };
        self.stream.push(&Frame {
            number: self.scene.units.next_frame,
            timestamp: timer.now().as_nanos() as u64,
            time: view.time,
            camera: view.camera,
            world_root: root,
        });
        self.scene.units.next_frame += 1;
        Ok(())
    }

    /// Sends what moved: nodes, poses, figures, animated meshes and particles. Ends at the first reason to
    /// leave the frame to the game. The next frame reads anew what is left out.
    fn send_moving_parts(
        &mut self,
        game: GameMemory<'_>,
        timer: WorkTimer,
        frustum: &FrustumPlanes,
    ) -> Result<(), FrameError> {
        let (scene, figures, meshes) = (&mut self.scene, &mut self.figures, &mut self.meshes);
        let budget = timer.budget(Self::FRAME_BUDGET);
        let context = &mut ExtractContext::new(game, &mut self.stream, budget);
        meshes.begin_update();
        UpdatePart::Nodes.check(scene.update_moving_nodes(context))?;
        if !context.stream.has_room_for_poses() {
            return Err(WorldFallback::MirrorBehind.into());
        }
        UpdatePart::Poses.check(scene.poses.update(context, frustum))?;
        UpdatePart::Figures.check(figures.update(context, scene))?;
        let reread_budget =
            timer.budget_with_min(Self::BACKGROUND_BUDGET, Self::MIN_BACKGROUND_BUDGET);
        UpdatePart::Meshes.check(meshes.update_animated(context, scene, reread_budget))?;
        UpdatePart::Particles.check(scene.send_particles(context, frustum))
    }

    /// Applies what the draw thread found out, unless it is about another snapshot or draw loop.
    pub fn apply_ownership_changes(&mut self, ownership_changes: &OwnershipChanges) {
        let frame = &ownership_changes.frame;
        if self.has_snapshot()
            && frame.epoch == self.stream.epoch()
            && frame.loop_id == self.scene.units.loop_id
        {
            self.scene.apply_ownership_changes(ownership_changes);
        }
    }

    /// Prepares the split of the frame that [`Self::update`] sent, once for each frame: returns all units to the game
    /// if the draw loop is a new one, sorts in the new units, and collects the game subtrees. Returns the id of the
    /// frame, or the reason why the game has to draw the whole world. Allocates nothing: `Units::to_world_split`
    /// then copies the lists.
    pub fn prepare_split(
        &mut self,
        game: Game<'_>,
        loop_id: u32,
    ) -> Result<FrameId, WorldFallback> {
        let frustum = replace(&mut self.frame_to_split, Err(WorldFallback::AlreadySplit))?;
        self.scene.set_loop(loop_id);
        self.scene.sort_new_units()?;
        self.with_unedited_scene(game, &frustum, |scene, view| {
            scene.collect_game_subtrees(view)
        })?;
        Ok(FrameId {
            epoch: self.stream.epoch(),
            number: self.scene.units.last_frame(),
            loop_id,
        })
    }

    /// Runs `read` if no tracked node was edited since the edits were applied. An [`ExtractError`] loses the
    /// snapshot.
    fn with_unedited_scene<T>(
        &mut self,
        game: Game<'_>,
        frustum: &FrustumPlanes,
        mut read: impl FnMut(&mut SceneTracker, SceneView<'_>) -> Result<T, FrameError>,
    ) -> Result<T, WorldFallback> {
        let (scene, edits) = (&mut self.scene, &mut self.edits);
        let result = EditLock::read(game, |game| {
            edits.check_unedited(|node| scene.tree.find_address(node).is_some())?;
            read(scene, SceneView { game, frustum })
        });
        match result {
            Ok(value) => Ok(value),
            Err(FrameError::DrawnByGame(fallback)) => Err(fallback),
            Err(FrameError::Failed(error)) => {
                self.lose_snapshot(error);
                Err(WorldFallback::SnapshotLost)
            }
        }
    }

    /// Loses the snapshot if the mirror has failed.
    fn notice_mirror_failure(&mut self) {
        if self.stream.take_receiver_failure() && self.stream.is_open() {
            self.lose_snapshot(MirrorFailed.into());
        }
    }

    /// Gives up the snapshot. The next one may start once the mirror is done with this one, and after a pause if
    /// another was lost a moment ago. While a hook was replaced, a write to a buffer may have been missed, so
    /// our copies no longer count.
    fn lose_snapshot(&mut self, error: ExtractError) {
        if let ExtractError::HookReplaced(_) = error {
            BufferCopies::forget_all();
        }
        self.stream.discard_snapshot();
        self.frame_to_split = Err(WorldFallback::NoSnapshot);
        self.lost_snapshots += 1;
        let now = (self.clock)();
        let is_lost_again =
            (self.next_snapshot_at).is_some_and(|start| now < start + Self::SNAPSHOT_PAUSE);
        self.next_snapshot_at = Some(if is_lost_again {
            now + Self::SNAPSHOT_PAUSE
        } else {
            now
        });
        if self.logged_errors.insert(&error, error.failed_read()) {
            let count = self.lost_snapshots;
            tracing::warn!(
                "scene snapshot lost ({count} so far): {error}; the game draws the world until the next is complete"
            );
        }
    }
}
