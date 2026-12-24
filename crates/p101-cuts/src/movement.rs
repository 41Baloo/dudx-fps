//! The ticks that move a body and tilt it with the ground. While it stands still they are skipped,
//! but one in eight runs all the same, in case the ground moves. The player's own movement tick
//! always runs.

#[cfg(test)]
mod tests;

use crate::{
    address_cache::AddressCache,
    cut::{Cut, CutError},
    frame_counter::FrameCounter,
};
use p101_engine::abi::{Behavior, BodyPlacement, ClientObject, MovementState};
use p101_hooks::{Decision, Game, MemoryError, hook_site};
use std::cell::RefCell;

pub(crate) static CUT: Cut = Cut::new("movement").with_hooks(|hooks| {
    hooks.add(|e| &e.behavior.tick_movement, TickMovement::site())?;
    hooks.add(|e| &e.behavior.tick_slope, TickSlope::site())
});

thread_local! {
    static TRACKED: RefCell<AddressCache<Behavior, TrackedBehavior>> = RefCell::default();
}

hook_site!(
    TickMovement(behavior: *mut Behavior, delta: f64),
    game before Movement::before_movement_tick, after Movement::after_tick
);
hook_site!(
    TickSlope(behavior: *mut Behavior, delta: f64),
    game before Movement::before_slope_tick, after Movement::after_tick
);

#[derive(Clone, Copy)]
enum TickKind {
    /// Moves the body to where the server says, and places it on the ground.
    Movement,
    /// Tilts the body with the slope of the ground.
    Slope,
}

/// A tick that the game runs, with the state before it.
#[derive(Clone, Copy)]
struct GameTick {
    behavior: *mut Behavior,
    kind: TickKind,
    input: TickState,
}

struct Movement;

impl Movement {
    fn before_movement_tick(
        game: Game<'_>,
        behavior: *mut Behavior,
        _: f64,
    ) -> Decision<Option<GameTick>, ()> {
        Self::before_tick(game, behavior, TickKind::Movement)
    }

    fn before_slope_tick(
        game: Game<'_>,
        behavior: *mut Behavior,
        _: f64,
    ) -> Decision<Option<GameTick>, ()> {
        Self::before_tick(game, behavior, TickKind::Slope)
    }

    fn before_tick(
        game: Game<'_>,
        behavior: *mut Behavior,
        kind: TickKind,
    ) -> Decision<Option<GameTick>, ()> {
        let Some(input) = CUT.run(|| TickState::read(game, behavior, kind)) else {
            TRACKED.with_borrow_mut(|behaviors| behaviors.remove(behavior));
            return Decision::Forward(None);
        };
        let can_skip = TRACKED.with_borrow_mut(|behaviors| {
            let tracked = behaviors.get_mut(behavior);
            tracked.is_some_and(|tracked| tracked.try_skip(&input))
        });
        if can_skip {
            return Decision::Replace(());
        }
        Decision::Forward(Some(GameTick {
            behavior,
            kind,
            input,
        }))
    }

    fn after_tick(game: Game<'_>, tick: Option<GameTick>, (): ()) {
        let Some(tick) = tick.filter(|_| !CUT.feature.is_closed()) else {
            return;
        };
        let output = CUT.run(|| TickState::read(game, tick.behavior, tick.kind));
        TRACKED.with_borrow_mut(|behaviors| {
            let tracked = behaviors.remove(tick.behavior);
            if let Some(output) = output {
                let tracked =
                    tracked.unwrap_or_else(|| TrackedBehavior::new(tick.behavior, tick.input));
                behaviors.insert(tick.behavior, tracked.record(&tick.input, output));
            }
        });
    }
}

/// What the tick of a standing body depends on, except the ground. How fast a body tilts counts
/// only in `is_idle`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TickState {
    position_and_yaw: [f32; 4],
    details: TickDetails,
    /// Whether nothing moves or tilts the body. Always `false` for the movement of the player,
    /// whose tick tells the server where the player is.
    is_idle: bool,
}

/// What only one of the two kinds of tick depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TickDetails {
    Movement(MovementState),
    Slope { pitch_and_roll: [f32; 2] },
}

impl TickState {
    /// How fast a body has to tilt about an axis to count as moving. A slower one has all but
    /// reached the slope.
    const MIN_SLOPE_SPEED: f32 = 1e-4;

