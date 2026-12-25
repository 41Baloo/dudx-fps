use super::{
    canvas::{Canvas, CanvasStyle},
    frame_times::FrameTimes,
    graph::Graph,
};
use glam::Vec2;

#[derive(Default)]
pub struct FpsDisplay {
    /// The game's frames and all presents, per second.
    rates: Vec2,
    recent: Vec2,
    recent_seconds: f32,
    graph: Graph,
}

impl FpsDisplay {
    pub const STYLE: CanvasStyle = CanvasStyle {
        is_animated: true,
        size: Vec2::new(104.0, 34.0),
        font: "Segoe UI Semilight",
        text_size: 13.0,
        letter_spacing: 0.0,
    };

    const OPACITY: u8 = 235;
    const FAINT_OPACITY: u8 = 150;
    const RATES_START: Vec2 = Vec2::new(2.0, 13.0);
    const LIMIT_TOP: f32 = 1.0;
    const GRAPH_CORNER: Vec2 = Vec2::new(2.0, 18.0);

    /// Seconds between two changes of the rates.
    const RATE_PERIOD: f32 = 0.25;
    const KEPT_SECONDS: f32 = 0.375;

    pub fn update(&mut self, frames: FrameTimes) {
        self.recent += Vec2::new(frames.count as f32, frames.presents as f32);
        self.recent_seconds += frames.total.as_secs_f32();
        if self.recent_seconds >= Self::KEPT_SECONDS + Self::RATE_PERIOD {
            self.rates = self.recent / self.recent_seconds;
            self.recent = self.rates * Self::KEPT_SECONDS;
            self.recent_seconds = Self::KEPT_SECONDS;
        }
        self.graph.add(&frames);
    }

    pub fn draw(&self, canvas: &mut Canvas, refresh_rate: Option<u32>, is_limited: bool) {
        let [fps, presents] = self.rates.round().to_array();
        let shown = refresh_rate.map_or(presents, |rate| presents.min(rate as f32));
        canvas.move_to(Self::RATES_START);
        canvas.draw_text(&fps.to_string(), Self::OPACITY);
        canvas.draw_text(" | ", Self::FAINT_OPACITY);
        let limit_start = Vec2::new(canvas.position().x, Self::LIMIT_TOP);
        canvas.draw_text(&shown.to_string(), Self::OPACITY);
        let limit_end = Vec2::new(canvas.position().x, Self::LIMIT_TOP + 1.0);
        canvas.draw_text(" fps", Self::OPACITY);
        if is_limited {
            canvas.fill_rect(limit_start, limit_end, Self::FAINT_OPACITY);
        }
        self.graph.draw(canvas, Self::GRAPH_CORNER, Self::OPACITY);
    }
}

#[test]
fn counts_frames_and_presents_per_second() {
    let frame_time = std::time::Duration::from_millis(20);
    let mut display = FpsDisplay::default();
    for _ in 0..50 {
        display.update(FrameTimes::with_extra_frame(frame_time));
    }
    assert_eq!(display.rates.round(), Vec2::new(50.0, 100.0));
}
