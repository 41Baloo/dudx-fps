mod black_pixels;
mod canvas;
mod fps_display;
mod frame_times;
mod game_window;
mod graph;
mod hotkey;
mod layered_window;
mod message_hook;
mod movable_window;
mod placement;
#[cfg(test)]
mod tests;
mod update_notice;

use crate::{refresh_rate_limit::RefreshRateLimit, settings::Setting};
use fps_display::FpsDisplay;
use frame_times::FrameTracker;
use game_window::GameWindow;
use hotkey::Hotkey;
use message_hook::MessageHook;
use movable_window::MovableWindow;
use p101_draw::HwndExt;
use p101_hooks::{Game, Session, StopSignal};
use std::{
    io,
    time::{Duration, Instant},
};
pub use update_notice::UpdateNotice;
use windows::core::Result;

pub struct Overlay {
    _message_hook: MessageHook,
    fps_window: MovableWindow,
    fps_display: FpsDisplay,
}

impl Setting for Overlay {
    const KEY: &str = "fps_hidden";
    type Value = bool;
    const DEFAULT: bool = false;
}

impl Overlay {
    const UPDATE_PERIOD: Duration = Duration::from_millis(15);
    const PAUSE_AFTER_ERROR: Duration = Duration::from_secs(60);

    pub fn start(session: &mut Session) -> io::Result<()> {
        session.spawn("overlay", Self::run).map(drop)
    }

    pub fn on_frame_end(game: Game<'_>, now: Instant) {
        FrameTracker::on_frame_end(game, now);
    }

    fn run(stop: &StopSignal) {
        let mut hotkey = Hotkey::default();
        while stop.sleep_unless_stopped(Self::UPDATE_PERIOD) {
            hotkey.is_pressed();
            let Some(game_window) = GameWindow::in_foreground() else {
                continue;
            };
            let result = Self::new(&game_window)
                .and_then(|overlay| overlay.update_until_shutdown(stop, &mut hotkey));
            if let Err(error) = result {
                tracing::warn!("overlay hidden for a minute: {error}");
                stop.sleep_unless_stopped(Self::PAUSE_AFTER_ERROR);
            }
        }
    }

    fn new(game_window: &GameWindow) -> Result<Self> {
        let fps_window = MovableWindow::new()?;
        Ok(Self {
            _message_hook: MessageHook::new(fps_window.handle(), game_window.handle),
            fps_window,
            fps_display: FpsDisplay::default(),
        })
    }

    fn update_until_shutdown(mut self, stop: &StopSignal, hotkey: &mut Hotkey) -> Result<()> {
        let mut is_fps_hidden = Self::load();
        FrameTracker::restart();
        while stop.sleep_unless_stopped(Self::UPDATE_PERIOD) {
            let is_key_pressed = hotkey.is_pressed();
            let Some(game_window) = GameWindow::in_foreground() else {
                FrameTracker::restart();
                self.fps_window.hide();
                continue;
            };
            self.fps_display.update(FrameTracker::take_frame_times());
            if is_key_pressed {
                is_fps_hidden = !is_fps_hidden;
                Self::save(is_fps_hidden);
            }
            self.update_window(&game_window, is_fps_hidden)?;
        }
        Ok(())
    }

    fn update_window(&mut self, game_window: &GameWindow, is_fps_hidden: bool) -> Result<()> {
        if is_fps_hidden {
            self.fps_window.hide();
            return Ok(());
        }
        self.fps_window.update(game_window, |canvas| {
            let refresh_rate = game_window.handle.refresh_rate();
            self.fps_display
                .draw(canvas, refresh_rate, RefreshRateLimit::is_on());
        })?;
        if self.fps_window.take_right_click() {
            RefreshRateLimit::toggle();
        }
        Ok(())
    }
}
