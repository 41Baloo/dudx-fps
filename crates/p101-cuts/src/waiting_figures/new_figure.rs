//! A new figure, and two of the hooks that let it wait in the [`Queue`]. The other one is
//! `CollectOptions` in `gear_change`.

use super::{
    CUT,
    pending_part::PendingPart,
    queue::{Queue, Step},
    shared_ptr::WeakPtr,
};
use crate::cut::CutError;
use p101_engine::abi::{Body, ClientObject, FileRequest, LoadCallback, RenderBehavior, SharedPtr};
use p101_hooks::{Decision, Game, hook_site};
use std::{ffi::c_void, ptr::null_mut};

hook_site!(pub(super) LoadParts(body: *mut Body), game before NewFigure::before_load_parts);
hook_site!(
    pub(super) CallbackType(callback: *mut LoadCallback) -> *const c_void,
    game before NewFigure::before_callback_type
);

/// A figure without animations: it has just arrived, or its gear change has dropped them.
pub(super) struct NewFigure;

impl NewFigure {
    /// Lets a new figure wait before the game loads its parts. The game puts that off for as long
    /// as our part is pending. A figure that has no model yet, or already waits for parts, does not
    /// wait here.
    fn before_load_parts(game: Game<'_>, body: *mut Body) -> Decision<(), ()> {
        CUT.run(|| {
            let engine = game.engine();
            let has_model = !game.read_field(&engine.body.model, body)?.is_null();
            if has_model && game.read_field(&engine.figure_building.pending_parts, body)? == 0 {
                Self::delay_if_new(game, body)?;
            }
            Ok(())
        });
        Decision::Forward(())
    }

    /// Adds our part to a figure and queues it, if it is new and not the player's.
    pub fn delay_if_new(game: Game<'_>, body: *mut Body) -> Result<(), CutError> {
        if Self::behavior_if_new(game, body)?.is_some() {
            let part = PendingPart::add(game, body)?;
            Queue::push(Step::CompletePart(part));
        }
        Ok(())
    }

    /// Completes our part, so that the game goes on with the figure. If its owner or behavior is
    /// gone or cannot be read, only takes the part off the count: the game would put the figure
    /// into the scene at once, and nobody would take it out again.
    pub fn complete_part(game: Game<'_>, part: PendingPart) {
        let Some(part) = part.upgrade(game) else {
            return;
        };
        let found = CUT.run(|| Self::owner_and_behavior(game, part.body()));
        if found.is_some() {
            part.complete();
        }
    }

    /// Takes the behavior out of the callback if we initialize its animations, so that the game
    /// does not. The callback asks for its own type right before it uses the behavior. The control
    /// block stays, because the game still gives back its weak reference.
    fn before_callback_type(
        game: Game<'_>,
        callback: *mut LoadCallback,
    ) -> Decision<(), *const c_void> {
        CUT.run(|| {
            let field = &game.engine().figure_building.callback_behavior;
            let pointer = game.read_field(field, callback)?;
            if let Some(behavior) = unsafe { WeakPtr::new(game, &pointer) }?
                && Self::take_over(game, behavior)?
            {
                let object = null_mut();
                unsafe { game.write_field(field, callback, SharedPtr { object, ..pointer }) }?;
            }
            Ok(())
        });
        Decision::Forward(())
    }

    /// Returns whether the game must leave the animations to us, and queues their initialization.
    /// We take only those that one of our steps has loaded for a new figure. A figure that is
    /// paused in its initialization is rebuilt after it instead. While the file is still being
    /// downloaded, the callback does nothing, and neither do we. If the file has failed, the game
    /// initializes the default animations itself, because the file can still come late and then
    /// needs the callback again.
    fn take_over(game: Game<'_>, behavior: WeakPtr<RenderBehavior>) -> Result<bool, CutError> {
        let engine = game.engine();
        let layout = &engine.figure_building;
        let state = game.read_field(&layout.request_state, behavior.object())?;
        if state == FileRequest::DOWNLOADING {
            return Ok(false);
        }
        let body = game.read_field(&engine.render_behavior.body, behavior.object())?;
        if Queue::is_initializing(body, behavior.object()) {
            unsafe { game.write_field(&layout.needs_rebuild, body, 1) }?;
            return Ok(true);
        }
        if state == FileRequest::FAILED || !Queue::is_running_step() {
            return Ok(false);
        }
        let is_character = game.read_vtable(body)? == engine.body.update_character.vtable();
        let can_wait = is_character
            && game.read_field(&layout.pending_parts, body)? == 0
            && Self::behavior_if_new(game, body)? == Some(behavior.object());
        if can_wait {
            let part = PendingPart::add(game, body)?;
            Queue::push(Step::BeginInitialization { part, behavior });
        }
        Ok(can_wait)
    }

    /// Returns the behavior that plays the animations of a new figure, or `None` if the figure
    /// already has animations, is the player's, or its owner or behavior is gone.
    fn behavior_if_new(
        game: Game<'_>,
        body: *mut Body,
    ) -> Result<Option<*mut RenderBehavior>, CutError> {
        let Some((owner, behavior)) = Self::owner_and_behavior(game, body)? else {
            return Ok(None);
        };
        let manager = game.read_field(&game.engine().render_behavior.actor_manager, behavior)?;
        let is_new = manager.is_null() && !game.is_local_player(owner)?;
        Ok(is_new.then_some(behavior))
    }

    /// Returns the owner of a figure, which is the game's object that it shows, and the behavior
    /// that plays its animations, or `None` if one of them is gone.
    fn owner_and_behavior(
        game: Game<'_>,
        body: *mut Body,
    ) -> Result<Option<(*mut ClientObject, *mut RenderBehavior)>, CutError> {
        let engine = game.engine();
        let owner = game.read_shared(&engine.body.owner, body)?;
        let behavior = game.read_shared(&engine.figure_building.animation_behavior, body)?;
        Ok(owner.zip(behavior))
    }
}
