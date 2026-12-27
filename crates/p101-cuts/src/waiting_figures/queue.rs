use super::{
    CUT, gear_change::GearChange, initialization::Initialization, new_figure::NewFigure,
    particle_lights::LAST_LIT_SYSTEM, pending_part::PendingPart, shared_ptr::WeakPtr,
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
    /// Never dropped: the game's own state is gone when its thread ends.
    static QUEUE: RefCell<ManuallyDrop<Queue>> = RefCell::default();
    static IS_RUNNING_STEP: Cell<bool> = const { Cell::new(false) };
}

pub(super) enum Step {
    CompletePart(PendingPart),
    BeginInitialization {
        part: PendingPart,
        behavior: WeakPtr<RenderBehavior>,
    },
    ContinueInitialization(Initialization),
    ChangeGear(WeakPtr<ClientObject>),
}

impl Step {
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
    loaded_since: Instant,
    ready_since: Option<Instant>,
}

impl WaitingFigure {
    const MAX_UPLOAD_WAIT: Duration = Duration::from_millis(500);
    const MAX_LOADER_WAIT: Duration = Duration::from_millis(200);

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

    fn is_loader_busy(game: Game<'_>) -> bool {
        let layout = &game.engine().figure_building;
        CUT.run(|| {
            let manager = game.read_global(&layout.resource_manager)?;
            let [.., thread] = game.read_field(&layout.load_lock, manager)?;
            Ok(thread != 0)
        })
    }
}

#[derive(Default)]
pub(crate) struct Queue(VecDeque<WaitingFigure>);

impl Queue {
    const WAIT_PER_STEP: Duration = Duration::from_millis(250);

    pub fn run_steps(game: Game<'_>) {
        for steps_run in 0.. {
            let next = Self::with(|queue| queue.take_next(game, steps_run));
            let Some(mut figure) = next else {
                return;
            };
            let _scope = Scope::enter(&IS_RUNNING_STEP, true);
            LAST_LIT_SYSTEM.set(None);
            if let Some(step) = figure.step.run(game) {
                figure.step = step;
                Self::with(|queue| queue.0.push_front(figure));
            }
        }
    }

    pub(super) fn is_running_step() -> bool {
        IS_RUNNING_STEP.get()
    }

    /// Panics if `work` calls the game and a hook of ours needs the queue.
    fn with<R>(work: impl FnOnce(&mut Self) -> R) -> R {
        QUEUE.with_borrow_mut(|queue| work(queue))
    }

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

    pub(super) fn is_initializing(body: *mut Body, behavior: *mut RenderBehavior) -> bool {
        Self::has(
            |step| matches!(step, Step::ContinueInitialization(it) if it.is_of(body, behavior)),
        )
    }

    pub(super) fn has_gear_change(object: *mut ClientObject) -> bool {
        Self::has(
            |step| matches!(step, Step::ChangeGear(it) if it.object() == object && !it.is_dropped()),
        )
    }

    fn has(is_wanted: impl Fn(&Step) -> bool) -> bool {
        Self::with(|queue| queue.0.iter().any(|figure| is_wanted(&figure.step)))
    }
}
