use super::{CommandBuffer, DrawWorker, FramePlan};

/// A frame moved on to the refresh that shows it.
pub(super) struct Prediction {
    pub(super) plan: FramePlan,
    /// The calls that replace each of the engine's draws in the world's view, or none if the camera
    /// stays.
    pub(super) engine_draws: Vec<Vec<u8>>,
}

impl DrawWorker {
    pub(super) fn predict(
        &mut self,
        commands: &CommandBuffer,
        frame: &FramePlan,
    ) -> Option<Prediction> {
        let seconds = self.pace.record_world_age(frame.time);
        let newest = self.earlier_plans.back();
        if !newest.is_some_and(|newest| frame.continues(newest)) {
            self.earlier_plans.clear();
        }
        let is_old_enough = |plan: &FramePlan| {
            frame.timestamp.saturating_sub(plan.timestamp) >= self.pace.refresh_interval()
        };
        while self.earlier_plans.get(1).is_some_and(is_old_enough) {
            self.earlier_plans.pop_front();
        }
        if self.interleaver.has_failed_recently() {
            return None;
        }
        let plan = frame.extrapolate(self.earlier_plans.front()?, seconds)?;
        let engine_draws = if plan.camera() == frame.camera() {
            vec![]
        } else {
            self.camera_encoder
                .encode(commands, &self.interleaver, frame, &plan)?
        };
        Some(Prediction { plan, engine_draws })
    }
}
