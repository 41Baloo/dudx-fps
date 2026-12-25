//! Runs the game's `initialize_animations` in slices, on a stack of its own, pausing in two hooks.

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

type Call = Coroutine<Instant, Stage, ()>;

enum Stage {
    BindSequences,
    EnterScene,
}

#[derive(Clone, Copy)]
struct Slice {
    /// Lives on the coroutine's stack: only the hooks that run on it may use it.
    yielder: *const Yielder<Instant, Stage>,
    end: Instant,
}

impl Slice {
    fn pause(self, next: Stage) -> Self {
        let end = unsafe { (*self.yielder).suspend(next) };
        Self { end, ..self }
    }
}

struct UnfinishedFigure {
    /// Dropped before the figure, to which it points.
    behavior: StrongPtr<RenderBehavior>,
    part: StrongPart,
}

impl UnfinishedFigure {
    fn needs_initialization(&self, game: Game<'_>) -> Result<bool, CutError> {
        let layout = &game.engine().render_behavior;
        let behavior = self.behavior.object();
        Ok(game.read_field(&layout.body, behavior)? == self.part.body()
            && game.read_field(&layout.actor_manager, behavior)?.is_null())
    }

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

    fn release(self, game: Game<'_>) {
        drop(self.behavior);
        self.part.complete_if_changed(game);
    }
}

pub(super) struct Initialization {
    figure: UnfinishedFigure,
    /// Kept alive by the paused call, which holds a reference to it.
    root: *mut Node,
    manager: *mut ActorManager,
    stage: Stage,
    /// Dropping a paused call would unwind the game's function. One that we give up is leaked.
    call: ManuallyDrop<Call>,
}

impl Initialization {
    const SLICE_TIME: Duration = Duration::from_micros(500);
    /// As many bytes as the game's thread has.
    const STACK_SIZE: usize = 1 << 20;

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

    pub fn can_pause() -> bool {
        CURRENT_SLICE.get().is_some()
    }

    pub fn is_of(&self, body: *mut Body, behavior: *mut RenderBehavior) -> bool {
        self.figure.part.body() == body && self.figure.behavior.object() == behavior
    }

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

    /// Clear the manager last. If it stays set, the next slice abandons the figure.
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

    fn before_add_sequence_name(_: Game<'_>, _: *mut SequenceNames) -> Decision<(), *mut c_void> {
        if let Some(slice) = CURRENT_SLICE.get()
            && Instant::now() >= slice.end
        {
            CURRENT_SLICE.set(Some(slice.pause(Stage::BindSequences)));
        }
        Decision::Forward(())
    }

    /// Recheck the owner after the pause. Without it nobody would remove the figure.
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
