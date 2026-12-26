use super::Extractor;
use crate::extract::{
    ExtractError, clock::WorkTimer, context::ExtractContext, error::Interrupt, meshes::MeshTracker,
    scene::SceneTracker,
};
use p101_hooks::GameMemory;
use std::time::Duration;

#[derive(Clone, Copy)]
pub(super) enum BackgroundTask {
    Nodes(fn(&mut SceneTracker, &mut ExtractContext<'_>) -> Result<(), Interrupt>),
    /// Loses its turn if the game draws this frame: the update may not have read what it needs.
    Meshes(
        fn(&mut MeshTracker, &mut ExtractContext<'_>, &mut SceneTracker) -> Result<(), Interrupt>,
    ),
}

impl BackgroundTask {
    pub const ALL: [Self; 6] = [
        Self::Nodes(SceneTracker::add_new_nodes),
        Self::Meshes(MeshTracker::send_waiting),
        Self::Nodes(SceneTracker::check_our_units),
        Self::Meshes(MeshTracker::compare_sent),
        Self::Meshes(MeshTracker::retry_fallbacks),
        Self::Nodes(SceneTracker::check_nodes),
    ];
}

impl Extractor {
    /// From the start of the update.
    const LOADING_BUDGET: Duration = Duration::from_micros(1200);
    const WAITING_MESH_THRESHOLD: usize = 64;

    pub(super) fn run_background_tasks(
        &mut self,
        game: GameMemory<'_>,
        timer: WorkTimer,
    ) -> Result<(), ExtractError> {
        let (scene, meshes) = (&mut self.scene, &mut self.meshes);
        let duration = if scene.waiting_meshes.len() > Self::WAITING_MESH_THRESHOLD {
            Self::LOADING_BUDGET
        } else {
            Self::BACKGROUND_BUDGET
        };
        let budget = timer.budget_with_min(duration, Self::MIN_BACKGROUND_BUDGET);
        let context = &mut ExtractContext::new(game, &mut self.stream, budget);
        let is_left_to_game = self.frame_to_split.is_err();
        for turn in 0..self.background_tasks.len() {
            let result = match self.background_tasks[0] {
                BackgroundTask::Nodes(run) => run(scene, context),
                BackgroundTask::Meshes(_) if is_left_to_game => Ok(()),
                BackgroundTask::Meshes(run) => run(meshes, context, scene),
            };
            if turn == 0 || result.is_ok() {
                self.background_tasks.rotate_left(1);
            }
            if let Err(interrupt) = result {
                return interrupt.ignore_timeout();
            }
        }
        Ok(())
    }
}
