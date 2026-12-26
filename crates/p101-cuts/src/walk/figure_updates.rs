use super::{FrameFigures, SkipGuard};
use crate::{
    address_cache::AddressCache,
    cut::{Cut, CutError},
    engine_tree::EngineTree,
    frame_counter::FrameCounter,
};
use p101_engine::abi::{Body, BodyPlacement, BodyUpdate, Node, Transform, Vtable};
use p101_hooks::{Address, Decision, Game, hook_site};
use std::cell::RefCell;

pub(super) static CUT: Cut = Cut::new("figure updates").with_hooks(|hooks| {
    hooks.add(|e| &e.body.update_character, UpdateCharacter::site())?;
    hooks.add(|e| &e.body.update_actor, UpdateActor::site())?;
    hooks.add(|e| &e.body.update, UpdateBody::site())
});

thread_local! {
    static TRACKED: RefCell<AddressCache<Body, TrackedBody>> = RefCell::default();
}

hook_site!(
    UpdateCharacter(body: *mut Body, delta: f64, forced: u8),
    game before FigureUpdates::before, through FigureUpdates::update
);
hook_site!(
    UpdateActor(body: *mut Body, delta: f64, forced: u8),
    game before FigureUpdates::before, through FigureUpdates::update
);
hook_site!(
    UpdateBody(body: *mut Body, delta: f64, forced: u8),
    game before FigureUpdates::before, through FigureUpdates::update
);

#[derive(Clone, Copy)]
enum UpdateMode {
    Full {
        /// A forced update places even a clean figure. Its own walk can still be skipped.
        is_forced: bool,
        skipped_figure: Option<*mut Node>,
    },
    /// The base class's update: only the timers while the body is neither dirty nor scaling.
    TimersOnly(BodyUpdate),
}

struct FigureUpdates;

impl FigureUpdates {
    fn before(
        game: Game<'_>,
        body: *mut Body,
        _: f64,
        forced: u8,
    ) -> Decision<Option<UpdateMode>, ()> {
        Decision::Forward(TRACKED.with_borrow_mut(|bodies| {
            let previous = bodies.remove(body).map(TrackedBody::catch_up_if_not_queued);
            let (mode, tracked) = CUT.run(|| Self::prepare(game, body, previous, forced != 0))?;
            bodies.insert(body, tracked);
            Some(mode)
        }))
    }

    unsafe fn update(
        mode: Option<UpdateMode>,
        original: BodyUpdate,
        body: *mut Body,
        delta: f64,
        forced: u8,
    ) {
        match mode {
            None => unsafe { original(body, delta, forced) },
            Some(UpdateMode::Full {
                is_forced,
                skipped_figure,
            }) => {
                let _guard = skipped_figure.and_then(|figure| unsafe { SkipGuard::new(figure) });
                unsafe { original(body, delta, forced.max(is_forced.into())) }
            }
            Some(UpdateMode::TimersOnly(update)) => unsafe { update(body, delta, 0) },
        }
    }

    fn prepare(
        game: Game<'_>,
        body: *mut Body,
        previous: Option<TrackedBody>,
        is_forced_by_game: bool,
    ) -> Result<Option<(UpdateMode, TrackedBody)>, CutError> {
        let Some(inputs) = UpdateInputs::read(game, body, is_forced_by_game)? else {
            return Ok(None);
        };
        Ok(Some(match previous {
            Some(previous) if previous.needs_only_timers(&inputs) => {
                Self::prepare_timers_only(game, body, previous, &inputs)?
            }
            _ => Self::prepare_full(game, body, previous, &inputs),
        }))
    }

    fn prepare_timers_only(
        game: Game<'_>,
        body: *mut Body,
        mut tracked: TrackedBody,
        inputs: &UpdateInputs,
    ) -> Result<(UpdateMode, TrackedBody), CutError> {
        let engine = game.engine();
        if inputs.is_dirty {
            unsafe { game.write_field(&engine.body.is_dirty, body, 0) }?;
        }
        tracked.timer_updates_left -= 1;
        tracked.needs_forced_update |= inputs.is_dirty;
        FrameFigures::with(|frame| frame.add_update(tracked.state.figure, false));
        let update = engine.map(|e| &e.body.update.target).function();
        Ok((UpdateMode::TimersOnly(update), tracked))
    }

