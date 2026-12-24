use super::{
    canvas::{Canvas, CanvasStyle},
    game_window::GameWindow,
};
use glam::IVec2;
use std::time::{Duration, Instant};
use windows::{
    Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*},
    core::{Result, w},
};

/// A partly transparent window that never takes the focus and lets the mouse through.
pub struct LayeredWindow {
    handle: HWND,
    style: &'static CanvasStyle,
    canvas: Canvas,
    /// `None` until the canvas is shown for the first time.
    last_background_check: Option<Instant>,
}

impl LayeredWindow {
    pub fn new(style: &'static CanvasStyle) -> Result<Self> {
        let canvas = Canvas::new(style, 1.0)?;
        let flags =
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let (class, name) = (w!("STATIC"), w!("performance_101 overlay"));
        let handle = unsafe {
            CreateWindowExW(
                flags, class, name, WS_POPUP, 0, 0, 0, 0, None, None, None, None,
            )?
        };
        Ok(Self {
            handle,
            style,
            canvas,
            last_background_check: None,
        })
    }

    pub fn handle(&self) -> HWND {
        self.handle
    }

    pub fn size(&self) -> IVec2 {
        self.canvas.size()
    }

    /// Changes the scale if it is new. What the screen shows stays until the next [`Self::show`].
    pub fn set_scale(&mut self, scale: f32) -> Result<()> {
        if self.canvas.scale() != scale {
            self.canvas = Canvas::new(self.style, scale)?;
            self.last_background_check = None;
        }
        Ok(())
    }

    /// Checks how bright the game is behind the window, unless it did so a moment ago. Returns whether the
    /// window has to be drawn again for it.
    fn adapt_to_background(&mut self, game_window: &GameWindow, corner: IVec2) -> bool {
        const PERIOD: Duration = Duration::from_millis(30);
        let is_recent = |last: Instant| last.elapsed() < PERIOD;
        if self.last_background_check.is_some_and(is_recent) {
            return false;
        }
        self.last_background_check = Some(Instant::now());
        let background = unsafe { GetDCEx(Some(game_window.handle), None, DCX_CACHE) };
        let corner_in_game = corner - game_window.corner;
        let has_changed = self.canvas.adapt_to_background(background, corner_in_game);
        unsafe { ReleaseDC(Some(game_window.handle), background) };
        has_changed
    }

    pub fn hide(&self) {
        let _ = unsafe { ShowWindow(self.handle, SW_HIDE) };
    }

    /// Shows the window at this corner. Calls `draw` only if the window has to be drawn again.
    pub fn show(
        &mut self,
        game_window: &GameWindow,
        corner: IVec2,
        draw: impl FnOnce(&mut Canvas),
    ) -> Result<()> {
        let is_hidden = !unsafe { IsWindowVisible(self.handle) }.as_bool();
        let is_new = is_hidden || self.last_background_check.is_none();
        let has_adapted = self.adapt_to_background(game_window, corner);
        let mut area = RECT::default();
        unsafe { GetWindowRect(self.handle, &mut area)? };
        let has_moved = IVec2::new(area.left, area.top) != corner;
        if is_new || has_moved || has_adapted || self.style.is_animated {
            self.canvas.redraw(draw);
            self.present(corner)?;
        }
        if is_new {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
            unsafe { SetWindowPos(self.handle, Some(HWND_TOPMOST), 0, 0, 0, 0, flags)? };
        }
        Ok(())
    }

    fn present(&self, IVec2 { x, y }: IVec2) -> Result<()> {
        let IVec2 { x: cx, y: cy } = self.canvas.size();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        unsafe {
            UpdateLayeredWindow(
                self.handle,
                None,
                Some(&POINT { x, y }),
                Some(&SIZE { cx, cy }),
                Some(self.canvas.dc()),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }
}

impl Drop for LayeredWindow {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.handle) };
    }
}
