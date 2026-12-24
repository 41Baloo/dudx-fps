//! The cuts. A cut skips work of the game that would give the same result again or that nobody
//! sees, spreads it over several frames or does it in a shorter way. If a cut cannot read what it
//! needs, the game does the work itself, unless it would crash on the same memory.
//!
//! For a new cut, follow `effect_ticks` and add its `CUT` to [`Cuts::start`]. One that shares a
//! figure's update or walk goes into `walk`, and its `CUT` into `Walks::start`.
//! [`hook_site!`](p101_hooks::hook_site) says what the steps of a hook are.

mod address_cache;
mod bone_search;
mod chat;
mod collision;
mod compiled_shaders;
mod cut;
mod effect_ticks;
mod engine_tree;
mod figure_lights;
mod frame_counter;
mod frame_limiter;
mod movement;
mod particles;
mod static_lights;
#[cfg(test)]
mod tests;
mod uploads;
mod waiting_figures;
mod walk;

pub use compiled_shaders::CompiledShaderCache;

use bone_search::BoneSearch;
use collision::CollisionShapes;
use cut::Cut;
use figure_lights::FigureLights;
use frame_counter::FrameCounter;
use p101_engine::Engine;
use p101_hooks::{Game, HookError, Live, Session};
use waiting_figures::GearChange;
use walk::{UnusedSkeletons, Walks};

pub struct Cuts;

impl Cuts {
    /// Starts the figure walkers and all cuts but three: [`Self::start_unused_skeletons`] starts one,
    /// [`CompiledShaderCache::start`] another, and the frame limiter has its hook in the host. A cut
    /// whose hooks cannot be installed stays off, together with those that need it, and the log says
    /// why. If one fails only after others of its set are in, everything shuts down, see
    /// [`p101_hooks::HookSet::install`].
    pub fn start(engine: Live<Engine>, session: &mut Session) {
        Self::log_failed_start("walk", Walks::start(engine, session));
        for cut in [
            &movement::CUT,
            &effect_ticks::CUT,
            &bone_search::CUT,
            &waiting_figures::CUT,
            &uploads::CUT,
            &figure_lights::CUT,
            &static_lights::CUT,
            &chat::CUT,
            &collision::CUT,
            &particles::CUT,
        ] {
            Self::log_failed_start(cut.feature.name, Cut::install(engine, &[cut]));
        }
    }

    /// Starts to skip unused skeletons. Needs the hooks of the scene extraction, which tell it when
    /// the game attaches or detaches a node.
    pub fn start_unused_skeletons(engine: Live<Engine>) {
        Self::log_failed_start("unused skeletons", UnusedSkeletons::start(engine));
    }

    fn log_failed_start(name: &str, started: Result<(), HookError>) {
        if let Err(error) = started {
            tracing::warn!("cut {name} not started: {error}");
        }
    }

    /// Gets the cuts ready for the next frame. Also ends what a processor exception has left open:
    /// such an exception skips our cleanup, and the game goes on if another add-on catches it.
    pub fn on_frame_end(_: Game<'_>) {
        Walks::on_frame_end();
        BoneSearch::on_frame_end();
        GearChange::on_frame_end();
        FigureLights::on_frame_end();
        CollisionShapes::on_frame_end();
        FrameCounter::advance();
    }

    /// Runs this frame's steps of the waiting figures, or all their steps after a shutdown. Does
    /// nothing on any thread but the game's. The game's functions can throw in it, so call it
    /// outside of a panic barrier. After a shutdown the host can call it only inside one, and an
    /// exception then ends the process, as it would end the game without us.
    pub fn build_waiting_figures() {
        Game::try_with(waiting_figures::Queue::run_steps);
    }
}
