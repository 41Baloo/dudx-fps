use super::{
    canvas::{Canvas, CanvasStyle},
    frame_times::FrameTimes,
    graph::Graph,
    placement::Placement,
};
use crate::settings::Setting;
use glam::Vec2;
use p101_draw::SpriteSlot;
use windows::Win32::Graphics::Gdi::FW_DONTCARE;

#[derive(Default)]
pub struct FpsDisplay {
    game_and_present_fps: Vec2,
    recent_counts: Vec2,
    recent_seconds: f32,
    graph: Graph,
}

impl Setting for FpsDisplay {
    const KEY: &str = "fps_display";
    type Value = Placement;
    const DEFAULT: Placement = Placement::TOP_CENTER;
}

impl FpsDisplay {
    pub const STYLE: CanvasStyle = CanvasStyle {
        is_animated: true,
        size: Vec2::new(104.0, 34.0),
        font: "Segoe UI Semilight",
        font_weight: FW_DONTCARE,
        slot: SpriteSlot::Fps,
        text_size: 13.0,
        letter_spacing: 0.0,
    };

    const OPACITY: u8 = 235;
    const FAINT_OPACITY: u8 = 150;
    const RATES_START: Vec2 = Vec2::new(2.0, 13.0);
    const LIMIT_TOP: f32 = 1.0;
    const GRAPH_CORNER: Vec2 = Vec2::new(2.0, 18.0);

    const RATE_PERIOD_SECONDS: f32 = 0.25;
    const KEPT_SECONDS: f32 = 0.375;

    pub fn update(&mut self, frames: FrameTimes) {
        self.recent_counts += Vec2::new(frames.count as f32, frames.presents as f32);
        self.recent_seconds += frames.total.as_secs_f32();
        if self.recent_seconds >= Self::KEPT_SECONDS + Self::RATE_PERIOD_SECONDS {
            self.game_and_present_fps = self.recent_counts / self.recent_seconds;
            self.recent_counts = self.game_and_present_fps * Self::KEPT_SECONDS;
            self.recent_seconds = Self::KEPT_SECONDS;
        }
        self.graph.add(&frames);
    }

    pub fn draw(&self, canvas: &mut Canvas, refresh_rate: Option<u32>, is_limited: bool) {
        let [game_fps, present_fps] = self.game_and_present_fps.round().to_array();
        let shown = refresh_rate.map_or(present_fps, |rate| present_fps.min(rate as f32));
        canvas.move_to(Self::RATES_START);
        canvas.draw_text(&game_fps.to_string(), Self::OPACITY);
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
