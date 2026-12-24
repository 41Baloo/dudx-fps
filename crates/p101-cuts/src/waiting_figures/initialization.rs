//! The initialization of a figure's animations, in slices. *The game's function* is always
//! `initialize_animations` here. It runs on a stack of its own and pauses in the two hooks below:
//! before it binds a sequence if the slice is over, and always before the figure enters the scene.
//! During a pause the rest of the game sees no manager, and a hidden figure stays hidden.

#[cfg(test)]
mod tests;

use super::{
    CUT,
    pending_part::{PendingPart, StrongPart},
    shared_ptr::{StrongPtr, WeakPtr},
};
use crate::cut::CutError;
use corosensei::{Coroutine, CoroutineResult, Yielder, stack::DefaultStack};
use p101_engine::abi::{ActorManager, Body, FileRequest, Node, RenderBehavior, SequenceNames};
use p101_hooks::{Decision, Game, hook_site};
use std::{
    cell::Cell,
    ffi::c_void,
    mem::ManuallyDrop,
    ptr::null_mut,
    time::{Duration, Instant},
};

thread_local! {
    /// The slice in which the game's function runs, or `None` while it cannot pause. Set on the
    /// function's own stack, and cleared by [`Initialization::run_slice`].
    static CURRENT_SLICE: Cell<Option<Slice>> = const { Cell::new(None) };
}

hook_site!(
    pub(super) AddSequenceName(names: *mut SequenceNames) -> *mut c_void,
    game before Initialization::before_add_sequence_name
);
hook_site!(
    pub(super) EnterScene(body: *mut Body),
    game before Initialization::before_enter_scene
);

/// The game's function, which gets the end of each slice and yields what it does in the next one.
type Call = Coroutine<Instant, Stage, ()>;

/// What the game's function does in a slice.
enum Stage {
    BindSequences,
    EnterScene,
}

#[derive(Clone, Copy)]
struct Slice {
    /// Lives on the stack of the game's function, whose hooks alone use it.
    yielder: *const Yielder<Instant, Stage>,
    end: Instant,
}

impl Slice {
    /// Pauses the game's function and returns the next slice when that begins.
    fn pause(self, next: Stage) -> Self {
        let end = unsafe { (*self.yielder).suspend(next) };
        Self { end, ..self }
    }
}

/// A figure whose loaded animations are not initialized yet, and the behavior that will play them.
struct UnfinishedFigure {
    /// Dropped before the figure, to which it points.
    behavior: StrongPtr<RenderBehavior>,
    part: StrongPart,
}

impl UnfinishedFigure {
    /// Returns whether the behavior still belongs to the figure and has no manager, which it gets
    /// with the initialization.
    fn needs_initialization(&self, game: Game<'_>) -> Result<bool, CutError> {
        let layout = &game.engine().render_behavior;
        let behavior = self.behavior.object();
        Ok(game.read_field(&layout.body, behavior)? == self.part.body()
            && game.read_field(&layout.actor_manager, behavior)?.is_null())
    }

    /// Returns the root of the figure, or `None` if its animations are not loaded, are initialized
    /// already or the game rebuilds it anyway. The default animations count only if no file is on
    /// its way. Otherwise the game initializes the requested ones when they are loaded.
    fn loaded_root(&self, game: Game<'_>) -> Result<Option<*mut Node>, CutError> {
        if !self.needs_initialization(game)? {
            return Ok(None);
        }
        let (body, behavior) = (self.part.body(), self.behavior.object());
        let layout = &game.engine().figure_building;
        let state = game.read_field(&layout.request_state, behavior)?;
        let is_loading = [FileRequest::DOWNLOADING, FileRequest::LOADING].contains(&state);
        let [requested, default] = &layout.loaded_animations;
        let is_loaded = game.read_field(requested, behavior)? != 0
            || (!is_loading && game.read_field(default, behavior)? != 0);
        let root = game.root_node(body)?;
        let needs_rebuild = game.read_field(&layout.needs_rebuild, body)? != 0;
        Ok((is_loaded && !root.is_null() && !needs_rebuild).then_some(root))
    }

    /// Ends our part and releases the figure, which the game rebuilds if it has changed meanwhile.
    fn release(self, game: Game<'_>) {
        drop(self.behavior);
        self.part.complete_if_changed(game);
    }
}

/// The game's initialization of a figure, on a stack of its own so that it can pause. An exception
/// that leaves the game's function ends the process, because none can cross to another stack.
pub(super) struct Initialization {
    figure: UnfinishedFigure,
    /// Kept alive by the paused function, which holds a reference to it.
    root: *mut Node,
    /// The manager that the function has made but not finished, or null if it has none yet.
    manager: *mut ActorManager,
    /// What the running slice does, or the next one during a pause.
    stage: Stage,
    /// Dropping a paused call would unwind the game's function. One that we give up is leaked.
    call: ManuallyDrop<Call>,
}

impl Initialization {
    const SLICE_TIME: Duration = Duration::from_micros(500);
    /// Bytes, as many as the game's thread has.
    const STACK_SIZE: usize = 1 << 20;

