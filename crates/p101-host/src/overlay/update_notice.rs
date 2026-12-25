use super::{
    Overlay,
    canvas::{Canvas, CanvasStyle},
    game_window::GameWindow,
    layered_window::LayeredWindow,
    message_hook::MouseEvent,
    placement::Placement,
};
use glam::Vec2;
use p101_draw::{SHOWS_NOTICE_IN_GAME, SpriteSlot};
use p101_hooks::{LoadedModule, Session};
use std::{
    sync::atomic::Ordering::Relaxed,
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::Gdi::{FW_DONTCARE, SetTextAlign, TA_BASELINE, TA_CENTER, TA_UPDATECP},
    core::Result,
};

pub struct UpdateNotice;

impl UpdateNotice {
    const STYLE: CanvasStyle = CanvasStyle {
        is_animated: false,
        size: Vec2::new(440.0, 46.0),
        font: "Segoe UI",
        font_weight: FW_DONTCARE,
        slot: SpriteSlot::Notice,
        text_size: 16.0,
        letter_spacing: 0.0,
    };
    const OPACITY: u8 = 235;
    const UPDATE_PERIOD: Duration = Duration::from_millis(15);
    const VISIBLE_TIME: Duration = Duration::from_secs(30);

    pub fn show_during_shutdown(session: &mut Session) {
        SHOWS_NOTICE_IN_GAME.store(LoadedModule::is_wine(), Relaxed);
        session.on_shutdown(|| SHOWS_NOTICE_IN_GAME.store(false, Relaxed));
        session.on_shutdown(|| {
            while let Err(error) = Self::show() {
                tracing::warn!("update notice hidden for a minute: {error}");
                thread::sleep(Overlay::PAUSE_AFTER_ERROR);
            }
        });
    }

    fn show() -> Result<()> {
        let mut window = LayeredWindow::new(&Self::STYLE)?;
        let mut visible_time = Duration::ZERO;
        while visible_time < Self::VISIBLE_TIME {
            let start = Instant::now();
            thread::sleep(Self::UPDATE_PERIOD);
            while MouseEvent::next(window.handle()).is_some() {}
            let Some(game_window) = GameWindow::in_foreground() else {
                window.hide();
                continue;
            };
            window.set_scale(game_window.scale)?;
            let corner = Placement::TOP_CENTER.corner(&game_window, window.size());
            window.show(&game_window, corner, Self::draw)?;
            if window.is_visible() {
                visible_time += start.elapsed();
            }
        }
        Ok(())
    }

    fn draw(canvas: &mut Canvas) {
        let address = env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://");
        let lines = [
            "DUDX FPS needs an update",
            &format!("Get the latest version: {address}"),
        ];
        unsafe { SetTextAlign(canvas.dc(), TA_BASELINE | TA_CENTER | TA_UPDATECP) };
        for (line, baseline) in lines.into_iter().zip([17.0, 39.0]) {
            canvas.move_to(Vec2::new(Self::STYLE.size.x / 2.0, baseline));
            canvas.draw_text(line, Self::OPACITY);
        }
    }
}
