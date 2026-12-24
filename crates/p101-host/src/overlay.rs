//! Two see-through windows over the game, on a thread of their own: the frame rates and the watermark.
//!
//! `fps_display` and `watermark` say what a window shows and draw it on a `canvas`. A `movable_window` is a
//! `layered_window` with a `placement`, which the player drags. The mouse goes through our windows, so
//! `message_hook` finds the presses on them among the game's messages and hands them on to our windows. That hook and
//! `Overlay::on_frame_end` run on the game's thread.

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
mod watermark;

use fps_display::FpsDisplay;
use frame_times::FrameTracker;
use game_window::GameWindow;
use hotkey::Hotkey;
use message_hook::MessageHook;
use movable_window::MovableWindow;
use p101_draw::refresh_rate;
use p101_hooks::{Game, Session, StopSignal};
use placement::Placement;
use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use watermark::Watermark;
use windows::core::Result;

/// The two windows, which are shown while the game is in front. F9 hides the frame rates or shows them again, but
/// never the watermark.
pub struct Overlay {
    _message_hook: MessageHook,
    fps_window: MovableWindow,
    /// `None` in a build with the feature `no-watermark`.
    watermark_window: Option<MovableWindow>,
    fps_display: FpsDisplay,
}

impl Overlay {
    const UPDATE_PERIOD: Duration = Duration::from_millis(15);
    /// How long the windows stay hidden after an error. F9 does nothing in this time either.
    const PAUSE_AFTER_ERROR: Duration = Duration::from_secs(60);

    /// Starts the thread of the overlay. It makes the overlay when the game is in front for the first time, and anew
    /// after an error. The placement of each window is saved in this folder.
    pub fn start(folder: PathBuf, session: &mut Session) -> io::Result<()> {
        let run = move |stop: &StopSignal| Self::run(stop, &folder);
        session.spawn("overlay", run).map(drop)
    }

    /// Counts and times the frames that were presented since the last call.
    pub fn on_frame_end(game: Game<'_>, now: Instant) {
        FrameTracker::on_frame_end(game, now);
    }

    fn run(stop: &StopSignal, folder: &Path) {
        let mut hotkey = Hotkey::default();
        let mut is_fps_hidden = false;
        while stop.sleep(Self::UPDATE_PERIOD) {
            hotkey.is_pressed();
            let Some(game_window) = GameWindow::in_foreground() else {
                continue;
            };
            let result = Self::new(&game_window, folder).and_then(|overlay| {
                overlay.update_until_shutdown(stop, &mut hotkey, &mut is_fps_hidden)
            });
            if let Err(error) = result {
                tracing::warn!("overlay hidden for a minute: {error}");
                stop.sleep(Self::PAUSE_AFTER_ERROR);
            }
        }
    }

    /// Makes the windows, still hidden, and hooks the messages of the game's thread.
    fn new(game_window: &GameWindow, folder: &Path) -> Result<Self> {
        let open = |style, file, default| MovableWindow::new(style, folder.join(file), default);
        let fps_window = open(&FpsDisplay::STYLE, "overlay.txt", Placement::TOP_CENTER)?;
        let below_buttons = Placement::BELOW_GAME_BUTTONS;
        let watermark_window = (!cfg!(feature = "no-watermark"))
            .then(|| open(&Watermark::STYLE, "watermark.txt", below_buttons))
            .transpose()?;
        let watermark_handle = watermark_window.as_ref().map(MovableWindow::handle);
        let handles = [fps_window.handle(), watermark_handle.unwrap_or_default()];
        Ok(Self {
            _message_hook: MessageHook::new(handles, game_window.handle),
            fps_window,
            watermark_window,
            fps_display: FpsDisplay::default(),
        })
    }

    /// Shows the windows whenever the game is in front. After an error the next overlay goes on with the
    /// same `hotkey` and `is_fps_hidden`.
    fn update_until_shutdown(
        mut self,
        stop: &StopSignal,
        hotkey: &mut Hotkey,
        is_fps_hidden: &mut bool,
    ) -> Result<()> {
        FrameTracker::restart();
        while stop.sleep(Self::UPDATE_PERIOD) {
            let is_key_pressed = hotkey.is_pressed();
            let Some(game_window) = GameWindow::in_foreground() else {
                FrameTracker::restart();
                self.fps_window.hide();
                if let Some(window) = &mut self.watermark_window {
                    window.hide();
                }
                continue;
            };
            self.fps_display.update(FrameTracker::take_frame_times());
            *is_fps_hidden ^= is_key_pressed;
            self.update_windows(&game_window, *is_fps_hidden)?;
        }
        Ok(())
    }

    /// Shows the windows over the game, the frame rates only if F9 has not hidden them.
    fn update_windows(&mut self, game_window: &GameWindow, is_fps_hidden: bool) -> Result<()> {
        if let Some(window) = &mut self.watermark_window {
            window.update(game_window, Watermark::draw)?;
        }
        if is_fps_hidden {
            self.fps_window.hide();
            return Ok(());
        }
        self.fps_window.update(game_window, |canvas| {
            self.fps_display
                .draw(canvas, refresh_rate(game_window.handle));
        })
    }
}