    /// Returns the initialization, ready for its first slice, or `None` if there is nothing for us
    /// to initialize or the figure cannot be read. If there is no memory for a stack, the game
    /// initializes the animations at once.
    pub fn prepare(
        game: Game<'_>,
        part: PendingPart,
        behavior: WeakPtr<RenderBehavior>,
    ) -> Option<Self> {
        let part = part.upgrade(game)?;
        let Some(behavior) = behavior.upgrade() else {
            part.complete_if_changed(game);
            return None;
        };
        let figure = UnfinishedFigure { behavior, part };
        let Some(root) = CUT.run(|| figure.loaded_root(game)) else {
            figure.release(game);
            return None;
        };
        let behavior = figure.behavior.object();
        let initialize = game
            .engine()
            .map(|e| &e.figure_building.initialize_animations)
            .function();
        let Ok(stack) = DefaultStack::new(Self::STACK_SIZE) else {
            CUT.log_failure(CutError::NoStack);
            unsafe { initialize(behavior) };
            figure.release(game);
            return None;
        };
        let call = Call::with_stack(stack, move |yielder, end| {
            CURRENT_SLICE.set(Some(Slice { yielder, end }));
            unsafe { initialize(behavior) };
        });
        Some(Self {
            figure,
            root,
            manager: null_mut(),
            stage: Stage::BindSequences,
            call: ManuallyDrop::new(call),
        })
    }

    /// Returns whether the game's function runs in a slice and can still pause.
    pub fn can_pause() -> bool {
        CURRENT_SLICE.get().is_some()
    }

    pub fn is_of(&self, body: *mut Body, behavior: *mut RenderBehavior) -> bool {
        self.figure.part.body() == body && self.figure.behavior.object() == behavior
    }

    /// Runs one slice and returns the rest, or `None` after the last one or if the figure no longer
    /// needs it. Also gives up a figure that cannot be read, because the game's function would use
    /// the same memory without a check.
    pub fn run_slice(mut self, game: Game<'_>) -> Option<Self> {
        if let Some(hidden_flag) = CUT.run(|| self.begin_slice(game)) {
            let result = self.call.resume(Instant::now() + Self::SLICE_TIME);
            CURRENT_SLICE.set(None);
            if let CoroutineResult::Yield(stage) = result {
                self.stage = stage;
                CUT.run(|| self.end_slice(game, hidden_flag));
                return Some(self);
            }
        }
        if !self.call.started() || self.call.done() {
            drop(ManuallyDrop::into_inner(self.call));
        }
        self.figure.release(game);
        None
    }

    /// Gives the game's function its manager, and a visible figure while it binds, as it has
    /// without us. Returns the flag that this has cleared, [`Node::HIDDEN`] or 0, or `None` if the
    /// figure no longer needs the slice.
    fn begin_slice(&self, game: Game<'_>) -> Result<Option<u16>, CutError> {
        if !self.figure.needs_initialization(game)? {
            return Ok(None);
        }
        let engine = game.engine();
        let manager_field = &engine.render_behavior.actor_manager;
        let flags_field = &engine.node.flags;
        let old_flags = game.read_field(flags_field, self.root)?;
        let hidden_flag = match self.stage {
            Stage::BindSequences => old_flags & Node::HIDDEN,
            Stage::EnterScene => 0,
        };
        unsafe {
            game.write_field(flags_field, self.root, old_flags & !hidden_flag)?;
            game.write_field(manager_field, self.figure.behavior.object(), self.manager)?;
        }
        Ok(Some(hidden_flag))
    }

    /// Takes the unfinished manager back and hides the figure again if it was hidden, for the rest
    /// of the game. If this fails, the next slice gives the figure up.
    fn end_slice(&mut self, game: Game<'_>, hidden_flag: u16) -> Result<(), CutError> {
        let engine = game.engine();
        let manager_field = &engine.render_behavior.actor_manager;
        let flags_field = &engine.node.flags;
        let behavior = self.figure.behavior.object();
        self.manager = game.read_field(manager_field, behavior)?;
        let new_flags = game.read_field(flags_field, self.root)? | hidden_flag;
        unsafe {
            game.write_field(flags_field, self.root, new_flags)?;
            game.write_field(manager_field, behavior, null_mut())?;
        }
        Ok(())
    }

    /// Pauses before the manager binds the next sequence if the slice is over.
    fn before_add_sequence_name(_: Game<'_>, _: *mut SequenceNames) -> Decision<(), *mut c_void> {
        if let Some(slice) = CURRENT_SLICE.get()
            && Instant::now() >= slice.end
        {
            CURRENT_SLICE.set(Some(slice.pause(Stage::BindSequences)));
        }
        Decision::Forward(())
    }

    /// Gives the entry into the scene a slice of its own. [`CURRENT_SLICE`] stays empty in it, so
    /// it cannot pause. A figure whose owner is gone or cannot be read does not enter, because
    /// nobody would take it out again.
    fn before_enter_scene(game: Game<'_>, body: *mut Body) -> Decision<(), ()> {
        let Some(slice) = CURRENT_SLICE.get() else {
            return Decision::Forward(());
        };
        slice.pause(Stage::EnterScene);
        let owner = &game.engine().body.owner;
        let has_owner = CUT.run(|| Ok(game.read_shared(owner, body)?.is_some()));
        Decision::skip_if(!has_owner)
    }
}
