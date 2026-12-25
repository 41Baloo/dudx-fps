//! The cuts. A cut skips work of the game that gives the same result again or that nobody sees,
//! spreads it over several frames or does it in a shorter way.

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

    /// Needs the hooks of the scene extraction.
    pub fn start_unused_skeletons(engine: Live<Engine>) {
        Self::log_failed_start("unused skeletons", UnusedSkeletons::start(engine));
    }

    fn log_failed_start(name: &str, started: Result<(), HookError>) {
        if let Err(error) = started {
            tracing::warn!("cut {name} not started: {error}");
        }
    }

    pub fn on_frame_end(_: Game<'_>) {
        Walks::on_frame_end();
        BoneSearch::on_frame_end();
        GearChange::on_frame_end();
        FigureLights::on_frame_end();
        CollisionShapes::on_frame_end();
        FrameCounter::advance();
    }

    /// The game can throw here. Call outside the panic barrier except during shutdown.
    pub fn build_waiting_figures() {
        Game::try_with(waiting_figures::Queue::run_steps);
    }
}
