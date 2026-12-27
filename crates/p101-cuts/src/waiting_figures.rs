//! The figures that wait to be built or to change their gear, a step per frame or more after a
//! long wait. The game finishes a figure when no part of it is pending, so a part of ours holds it.

mod gear_change;
mod held_figure;
mod initialization;
mod new_figure;
mod particle_lights;
mod pending_part;
mod queue;
mod shared_ptr;

pub(crate) use gear_change::GearChange;
pub(crate) use queue::Queue;

use crate::cut::Cut;
use gear_change::{CollectOptions, UpdateAvatar};
use initialization::{AddSequenceName, EnterScene};
use new_figure::{CallbackType, LoadParts};
use particle_lights::MakeTree;

pub(crate) static CUT: Cut = Cut::new("waiting figures")
    .delay_shutdown_while(Queue::is_running_step)
    .with_hooks(|hooks| {
        hooks.add(|e| &e.particles.make_tree, MakeTree::site())?;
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
