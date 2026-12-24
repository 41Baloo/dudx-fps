//! The figures that wait to be built or to change their gear. One step runs per frame, or more if a
//! figure has waited long.
//!
//! The player's own figure never waits, and a new one waits only if it is a character:
//! [`LoadParts`] and [`CollectOptions`] are hooked in the vtable of that class, and
//! [`CallbackType`] checks for it.
//!
//! The game counts the parts of a figure that are still to come, and finishes it when the count is
//! 0. So we count one more ([`PendingPart`](pending_part::PendingPart)) for a new figure, which
//! then waits
//!
//! 1. before the game loads its parts, as `Step::CompletePart`. [`LoadParts`] adds our part.
//! 2. with its parts loaded, before the game attaches the weapons and loads the animations, again
//!    as `Step::CompletePart`. [`CollectOptions`] adds our part, because the game calls it before
//!    it requests the others.
//! 3. with its animations loaded, as `Step::BeginInitialization`. [`CallbackType`] adds our part,
//!    but only if the game calls back in the step that has requested them, as it does for a file in
//!    its cache. The game initializes animations that come later, and the default ones if the file
//!    has failed. A figure that is not in the scene yet also waits for the game's uploads.
//! 4. between the slices of the initialization, as `Step::ContinueInitialization`.
//!
//! A figure that is already built waits before its gear changes ([`UpdateAvatar`]), as
//! `Step::ChangeGear`. If it can keep its animations, the step holds it with a part of ours
//! ([`HeldFigure`](held_figure::HeldFigure)) and finishes it. If not, it goes on at 3 if all files
//! are loaded. Otherwise the game finishes it when they come.

mod gear_change;
mod held_figure;
mod initialization;
mod new_figure;
mod pending_part;
mod queue;
mod shared_ptr;
#[cfg(test)]
mod tests;

pub(crate) use gear_change::GearChange;
pub(crate) use queue::Queue;

use crate::cut::Cut;
use gear_change::{CollectOptions, UpdateAvatar};
use initialization::{AddSequenceName, EnterScene, Initialization};
use new_figure::{CallbackType, LoadParts};

pub(crate) static CUT: Cut = Cut::new("waiting figures")
    .open_while(Initialization::can_pause)
    .with_hooks(|hooks| {
        hooks.add(
            |e| &e.controller_manager.add_sequence_name,
            AddSequenceName::site(),
        )?;
        hooks.add(|e| &e.figure_building.enter_scene, EnterScene::site())?;
        hooks.add(|e| &e.figure_building.callback_type, CallbackType::site())?;
        hooks.add(|e| &e.figure_building.load_parts, LoadParts::site())?;
        hooks.add(
            |e| &e.figure_building.collect_options,
            CollectOptions::site(),
        )?;
        hooks.add(|e| &e.client.update_avatar, UpdateAvatar::site())
    });
