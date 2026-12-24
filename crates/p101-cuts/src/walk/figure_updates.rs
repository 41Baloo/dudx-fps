//! The updates of figures' bodies. While a figure stands still, most of its updates run only the
//! timers: its fade and the messages above it. One in 32 runs in full all the same, in case the
//! ground or the water has changed. A figure that moves leaves its own walk to the scene's, if it
//! was queued in the last frame. The player's figure and one that carries it keep theirs.

#[cfg(test)]
mod tests;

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
    /// The update that the game called.
    Full {
        /// Whether the update is forced, by the game or by us. A forced one places the figure and
        /// walks through it even if the body is not dirty.
        is_forced: bool,
        /// The figure, if its body's own walk is skipped.
        skipped_figure: Option<*mut Node>,
    },
    /// The update of the base class. While the body is neither dirty nor changes its size, it
    /// updates nothing but the timers.
    TimersOnly(BodyUpdate),
}

struct FigureUpdates;

impl FigureUpdates {
    /// Decides how the body is updated. One without a figure, or that cannot be read, is left to
    /// the game and forgotten, so its next update counts as its first.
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

    /// Runs the update in this mode, or if there is none, just as the game called it.
    ///
    /// # Safety
    /// Only [`UpdateCharacter`], [`UpdateActor`] and [`UpdateBody`] may call this, with the game's
    /// own arguments.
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

    /// Returns how to update a body and what to remember of it, or `None` if it has no figure.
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

    /// Prepares an update of only the timers. The base class does more while the body is dirty, so
    /// this clears the flag, and the next full update is forced instead.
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

    /// Prepares the update that the game called. Forces it if that is due, unless the figure sits
    /// in another one, and skips the own walk if the figure can wait for the scene's.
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

    /// Returns whether the figure sits in another one. A forced update would move it out of its
    /// seat.
    fn is_passenger(game: Game<'_>, figure: *mut Node) -> bool {
        let carrier = EngineTree::top_level_ancestor(*game, figure);
        carrier.is_some_and(|carrier| carrier != figure)
    }
}

/// What does not change while a figure stands still.
#[derive(Clone, Copy, PartialEq)]
struct BodyState {
    vtable: *mut Vtable<Body>,
    placement: BodyPlacement,
    preserves_rotation: u8,
    parent_node: *mut Node,
    figure: *mut Node,
    local: Transform,
    /// The kind of the shadow and its node, `None` for a body that is no actor.
    shadow: Option<(u32, *mut Node)>,
}

/// What the game's update of a body depends on, except the ground and the water.
struct UpdateInputs {
    state: BodyState,
    /// Whether the body is in a liquid or changes its size. For these the timers alone are not
    /// enough.
    is_wading_or_scaling: bool,
    is_dirty: bool,
    is_forced_by_game: bool,
}

impl UpdateInputs {
    /// Reads what the update depends on, or returns `None` if the body has no figure.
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
        let shadow = if is_actor {
            let kind = game.read_field(&layout.shadow_kind, body)?;
            Some((kind, game.read_field(&layout.shadow, body)?))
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
                shadow,
            },
            is_wading_or_scaling: is_in_liquid || is_scaling,
            is_dirty: game.read_field(&layout.is_dirty, body)? != 0,
            is_forced_by_game,
        }))
    }
}

/// What we remember of a body's last update.
#[derive(Clone, Copy)]
struct TrackedBody {
    state: BodyState,
    /// How many updates of only the timers may follow before a full one. Each body starts with a
    /// number of its own, so that not all are due in the same frame.
    timer_updates_left: u8,
    /// Whether the next full update has to be forced. Stays set while the figure sits in another
    /// one, unless the game forces an update.
    needs_forced_update: bool,
    /// Whether an own walk was skipped. [`Self::catch_up_if_not_queued`] clears it at the first
    /// update of a later frame.
    was_own_walk_skipped: bool,
}

impl TrackedBody {
    const MAX_TIMER_UPDATES: u8 = 31;

    /// Starts to remember a body. Its first update is forced, because its nodes may be new or we may
    /// have cleared `is_dirty` before we forgot it, but not while its figure sits in another one.
    fn new(body: *mut Body, state: BodyState) -> Self {
        Self {
            state,
            timer_updates_left: Self::MAX_TIMER_UPDATES
                - FrameCounter::phase(body, Self::MAX_TIMER_UPDATES),
            needs_forced_update: true,
            was_own_walk_skipped: false,
        }
    }

    /// Makes this update a full one if an own walk was skipped in an earlier frame and maybe no
    /// scene walk has made up for it, because the figure was not queued in the last frame. The
    /// update is forced too, unless the figure sits in another one. Does nothing if the body was
    /// already updated in this frame.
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

    /// Returns whether an update of only the timers is enough. That the body is dirty does not
    /// count, because the game also marks one that it puts back where it stood.
    fn needs_only_timers(&self, inputs: &UpdateInputs) -> bool {
        !(inputs.is_forced_by_game || inputs.is_wading_or_scaling)
            && self.state == inputs.state
            && self.timer_updates_left > 0
    }
}