    /// Reads the state before or after a tick, or returns `None` if the object has no body.
    fn read(
        game: Game<'_>,
        behavior: *mut Behavior,
        kind: TickKind,
    ) -> Result<Option<Self>, CutError> {
        let layout = &game.engine().behavior;
        let owner = game.read_field(&layout.owner, behavior)?;
        let Some(placement) = Self::read_placement(game, owner)? else {
            return Ok(None);
        };
        let ([x, y, z], [pitch, roll, yaw]) = (placement.position, placement.orientation);
        let (details, is_idle) = match kind {
            TickKind::Movement => {
                let state = game.read_field(&layout.movement_state, behavior)?;
                let is_idle = state.move_flags == 0
                    && state.previous_move_flags == 0
                    && state.queued_messages == 0
                    && state.arrival_callback == 0
                    && state.mode != MovementState::CONTINUES_WITHOUT_SERVER
                    && !game.is_local_player(owner)?;
                (TickDetails::Movement(state), is_idle)
            }
            TickKind::Slope => {
                let speeds = game.read_field(&layout.slope_speeds, behavior)?;
                let pitch_and_roll = [pitch, roll];
                let is_idle = speeds
                    .iter()
                    .all(|speed| speed.abs() < Self::MIN_SLOPE_SPEED);
                (TickDetails::Slope { pitch_and_roll }, is_idle)
            }
        };
        Ok(Some(Self {
            position_and_yaw: [x, y, z, yaw],
            details,
            is_idle,
        }))
    }

    /// Reads where the body of an object is, or returns `None` if it has none.
    fn read_placement(
        game: Game<'_>,
        owner: *mut ClientObject,
    ) -> Result<Option<BodyPlacement>, MemoryError> {
        let engine = game.engine();
        let render_behavior = game.read_field(&engine.object.render_behavior, owner)?;
        if render_behavior.is_null() {
            return Ok(None);
        }
        let body = game.read_field(&engine.render_behavior.body, render_behavior)?;
        if body.is_null() {
            return Ok(None);
        }
        game.read_field(&engine.body.placement, body).map(Some)
    }

    /// Returns whether the tick that began with `input` changed nothing and nothing moves the body
    /// any more. The tick that tilts the body hardly ever leaves pitch and roll as they were, so of
    /// those only the speed counts.
    fn is_settled_since(&self, input: &Self) -> bool {
        let is_unchanged =
            matches!(self.details, TickDetails::Slope { .. }) || self.details == input.details;
        self.is_idle && is_unchanged && self.position_and_yaw == input.position_and_yaw
    }
}

/// What we remember of a behavior's ticks.
struct TrackedBehavior {
    /// How the last tick of the game ended.
    output: TickState,
    /// How many more ticks the game has to run before we may skip one. Only a tick that left the
    /// body idle brings it to 0.
    required_ticks: u16,
    /// Ticks since a check was due. Each behavior starts with a number of its own, so that not all
    /// checks are due in the same frame.
    ticks_since_check: u8,
}

impl TrackedBehavior {
    /// One tick in this many, the check, runs all the same to notice moving ground.
    const CHECK_INTERVAL: u8 = 8;
    /// Ticks in a row that have to change nothing before one is skipped.
    const TICKS_AFTER_CHANGE: u16 = 2;
    /// Ticks that run after a check has found that the ground moved the body.
    const TICKS_AFTER_GROUND_MOVED: u16 = 300;

    fn new(behavior: *mut Behavior, state: TickState) -> Self {
        Self {
            output: state,
            required_ticks: Self::TICKS_AFTER_CHANGE,
            ticks_since_check: FrameCounter::phase(behavior, Self::CHECK_INTERVAL),
        }
    }

    /// Counts the tick and returns whether it can be skipped. If something else has changed the
    /// state since the last tick, the next [`Self::TICKS_AFTER_CHANGE`] run.
    fn try_skip(&mut self, input: &TickState) -> bool {
        self.ticks_since_check = (self.ticks_since_check + 1) % Self::CHECK_INTERVAL;
        if self.output != *input {
            self.required_ticks = self.required_ticks.max(Self::TICKS_AFTER_CHANGE);
        }
        self.required_ticks == 0 && self.ticks_since_check != 0
    }

    /// Remembers how a tick of the game ended. One that ran although none was required was the
    /// check.
    fn record(self, input: &TickState, output: TickState) -> Self {
        let is_check = self.required_ticks == 0;
        let has_moved = output.position_and_yaw != input.position_and_yaw;
        let ticks_left = self.required_ticks.saturating_sub(1);
        let required_ticks = if is_check && has_moved {
            Self::TICKS_AFTER_GROUND_MOVED
        } else if output.is_settled_since(input) {
            ticks_left
        } else {
            ticks_left.max(Self::TICKS_AFTER_CHANGE)
        };
        Self {
            output,
            required_ticks,
            ..self
        }
    }
}
