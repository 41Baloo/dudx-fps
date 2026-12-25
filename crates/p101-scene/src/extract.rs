//! Reads the scene on the game's thread and sends what changed to the mirror.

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

static EXTRACTOR: OnceLock<Mutex<Extractor>> = OnceLock::new();

/// Order in a frame: `begin_particle_search`, `next_simulation` until `None`, `update`,
/// `apply_ownership_changes`, `split_world`, then `draw_id` for each mesh that the game draws.
pub struct SceneExtraction;

impl SceneExtraction {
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

    pub fn set_edit_listener(listener: EditListener) {
        let _ = LISTENER.set(listener);
    }

    pub fn begin_particle_search(game: Game<'_>, call: WorldViewCall) {
        Self::with_extractor(game, |extractor| {
            extractor.begin_particle_search(game, call)
        });
    }

    /// Complete it at once. `None` if none is left, the time is up or the scene cannot be read now.
    pub fn next_simulation(game: Game<'_>) -> Option<Simulation> {
        Self::with_extractor(game, |extractor| extractor.next_simulation(game)).flatten()
    }

    pub fn update(game: Game<'_>, call: WorldViewCall) {
        Self::with_extractor(game, |extractor| extractor.update(game, call));
    }

    pub fn apply_ownership_changes(game: Game<'_>, ownership_changes: &OwnershipChanges) {
        Self::with_extractor(game, |extractor| {
            extractor.apply_ownership_changes(ownership_changes)
        });
    }

    pub fn split_world(game: Game<'_>, loop_id: u32) -> Result<WorldSplit, WorldFallback> {
        let split = Self::with_extractor(game, |extractor| {
            let frame = extractor.prepare_split(game, loop_id)?;
            Ok(extractor.scene.units.to_world_split(frame))
        });
        split.unwrap_or(Err(WorldFallback::NoSnapshot))
    }

    pub fn draw_id(game: Game<'_>, mesh: *mut Mesh) -> Option<DrawId> {
        Self::with_extractor(game, |extractor| extractor.scene.draw_id(mesh.cast())).flatten()
    }

    fn with_extractor<T>(_: Game<'_>, work: impl FnOnce(&mut Extractor) -> T) -> Option<T> {
        let mut extractor = EXTRACTOR.get()?.try_lock().ok()?;
        Some(work(&mut extractor))
    }
}
