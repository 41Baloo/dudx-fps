use super::canvas::{Canvas, CanvasStyle};
use glam::Vec2;

pub struct Watermark;

impl Watermark {
    pub const STYLE: CanvasStyle = CanvasStyle {
        is_animated: false,
        size: Vec2::new(122.0, 21.0),
        font: "Arial Black",
        text_size: 20.0,
        letter_spacing: 1.0,
    };

    const TEXT: &str = "DUDX FPS";
    const OPACITY: u8 = 110;

    pub fn draw(canvas: &mut Canvas) {
        canvas.move_to(Vec2::new(2.0, 17.0));
        canvas.draw_text(Self::TEXT, Self::OPACITY);
    }
}