    fn prepare_full(
        game: Game<'_>,
        body: *mut Body,
        previous: Option<TrackedBody>,
        inputs: &UpdateInputs,
    ) -> (UpdateMode, TrackedBody) {
        let state = inputs.state;
        let figure = state.figure;
        let mut tracked = match previous {
            Some(previous) => TrackedBody {
                state,
                timer_updates_left: TrackedBody::MAX_TIMER_UPDATES,
                ..previous
            },
            None => TrackedBody::new(body, state),
        };
        let is_forced = inputs.is_forced_by_game
            || tracked.needs_forced_update && !Self::is_passenger(game, figure);
        let has_own_walk = inputs.is_dirty || is_forced;
        let skips_own_walk = FrameFigures::with(|frame| {
            frame.add_update(figure, is_forced);
            CUT.run(|| {
                frame.track_player(game, body, figure)?;
                Ok(has_own_walk && frame.can_skip_own_walk(game, figure))
            })
        });
        tracked.needs_forced_update &= !is_forced;
        tracked.was_own_walk_skipped |= skips_own_walk;
        let mode = UpdateMode::Full {
            is_forced,
            skipped_figure: skips_own_walk.then_some(figure),
        };
        (mode, tracked)
    }

    /// A forced update would move a passenger out of its seat.
    fn is_passenger(game: Game<'_>, figure: *mut Node) -> bool {
        let carrier = EngineTree::top_level_ancestor(*game, figure);
        carrier.is_some_and(|carrier| carrier != figure)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct BodyState {
    vtable: *mut Vtable<Body>,
    placement: BodyPlacement,
    preserves_rotation: u8,
    parent_node: *mut Node,
    figure: *mut Node,
    local: Transform,
    actor_shadow: Option<Shadow>,
}

#[derive(Clone, Copy, PartialEq)]
struct Shadow {
    kind: u32,
    node: *mut Node,
}

struct UpdateInputs {
    state: BodyState,
    is_wading_or_scaling: bool,
    is_dirty: bool,
    is_forced_by_game: bool,
}

impl UpdateInputs {
    fn read(
        game: Game<'_>,
        body: *mut Body,
        is_forced_by_game: bool,
    ) -> Result<Option<Self>, CutError> {
        let engine = game.engine();
        let layout = &engine.body;
        let vtable = game.read_vtable(body)?;
        let is_character = vtable == layout.update_character.vtable();
        let is_actor = is_character || vtable == layout.update_actor.vtable();
        if !is_actor && vtable != layout.update.vtable() {
            return Err(CutError::UnknownVtable(Address::from_ptr(vtable)));
        }
        let figure = game.read_field(&layout.model, body)?;
        if figure.is_null() {
            return Ok(None);
        }
        let actor_shadow = if is_actor {
            let kind = game.read_field(&layout.shadow_kind, body)?;
            let node = game.read_field(&layout.shadow, body)?;
            Some(Shadow { kind, node })
        } else {
            None
        };
        let is_in_liquid = is_character && game.read_field(&layout.liquids, body)? != [0; 4];
        let is_scaling = !game.read_field(&layout.scale_timer, body)?.is_null();
        Ok(Some(Self {
            state: BodyState {
                vtable,
                placement: game.read_field(&layout.placement, body)?,
                preserves_rotation: game.read_field(&layout.preserves_rotation, body)?,
                parent_node: game.read_field(&layout.parent_node, body)?,
                figure,
                local: game.read_field(&engine.node.local, figure)?,
                actor_shadow,
            },
            is_wading_or_scaling: is_in_liquid || is_scaling,
            is_dirty: game.read_field(&layout.is_dirty, body)? != 0,
            is_forced_by_game,
        }))
    }
}

#[derive(Clone, Copy)]
struct TrackedBody {
    state: BodyState,
    timer_updates_left: u8,
    needs_forced_update: bool,
    was_own_walk_skipped: bool,
}

impl TrackedBody {
    const MAX_TIMER_UPDATES: u8 = 31;

    /// Force a fresh update because we may have cleared `is_dirty` before losing the entry.
    fn new(body: *mut Body, state: BodyState) -> Self {
        Self {
            state,
            timer_updates_left: Self::MAX_TIMER_UPDATES
                - FrameCounter::offset_in_period(body, Self::MAX_TIMER_UPDATES),
            needs_forced_update: true,
            was_own_walk_skipped: false,
        }
    }

    fn catch_up_if_not_queued(mut self) -> Self {
        if !self.was_own_walk_skipped {
            return self;
        }
        let status = FrameFigures::with(|frame| frame.get(self.state.figure));
        if status.is_updated {
            return self;
        }
        self.was_own_walk_skipped = false;
        if !status.was_queued {
            self.timer_updates_left = 0;
            self.needs_forced_update = true;
        }
        self
    }

    /// A dirty body does not count: the game also marks one that it puts back where it stood.
    fn needs_only_timers(&self, inputs: &UpdateInputs) -> bool {
        !(inputs.is_forced_by_game || inputs.is_wading_or_scaling)
            && self.state == inputs.state
            && self.timer_updates_left > 0
    }
}
