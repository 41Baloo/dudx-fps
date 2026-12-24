use super::{
    canvas::{Canvas, CanvasStyle},
    game_window::GameWindow,
    layered_window::LayeredWindow,
    message_hook::MouseEvent,
    placement::Placement,
};
use glam::IVec2;
use std::path::PathBuf;
use windows::{
    Win32::{
        Foundation::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::Result,
};

/// A window that the player drags with the left mouse button and resizes with a click.
pub struct MovableWindow {
    window: LayeredWindow,
    /// Where the placement is saved.
    file: PathBuf,
    placement: Placement,
    press: Option<Press>,
}

/// A press on the window until the message hook reports its end.
struct Press {
    /// Where the cursor was, and where the window's upper left corner.
    start: IVec2,
    start_corner: IVec2,
    /// Whether the mouse has moved too far for a click.
    is_drag: bool,
    /// Whether the button was held in every update so far. The message of its release may come late, and until then
    /// the window must not follow the mouse.
    is_held: bool,
}

impl MovableWindow {
    /// Places the window as the file says, or at `default` if it holds no placement.
    pub fn new(style: &'static CanvasStyle, file: PathBuf, default: Placement) -> Result<Self> {
        Ok(Self {
            window: LayeredWindow::new(style)?,
            placement: Placement::load(&file).unwrap_or(default),
            file,
            press: None,
        })
    }

    pub fn handle(&self) -> HWND {
        self.window.handle()
    }

    /// Hides the window. Ends a press on it and saves where it was dragged.
    pub fn hide(&mut self) {
        while MouseEvent::next(self.handle()).is_some() {}
        self.end_press();
        self.window.hide();
    }

    /// Shows the window at its placement in the game's window. A press can change that placement.
    pub fn update(
        &mut self,
        game_window: &GameWindow,
        draw: impl FnOnce(&mut Canvas),
    ) -> Result<()> {
        self.window
            .set_scale(game_window.scale * self.placement.scale)?;
        self.take_mouse_events(game_window);
        if let Some(press) = &mut self.press {
            let mut cursor = POINT::default();
            press.is_held &= Self::is_button_held();
            if press.is_held && unsafe { GetCursorPos(&mut cursor) }.is_ok() {
                self.move_press(game_window, IVec2::new(cursor.x, cursor.y));
            }
        }
        let corner = self.placement.corner(game_window, self.window.size());
        self.window.show(game_window, corner, draw)
    }

    /// Does what the message hook has reported since the last call.
    pub fn take_mouse_events(&mut self, game_window: &GameWindow) {
        while let Some(event) = MouseEvent::next(self.handle()) {
            match event {
                MouseEvent::Press(cursor) => self.begin_press(game_window, cursor),
                MouseEvent::Release(cursor) => self.release_press(game_window, cursor),
                MouseEvent::ReleaseElsewhere => self.end_press(),
            }
        }
    }

    pub fn begin_press(&mut self, game_window: &GameWindow, cursor: IVec2) {
        self.press = Some(Press {
            start: cursor,
            start_corner: self.placement.corner(game_window, self.window.size()),
            is_drag: false,
            is_held: true,
        });
    }

    /// Moves the window as far as the cursor has come since the press, once that is too far for a click.
    pub fn move_press(&mut self, game_window: &GameWindow, cursor: IVec2) {
        const CLICK_RANGE: i32 = 3;
        let Some(press) = &mut self.press else {
            return;
        };
        let distance = cursor - press.start;
        press.is_drag |= distance.abs().max_element() > CLICK_RANGE;
        if press.is_drag {
            let corner = press.start_corner + distance;
            self.placement
                .move_to(corner, game_window, self.window.size());
        }
    }

    /// Ends the press where the cursor is at the release. A click gives the window the next scale.
    fn release_press(&mut self, game_window: &GameWindow, cursor: IVec2) {
        self.move_press(game_window, cursor);
        if self.press.as_ref().is_some_and(|press| !press.is_drag) {
            self.placement.use_next_scale();
        }
        self.end_press();
    }

    /// Ends the press if there is one, and saves the placement.
    fn end_press(&mut self) {
        if self.press.take().is_some() {
            self.placement.save(&self.file);
        }
    }

    fn is_button_held() -> bool {
        let is_swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
        let button = if is_swapped { VK_RBUTTON } else { VK_LBUTTON };
        unsafe { GetAsyncKeyState(button.0.into()) < 0 }
    }
}
