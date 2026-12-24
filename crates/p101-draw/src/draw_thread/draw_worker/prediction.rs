use super::{CommandBuffer, DrawWorker, FramePlan};

/// A frame moved on to the refresh that shows it.
pub(super) struct Prediction {
    pub(super) plan: FramePlan,
    /// The calls that replace each of the engine's draws in the world's view, or none if the camera
    /// stays.
    pub(super) engine_draws: Vec<Vec<u8>>,
}

impl DrawWorker {
    /// Moves a frame on to the refresh that it is aimed at, as it changed since the frame before. Returns
    /// `None` if there is none before it, if the scene changed too much, if the camera moves and we do not
    /// know a shader's constants for it, or if a device call has failed within the last second.
    pub(super) fn predict(
        &mut self,
        commands: &CommandBuffer,
        frame: &FramePlan,
    ) -> Option<Prediction> {
        let seconds = self.pace.record_world_age(frame.time);
        if self.interleaver.has_failed_recently() {
            return None;
        }
        let plan = frame.extrapolate(self.previous_plan.as_ref()?, seconds)?;
        let engine_draws = if plan.camera() == frame.camera() {
            vec![]
        } else {
            self.camera_encoder
                .encode(commands, &self.interleaver, frame, &plan)?
        };
        Some(Prediction { plan, engine_draws })
    }
}
