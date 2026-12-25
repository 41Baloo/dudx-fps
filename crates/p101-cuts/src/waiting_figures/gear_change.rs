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

#[derive(Clone, Copy, Default)]
enum Action {
    #[default]
    LeaveToGame,
    /// A figure not built yet cannot wait: the game would rebuild it for each later gear message.
    ChangeAtOnce,
    Delay,
}

#[derive(Default)]
enum CurrentChange {
    #[default]
    Idle,
    Started,
    Held(HeldFigure),
}

pub(crate) struct GearChange;

impl GearChange {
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

    fn delay(game: Game<'_>, pointer: &SharedPtr<ClientObject>) -> Result<bool, CutError> {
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

    /// Drops a delayed call's pointer outside the panic barrier: a destructor of the game may run.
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

    /// The game drops `object` in the call: the caller must own it and may not use it again.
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
