use super::{
    canvas::{Canvas, CanvasStyle},
    placement::Placement,
};
use crate::settings::Setting;
use glam::Vec2;
use p101_draw::SpriteSlot;
use windows::Win32::Graphics::Gdi::FW_BLACK;

pub struct Watermark;

impl Setting for Watermark {
    const KEY: &str = "watermark";
    type Value = Placement;
    const DEFAULT: Placement = Placement::BELOW_GAME_BUTTONS;
}

impl Watermark {
    pub const STYLE: CanvasStyle = CanvasStyle {
        is_animated: false,
        size: Vec2::new(122.0, 21.0),
        font: "Arial Black",
        font_weight: FW_BLACK,
        slot: SpriteSlot::Watermark,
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
