//! The extraction: reads the scene on the game's thread and sends what changed to the mirror.

mod buffer_copies;
mod clock;
mod context;
mod edit_lock;
mod edits;
mod error;
mod extractor;
mod fallback;
mod meshes;
mod names;
mod round_robin;
mod scene;
#[cfg(feature = "testing")]
pub mod test_engine;
#[cfg(test)]
mod tests;
mod view;

pub use clock::MonotonicClock;
pub use edits::EditListener;
pub use view::WorldViewCall;

use crate::{
    Simulation,
    stream::StreamSender,
    world_split::{DrawId, OwnershipChanges, WorldFallback, WorldSplit},
};
use buffer_copies::BufferCopies;
use edits::{EditHooks, EditQueue, LISTENER};
use error::ExtractError;
use extractor::Extractor;
use p101_engine::{Engine, abi::Mesh};
use p101_hooks::{Game, HookError, HookSet, Live};
use std::{
    sync::{Mutex, OnceLock},
    thread::Thread,
};

/// The extractor, once [`SceneExtraction::start`] has made it. Only the game's thread uses it.
static EXTRACTOR: OnceLock<Mutex<Extractor>> = OnceLock::new();

/// The extraction, as the host and the cuts call it. A method that takes a [`Game`] runs on the game's thread.
///
/// The order in a frame: [`Self::begin_particle_search`], [`Self::next_simulation`] until it returns `None`,
/// [`Self::update`], [`Self::apply_ownership_changes`], [`Self::split_world`], and [`Self::draw_id`] for each
/// mesh that the game draws.
pub struct SceneExtraction;

impl SceneExtraction {
    /// Installs the hooks of the extraction. From then on [`Self::update`] fills the stream and unparks the
    /// thread of the mirror, which reads it.
    pub fn start(
        engine: Live<Engine>,
        stream: StreamSender,
        mirror_thread: Thread,
    ) -> Result<(), HookError> {
        let hooks: &'static HookSet = Box::leak(Box::new(Self::hooks(engine)?));
        let edits = EditQueue::new(hooks);
        hooks.install()?;
        let extractor = Extractor::new(MonotonicClock::now, edits, stream, mirror_thread);
        let _ = EXTRACTOR.set(Mutex::new(extractor));
        Ok(())
    }

    fn hooks(engine: Live<Engine>) -> Result<HookSet, HookError> {
        let mut hooks = HookSet::default();
        EditHooks::add_hooks(engine, &mut hooks)?;
        BufferCopies::add_hooks(engine, &mut hooks)?;
        Ok(hooks)
    }

    /// Sets the listener for every node that the game's thread or a figure walker attaches or detaches.
    /// Only the first call counts.
    pub fn set_edit_listener(listener: EditListener) {
        let _ = LISTENER.set(listener);
    }

    /// Starts the search for the particle systems in view.
    pub fn begin_particle_search(game: Game<'_>, call: WorldViewCall) {
        Self::with_extractor(game, |extractor| {
            extractor.begin_particle_search(game, call)
        });
    }

    /// Returns the simulation of the next particle system in view, which the caller has to complete at once, or
    /// `None` if none is left, the time is up or the scene cannot be read now. The game draws the systems that were
    /// not returned.
    pub fn next_simulation(game: Game<'_>) -> Option<Simulation> {
        Self::with_extractor(game, |extractor| extractor.next_simulation(game)).flatten()
    }

    /// Reads the scene and sends what changed, just before the game draws the world. An error loses the
    /// snapshot. The log names each kind of error once.
    pub fn update(game: Game<'_>, call: WorldViewCall) {
        Self::with_extractor(game, |extractor| extractor.update(game, call));
    }

    /// Applies what the draw thread found out about who can draw which unit.
    pub fn apply_ownership_changes(game: Game<'_>, ownership_changes: &OwnershipChanges) {
        Self::with_extractor(game, |extractor| {
            extractor.apply_ownership_changes(ownership_changes)
        });
    }

    /// Splits the frame that [`Self::update`] sent, or returns the reason why the game has to draw the
    /// whole world. If the draw loop is not that of the last split, all units go back to the game first.
    pub fn split_world(game: Game<'_>, loop_id: u32) -> Result<WorldSplit, WorldFallback> {
        let split = Self::with_extractor(game, |extractor| {
            let frame = extractor.prepare_split(game, loop_id)?;
            Ok(extractor.scene.units.to_world_split(frame))
        });
        split.unwrap_or(Err(WorldFallback::NoSnapshot))
    }

    /// Returns the id of the mesh's draw, or `None` if the mesh is unknown or its unit cannot be ours.
    pub fn draw_id(game: Game<'_>, mesh: *mut Mesh) -> Option<DrawId> {
        Self::with_extractor(game, |extractor| extractor.scene.draw_id(mesh.cast())).flatten()
    }

    /// Runs the work on the extractor. Returns `None` before [`Self::start`], from inside another call, or after
    /// a panic in one.
    fn with_extractor<T>(_: Game<'_>, work: impl FnOnce(&mut Extractor) -> T) -> Option<T> {
        let mut extractor = EXTRACTOR.get()?.try_lock().ok()?;
        Some(work(&mut extractor))
    }
}
