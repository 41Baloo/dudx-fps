//! The gear changes of all characters but the player's.

#[cfg(test)]
mod tests;

use super::{
    CUT,
    held_figure::HeldFigure,
    new_figure::NewFigure,
    queue::{Queue, Step},
    shared_ptr::{StrongPtr, WeakPtr},
};
use crate::cut::CutError;
use p101_engine::abi::{self, Body, Client, ClientObject, SharedPtr};
use p101_hooks::{Decision, Game, Scope, hook_site};
use std::{cell::Cell, ptr::NonNull};

thread_local! {
    static CURRENT_CHANGE: Cell<CurrentChange> = const { Cell::new(CurrentChange::Idle) };
}

hook_site!(
    pub(super) UpdateAvatar(client: *mut Client, object: *mut SharedPtr<ClientObject>),
    game before GearChange::before_update_avatar, through GearChange::update_avatar
);
hook_site!(
    pub(super) CollectOptions(body: *mut Body),
    game before GearChange::before_collect_options, after GearChange::after_collect_options
);

/// What happens to the game's call to change the gear of a character.
#[derive(Clone, Copy, Default)]
enum Action {
    /// Makes the call as without us: for the player, or if something cannot be read.
    #[default]
    LeaveToGame,
    /// Makes the call for a figure that is not built yet. It has no animations to keep, so we do
    /// not hold it. It does not wait as a new one either, because while a part of ours is pending,
    /// the game keeps later gear messages and rebuilds the figure for each of them.
    ChangeAtOnce,
    /// Leaves the call to a step in the [`Queue`].
    Delay,
}

/// The gear change that runs now.
#[derive(Default)]
enum CurrentChange {
    /// No gear change, or one in which we will not hold the figure. If the game collects the
    /// options of a new figure now, that figure waits.
    #[default]
    Idle,
    /// The game has not collected the options of the figure yet, which say what it wears. Once it
    /// has, we hold the figure if it can keep its animations, and add no part if it cannot.
    Started,
    /// The game waits for us to finish the figure.
    Held(HeldFigure),
}

pub(crate) struct GearChange;

impl GearChange {
    /// Ends a gear change that a processor exception has cut short.
    pub fn on_frame_end() {
        CURRENT_CHANGE.set(CurrentChange::Idle);
    }

    fn before_update_avatar(
        game: Game<'_>,
        _: *mut Client,
        object: *mut SharedPtr<ClientObject>,
    ) -> Decision<Action, ()> {
        Decision::Forward(CUT.run(|| {
            let pointer = game.read(object)?;
            Ok(if game.is_local_player(pointer.object)? {
                Action::LeaveToGame
            } else if Self::delay(game, &pointer)? {
                Action::Delay
            } else {
                Action::ChangeAtOnce
            })
        }))
    }

    /// Queues the gear change of a figure that is already built and returns whether it waits. A
    /// second one is not queued while the first still waits, because the game reads the gear when
    /// it builds.
    pub(super) fn delay(
        game: Game<'_>,
        pointer: &SharedPtr<ClientObject>,
    ) -> Result<bool, CutError> {
        let engine = game.engine();
        let behavior = game.read_field(&engine.object.render_behavior, pointer.object)?;
        let manager = &engine.render_behavior.actor_manager;
        if behavior.is_null() || game.read_field(manager, behavior)?.is_null() {
            return Ok(false);
        }
        if !Queue::has_gear_change(pointer.object) {
            let Some(object) = unsafe { WeakPtr::new(game, pointer) }? else {
                return Ok(false);
            };
            Queue::push(Step::ChangeGear(object));
        }
        Ok(true)
    }

    /// Makes the game's call, or only drops the pointer of a delayed one. That can run a destructor
    /// of the game, which must not happen in the panic barrier around
    /// [`Self::before_update_avatar`].
    ///
    /// # Safety
    /// Only [`UpdateAvatar`] may call this, with the game's own arguments.
    unsafe fn update_avatar(
        action: Action,
        original: abi::UpdateAvatar,
        client: *mut Client,
        object: *mut SharedPtr<ClientObject>,
    ) {
        let change = match action {
            Action::LeaveToGame => CurrentChange::Idle,
            Action::ChangeAtOnce => CurrentChange::Started,
            Action::Delay => return drop(unsafe { StrongPtr::from_game(object.read()) }),
        };
        unsafe { Self::run(change, original, client, object) };
    }

    pub(super) fn run_delayed(game: Game<'_>, object: WeakPtr<ClientObject>) {
        let layout = game.engine().map(|e| &e.client);
        let client = CUT.run(|| Ok(NonNull::new(game.client()?)));
        if let Some((client, object)) = client.zip(object.upgrade()) {
            let (client, mut object) = (client.as_ptr(), object.into_game());
            let original = layout.map(|c| &c.update_avatar.target).function();
            unsafe { Self::run(CurrentChange::Started, original, client, &mut object) };
        }
    }

    /// Makes the game's call, then finishes the figure if we hold it by then.
    ///
    /// # Safety
    /// `original` must be the game's `UpdateAvatar`, and `client` the game's client. The call drops
    /// the pointer to the object, so the caller must own it and may not use it again.
    unsafe fn run(
        change: CurrentChange,
        original: abi::UpdateAvatar,
        client: *mut Client,
        object: *mut SharedPtr<ClientObject>,
    ) {
        let scope = Scope::enter(&CURRENT_CHANGE, change);
        unsafe { original(client, object) };
        if let CurrentChange::Held(figure) = scope.leave() {
            figure.finish();
        }
    }

    fn before_collect_options(_: Game<'_>, body: *mut Body) -> Decision<*mut Body, ()> {
        Decision::Forward(body)
    }

    /// During a gear change holds the figure if it can keep its animations, at any other time lets
    /// a new figure wait.
    fn after_collect_options(game: Game<'_>, body: *mut Body, (): ()) {
        if CUT.feature.is_closed() {
            return;
        }
        match CURRENT_CHANGE.take() {
            CurrentChange::Idle => CUT.run(|| NewFigure::delay_if_new(game, body)),
            CurrentChange::Started => {
                let figure = CUT.run(|| HeldFigure::hold(game, body));
                CURRENT_CHANGE.set(figure.map_or(CurrentChange::Idle, CurrentChange::Held));
            }
            held @ CurrentChange::Held(_) => CURRENT_CHANGE.set(held),
        }
    }
}
