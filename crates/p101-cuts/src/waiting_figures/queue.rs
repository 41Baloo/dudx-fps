//! The figures that wait, and what the next step of each is.

#[cfg(test)]
mod tests;

use super::{
    CUT, gear_change::GearChange, initialization::Initialization, new_figure::NewFigure,
    pending_part::PendingPart, shared_ptr::WeakPtr,
};
use crate::uploads::Uploads;
use p101_engine::abi::{Body, ClientObject, RenderBehavior};
use p101_hooks::{Game, Scope};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    mem::ManuallyDrop,
    time::{Duration, Instant},
};

thread_local! {
    /// Never dropped, because the game's own state is gone when its thread ends.
    static QUEUE: RefCell<ManuallyDrop<Queue>> = RefCell::default();
    static IS_RUNNING_STEP: Cell<bool> = const { Cell::new(false) };
}

pub(super) enum Step {
    /// Completes our part, so that the game goes on with a new figure.
    CompletePart(PendingPart),
    /// Runs the first slice.
    BeginInitialization {
        part: PendingPart,
        behavior: WeakPtr<RenderBehavior>,
    },
    ContinueInitialization(Initialization),
    /// Makes the game's call for a gear change that has waited.
    ChangeGear(WeakPtr<ClientObject>),
}

impl Step {
    /// Runs the step and returns the one that follows it, or `None` if it was the last. The game's
    /// call in it can queue the figure again, through our hooks.
    fn run(self, game: Game<'_>) -> Option<Self> {
        match self {
            Self::CompletePart(part) => {
                NewFigure::complete_part(game, part);
                None
            }
            Self::BeginInitialization { part, behavior } => {
                Initialization::prepare(game, part, behavior)?
                    .run_slice(game)
                    .map(Self::ContinueInitialization)
            }
            Self::ContinueInitialization(initialization) => initialization
                .run_slice(game)
                .map(Self::ContinueInitialization),
            Self::ChangeGear(object) => {
                GearChange::run_delayed(game, object);
                None
            }
        }
    }

    /// Returns whether the game has dropped the figure meanwhile.
    fn is_dropped(&self) -> bool {
        match self {
            Self::CompletePart(part) | Self::BeginInitialization { part, .. } => part.is_dropped(),
            Self::ContinueInitialization(_) => false,
            Self::ChangeGear(object) => object.is_dropped(),
        }
    }
}

struct WaitingFigure {
    step: Step,
    /// Since when everything is loaded that the step needs.
    loaded_since: Instant,
    /// Since when the figure has waited only for us, `None` while it is not ready.
    ready_since: Option<Instant>,
}

impl WaitingFigure {
    const MAX_UPLOAD_WAIT: Duration = Duration::from_millis(500);
    const MAX_LOADER_WAIT: Duration = Duration::from_millis(200);

    /// Updates [`Self::ready_since`], and [`Self::loaded_since`] while parts are missing. A new
    /// figure waits until its parts are loaded and the game's loader is idle. One with loaded
    /// animations waits for the uploads, unless it is in the scene already. Only the wait for the
    /// parts has no limit.
    fn update_ready_since(&mut self, game: Game<'_>, now: Instant) {
        let is_ready = match &self.step {
            Step::CompletePart(part) => {
                let are_parts_loaded = CUT.run(|| PendingPart::is_last(game, part.body()));
                if !are_parts_loaded {
                    self.loaded_since = now;
                }
                let has_waited = now - self.loaded_since >= Self::MAX_LOADER_WAIT;
                are_parts_loaded && (has_waited || !Self::is_loader_busy(game))
            }
            Step::BeginInitialization { part, .. } => {
                let placeholder = &game.engine().body.placeholder;
                let is_in_scene =
                    CUT.run(|| Ok(game.read_field(placeholder, part.body())?.is_null()));
                is_in_scene
                    || Uploads::is_finished()
                    || now - self.loaded_since >= Self::MAX_UPLOAD_WAIT
            }
            Step::ContinueInitialization(_) | Step::ChangeGear(_) => true,
        };
        self.ready_since = is_ready.then(|| self.ready_since.unwrap_or(now));
    }

