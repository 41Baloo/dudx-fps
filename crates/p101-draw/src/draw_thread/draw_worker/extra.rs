use super::{
    CommandBuffer, DrawError, DrawWorker, FEATURE, LastFrame, SplitPlan, prediction::Prediction,
};
use crate::present_counts;
use std::{mem::take, sync::atomic::Ordering::SeqCst, time::Instant};

impl DrawWorker {
    /// Shows the last frame again at each refresh, moved on to it, until the game's next frame comes.
    pub(super) fn show_extra_frames(&mut self) -> Result<(), DrawError> {
        let last_frame = take(&mut self.last_frame);
        let result = self.repeat_until_next(&last_frame);
        self.last_frame = last_frame;
        result
    }

    fn repeat_until_next(&mut self, last_frame: &LastFrame) -> Result<(), DrawError> {
        loop {
            match FEATURE.run_guarded(|| self.draw_extra_frame(last_frame)) {
                Some(Some(())) => self.present_extra_frame()?,
                Some(None) => return Ok(()),
                None => {
                    self.undo_extra_frame(&last_frame.commands);
                    self.plans.stop();
                    return Ok(());
                }
            }
        }
    }

    fn present_extra_frame(&mut self) -> Result<(), DrawError> {
        self.fence.wait()?;
        self.present_on_time()?;
        present_counts::EXTRA.fetch_add(1, SeqCst);
        Ok(())
    }

    /// Draws the last frame once more, moved on to its refresh. Returns `None` if that cannot be, or if the
    /// game's next frame or the end of the loop came first.
    fn draw_extra_frame(&mut self, last_frame: &LastFrame) -> Option<()> {
        let LastFrame { commands, plan } = last_frame;
        let plan = plan.as_ref()?;
        let begin = self.pace.next_extra(Instant::now(), plan.time)?;
        if !self.frames.stays_empty_until(begin) {
            return None;
        }
        self.pace.aim_extra(Instant::now(), plan.time)?;
        let prediction = self.predict(commands, plan)?;
        self.play_extra_frame(commands, &prediction)
    }

    /// Plays the last frame again as this prediction, or returns `None` if a device call fails. All its
    /// writes into buffers are played again in order, discards too.
    pub(super) fn play_extra_frame(
        &mut self,
        commands: &CommandBuffer,
        prediction: &Prediction,
    ) -> Option<()> {
        let failure_count = self.interleaver.failure_count();
        self.interleaver.rewind();
        let split = SplitPlan {
            plan: &prediction.plan,
            our_units: &self.our_units,
        };
        let parts = commands.commands_by_marker();
        self.renderer.play(
            &split,
            parts,
            None,
            &prediction.engine_draws,
            &mut self.interleaver,
        );
        if self.interleaver.failure_count() != failure_count {
            self.undo_extra_frame(commands);
            return None;
        }
        Some(())
    }

    /// Leaves the device as the game's frame did, with the last write into each buffer.
    fn undo_extra_frame(&mut self, commands: &CommandBuffer) {
        self.start_over();
        self.interleaver.skip(commands.commands());
        self.interleaver.restore_game_state();
    }
}
