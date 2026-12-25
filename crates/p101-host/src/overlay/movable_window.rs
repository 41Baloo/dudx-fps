use super::{
    canvas::{Canvas, CanvasStyle},
    game_window::GameWindow,
    layered_window::LayeredWindow,
    message_hook::MouseEvent,
    placement::Placement,
};
use glam::IVec2;
use std::{mem, path::PathBuf};
use windows::{
    Win32::{
        Foundation::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::Result,
};

pub struct MovableWindow {
    window: LayeredWindow,
    file: PathBuf,
    placement: Placement,
    left_press: Option<LeftPress>,
    is_right_clicked: bool,
}

struct LeftPress {
    start: IVec2,
    start_corner: IVec2,
    is_drag: bool,
    is_held: bool,
}

impl MovableWindow {
    pub fn new(style: &'static CanvasStyle, file: PathBuf, default: Placement) -> Result<Self> {
        Ok(Self {
            window: LayeredWindow::new(style)?,
            placement: Placement::load(&file).unwrap_or(default),
            file,
            left_press: None,
            is_right_clicked: false,
        })
    }

    pub fn handle(&self) -> HWND {
        self.window.handle()
    }

    pub fn hide(&mut self) {
        while MouseEvent::next(self.handle()).is_some() {}
        self.end_left_press();
        self.window.hide();
    }

    pub fn update(
        &mut self,
        game_window: &GameWindow,
        draw: impl FnOnce(&mut Canvas),
    ) -> Result<()> {
        self.window
            .set_scale(game_window.scale * self.placement.scale)?;
        self.take_mouse_events(game_window);
        if let Some(press) = &mut self.left_press {
            let mut cursor = POINT::default();
            press.is_held &= Self::is_left_button_held();
            if press.is_held && unsafe { GetCursorPos(&mut cursor) }.is_ok() {
                self.move_left_press(game_window, IVec2::new(cursor.x, cursor.y));
            }
        }
        let corner = self.placement.corner(game_window, self.window.size());
        self.window.show(game_window, corner, draw)
    }

    pub fn take_mouse_events(&mut self, game_window: &GameWindow) {
        while let Some(event) = MouseEvent::next(self.handle()) {
            match event {
                MouseEvent::LeftPress(cursor) => self.begin_left_press(game_window, cursor),
                MouseEvent::LeftRelease(cursor) => self.release_left_press(game_window, cursor),
                MouseEvent::LeftReleaseElsewhere => self.end_left_press(),
                MouseEvent::RightClick => self.is_right_clicked = true,
            }
        }
    }

    pub fn take_right_click(&mut self) -> bool {
        mem::take(&mut self.is_right_clicked)
    }

    pub fn begin_left_press(&mut self, game_window: &GameWindow, cursor: IVec2) {
        self.left_press = Some(LeftPress {
            start: cursor,
            start_corner: self.placement.corner(game_window, self.window.size()),
            is_drag: false,
            is_held: true,
        });
    }

    pub fn move_left_press(&mut self, game_window: &GameWindow, cursor: IVec2) {
        const CLICK_RANGE: i32 = 3;
        let Some(press) = &mut self.left_press else {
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

    fn release_left_press(&mut self, game_window: &GameWindow, cursor: IVec2) {
        self.move_left_press(game_window, cursor);
        if self.left_press.as_ref().is_some_and(|press| !press.is_drag) {
            self.placement.use_next_scale();
        }
        self.end_left_press();
    }

    fn end_left_press(&mut self) {
        if self.left_press.take().is_some() {
            self.placement.save(&self.file);
        }
    }

    fn is_left_button_held() -> bool {
        let is_swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
        let button = if is_swapped { VK_RBUTTON } else { VK_LBUTTON };
        unsafe { GetAsyncKeyState(button.0.into()) < 0 }
    }
}