    /// Returns whether a thread of the game is loading a file. A step could have to wait for it.
    fn is_loader_busy(game: Game<'_>) -> bool {
        let layout = &game.engine().figure_building;
        CUT.run(|| {
            let manager = game.read_global(&layout.resource_manager)?;
            let [.., thread] = game.read_field(&layout.load_lock, manager)?;
            Ok(thread != 0)
        })
    }
}

/// The waiting figures. Those with loaded animations come first, and before them the one that is
/// paused.
#[derive(Default)]
pub(crate) struct Queue(VecDeque<WaitingFigure>);

impl Queue {
    /// How long a figure must have been ready for each further step in a frame.
    const WAIT_PER_STEP: Duration = Duration::from_millis(250);

    /// Runs a step of the first figure that is ready, and more steps if one has waited long. After
    /// a shutdown runs all steps of every figure.
    pub fn run_steps(game: Game<'_>) {
        for steps_run in 0.. {
            let next = Self::with(|queue| queue.take_next(game, steps_run));
            let Some(mut figure) = next else {
                return;
            };
            let _scope = Scope::enter(&IS_RUNNING_STEP, true);
            if let Some(step) = figure.step.run(game) {
                figure.step = step;
                Self::with(|queue| queue.0.push_front(figure));
            }
        }
    }

    pub(super) fn is_running_step() -> bool {
        IS_RUNNING_STEP.get()
    }

    /// Calls `work` with the queue.
    ///
    /// # Panics
    /// If `work` calls the game and a hook of ours needs the queue.
    fn with<R>(work: impl FnOnce(&mut Self) -> R) -> R {
        QUEUE.with_borrow_mut(|queue| work(queue))
    }

    /// Adds a figure with its step. One with loaded animations goes first, because a figure that
    /// changes its gear stands still until it has them.
    pub(super) fn push(step: Step) {
        let figure = WaitingFigure {
            step,
            loaded_since: Instant::now(),
            ready_since: None,
        };
        Self::with(|queue| match figure.step {
            Step::BeginInitialization { .. } => queue.0.push_front(figure),
            _ => queue.0.push_back(figure),
        });
    }

    /// Takes the first ready figure, or simply the first one after a shutdown. Returns `None` if
    /// none is ready or if this frame has already run enough steps.
    fn take_next(&mut self, game: Game<'_>, steps_run: u32) -> Option<WaitingFigure> {
        self.0.retain(|figure| !figure.step.is_dropped());
        if CUT.feature.is_closed() {
            return self.0.pop_front();
        }
        let now = Instant::now();
        for figure in &mut self.0 {
            figure.update_ready_since(game, now);
        }
        let ready_since = self.0.iter().filter_map(|figure| figure.ready_since);
        let longest_wait = now - ready_since.min()?;
        if longest_wait < Self::WAIT_PER_STEP * steps_run {
            return None;
        }
        let is_ready = |figure: &WaitingFigure| figure.ready_since.is_some();
        self.0.remove(self.0.iter().position(is_ready)?)
    }

    /// Returns whether this figure is paused in the initialization of this behavior's animations.
    pub(super) fn is_initializing(body: *mut Body, behavior: *mut RenderBehavior) -> bool {
        Self::has(
            |step| matches!(step, Step::ContinueInitialization(it) if it.is_of(body, behavior)),
        )
    }

    /// Returns whether a gear change of this object waits. That of a dropped object, which lay at
    /// the same address, does not count.
    pub(super) fn has_gear_change(object: *mut ClientObject) -> bool {
        Self::has(
            |step| matches!(step, Step::ChangeGear(it) if it.object() == object && !it.is_dropped()),
        )
    }

    fn has(is_wanted: impl Fn(&Step) -> bool) -> bool {
        Self::with(|queue| queue.0.iter().any(|figure| is_wanted(&figure.step)))
    }
}
