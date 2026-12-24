//! The root of the world's scene. It gets a vtable of ours, which hands the scene's walk to
//! `parallel_walk`. The vtable also skips the update of the root's bound after each walk that
//! begins below the root, such as the own walk of a body, because the scene's walk computes the
//! bound anew. While the game updates the world, two more walks through the scene are skipped: one
//! runs the controllers a second time, the other works out flags that only the update of selected
//! nodes and the bound of a skin read.

#[cfg(test)]
mod tests;

use super::{FrameFigures, ParallelWalk, UnusedSkeletons};
use crate::cut::{Cut, CutError};
use p101_engine::{
    Engine,
    abi::{Node, Presenter, Timer},
};
use p101_hooks::{Address, Decision, Game, HookError, Live, Override, VtableCopy, hook_site};
use std::{
    ptr::null_mut,
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicPtr, Ordering::Relaxed},
    },
};

pub(super) static CUT: Cut = Cut::new("world root")
    .with_hooks(|hooks| hooks.add(|e| &e.presenter.update, UpdatePresenter::site()));

/// The vtable of the world's root. A former root keeps it.
static VTABLE: OnceLock<&'static VtableCopy> = OnceLock::new();
/// The world's root, null if the last update was that of another scene or could not be prepared.
static WORLD_ROOT: AtomicPtr<Node> = AtomicPtr::new(null_mut());
/// Whether the game is updating the world.
static IS_UPDATING: AtomicBool = AtomicBool::new(false);

hook_site!(
    UpdatePresenter(presenter: *mut Presenter, timer: *mut Timer) -> u8,
    game before WorldRoot::before_update_presenter, after WorldRoot::after_update_presenter
);
hook_site!(
    UpdateControllers(node: *mut Node, time: f32),
    any before WorldRoot::before_update_controllers
);
hook_site!(
    UpdateFlags(node: *mut Node, needs_update: *mut u8, parent_moves: u8, is_rigid: *mut u8),
    any before WorldRoot::before_update_flags
);
hook_site!(
    UpdateAncestorBounds(node: *mut Node),
    any before WorldRoot::before_update_ancestor_bounds
);

pub(super) struct WorldRoot;

impl WorldRoot {
    pub fn create_vtable(engine: Live<Engine>) -> Result<(), HookError> {
        let feature = &CUT.feature;
        let overrides = [
            Override::hook(
                engine,
                |e| &e.node.update_controllers,
                UpdateControllers::site(),
                feature,
            )?,
            Override::hook(
                engine,
                |e| &e.node.update_flags,
                UpdateFlags::site(),
                feature,
            )?,
            Override::hook(
                engine,
                |e| &e.node.update_ancestor_bounds,
                UpdateAncestorBounds::site(),
                feature,
            )?,
            ParallelWalk::root_override(engine)?,
        ];
        let _ = VTABLE.set(VtableCopy::new(engine, overrides)?);
        Ok(())
    }

    fn before_update_controllers(node: *mut Node, _: f32) -> Decision<(), ()> {
        Decision::skip_if(Self::is_updating(node))
    }

    fn before_update_flags(node: *mut Node, _: *mut u8, _: u8, _: *mut u8) -> Decision<(), ()> {
        Decision::skip_if(Self::is_updating(node))
    }

    /// Always skips the world's root, not only while the game updates the world.
    fn before_update_ancestor_bounds(node: *mut Node) -> Decision<(), ()> {
        Decision::skip_if(Self::is_world_root(node))
    }

    fn is_world_root(root: *mut Node) -> bool {
        WORLD_ROOT.load(Relaxed) == root
    }

    /// Returns whether this is the world's root and the game is updating the world.
    pub fn is_updating(root: *mut Node) -> bool {
        IS_UPDATING.load(Relaxed) && Self::is_world_root(root)
    }

    fn before_update_presenter(
        game: Game<'_>,
        presenter: *mut Presenter,
        timer: *mut Timer,
    ) -> Decision<(), u8> {
        WORLD_ROOT.store(null_mut(), Relaxed);
        CUT.run(|| Self::prepare(game, presenter, timer));
        Decision::Forward(())
    }

    /// Prepares the update of the world, or does nothing if the presenter updates another scene.
    /// Each body that is updated from now on in this frame has to do its own walk, also if a later
    /// step fails. Then at most one figure is scanned for unused skeletons, and the world's root
    /// gets our vtable.
    fn prepare(
        game: Game<'_>,
        presenter: *mut Presenter,
        timer: *mut Timer,
    ) -> Result<(), CutError> {
        if !Self::is_world_update(game, presenter, timer)? {
            return Ok(());
        }
        FrameFigures::with(FrameFigures::require_own_walks);
        let root = game.read_field(&game.engine().presenter.world_root, presenter)?;
        let Some(copy) = VTABLE.get().filter(|_| !root.is_null()) else {
            return Ok(());
        };
        if !game.read_field(&game.engine().node.parent, root)?.is_null() {
            return Err(CutError::RootHasParent);
        }
        UnusedSkeletons::scan(game, root);
        let root_vtable = game.read_vtable(root)?;
        if root_vtable != copy.vtable() && !unsafe { copy.install_on(root) } {
            return Err(CutError::UnknownVtable(Address::from_ptr(root_vtable)));
        }
        Self::begin_update(root);
        Ok(())
    }

    fn after_update_presenter(_: Game<'_>, (): (), _: u8) {
        Self::end_update();
    }

    /// Notes that the game is updating the world below this root, until [`Self::end_update`].
    pub fn begin_update(root: *mut Node) {
        WORLD_ROOT.store(root, Relaxed);
        IS_UPDATING.store(true, Relaxed);
    }

    pub fn end_update() {
        IS_UPDATING.store(false, Relaxed);
    }

    /// Returns whether this is the update of the world, that of the client's own presenter with the
    /// client's own timer.
    fn is_world_update(
        game: Game<'_>,
        presenter: *mut Presenter,
        timer: *mut Timer,
    ) -> Result<bool, CutError> {
        let client = game.client()?;
        let layout = &game.engine().client;
        Ok(layout.timer.address_in(client) == Some(timer)
            && game.read_field(&layout.presenter, client)? == presenter)
    }
}
