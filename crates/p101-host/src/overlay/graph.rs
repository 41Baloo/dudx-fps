use super::{canvas::Canvas, frame_times::FrameTimes};
use glam::Vec2;
use std::{collections::VecDeque, iter, time::Duration};

/// The frame times of the last five seconds, as a line that moves evenly to the left. Each column shows its longest
/// frame.
#[derive(Default)]
pub struct Graph {
    /// The longest frame of each full column, newest first.
    columns: VecDeque<Duration>,
    /// The longest frame of the column that is still open.
    longest: Duration,
    /// How long that column has been open.
    elapsed: Duration,
}

impl Graph {
    const COLUMN_COUNT: usize = 100;
    const COLUMN_TIME: Duration = Duration::from_millis(50);
    const HEIGHT: f32 = 13.0;
    /// A frame this long or longer reaches the top.
    const MAX_FRAME_TIME: Duration = Duration::from_millis(20);

    /// Adds the frames since the last call. The longest one counts in every column that they reach.
    pub fn add(&mut self, frames: &FrameTimes) {
        self.longest = self.longest.max(frames.longest);
        let shown_time = Self::COLUMN_TIME * Self::COLUMN_COUNT as u32;
        self.elapsed += frames.total.min(shown_time);
        while self.elapsed >= Self::COLUMN_TIME {
            self.elapsed -= Self::COLUMN_TIME;
            self.columns.push_front(self.longest);
            self.longest = frames.longest;
        }
        self.columns.truncate(Self::COLUMN_COUNT);
    }

    /// Draws the line with the newest frames on the right. A full column is one pixel wide, and the open one grows to
    /// that. Each reaches from its own height to that of the next newer one, so that the line has no gaps.
    pub fn draw(&self, canvas: &mut Canvas, corner: Vec2, opacity: u8) {
        let Vec2 { x: left, y: top } = corner;
        let y_of = |frame_time: &Duration| {
            let share = frame_time.div_duration_f32(Self::MAX_FRAME_TIME).min(1.0);
            top + Self::HEIGHT * (1.0 - share)
        };
        let right = left + Self::COLUMN_COUNT as f32;
        let open_width = self.elapsed.div_duration_f32(Self::COLUMN_TIME);
        let newest_first = iter::once(&self.longest).chain(&self.columns);
        let (mut end, mut newer_y) = (right, y_of(&self.longest));
        for (age, y) in newest_first.map(y_of).enumerate() {
            let start = (right - open_width - age as f32).max(left);
            let left_top = Vec2::new(start, y.min(newer_y));
            let right_bottom = Vec2::new(end, y.max(newer_y) + 1.0);
            canvas.fill_rect(left_top, right_bottom, opacity);
            (end, newer_y) = (start, y);
        }
    }
}
