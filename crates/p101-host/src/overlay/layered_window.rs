use super::{
    canvas::{Canvas, CanvasStyle},
    game_window::GameWindow,
};
use glam::IVec2;
use p101_hooks::LoadedModule;
use std::time::{Duration, Instant};
use windows::{
    Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*},
    core::{Result, w},
};

pub struct LayeredWindow {
    handle: HWND,
    style: &'static CanvasStyle,
    canvas: Canvas,
    is_sprite: bool,
    sprite_area: Option<[IVec2; 3]>,
    /// `None` until the canvas is shown for the first time.
    last_background_check: Option<Instant>,
}

impl LayeredWindow {
    pub fn new(style: &'static CanvasStyle) -> Result<Self> {
        let is_sprite = LoadedModule::is_wine();
        let canvas = Canvas::new(style, 1.0, is_sprite)?;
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
            is_sprite,
            sprite_area: None,
            last_background_check: None,
        })
    }

    pub fn handle(&self) -> HWND {
        self.handle
    }

    pub fn size(&self) -> IVec2 {
        self.canvas.size()
    }

    pub fn is_visible(&self) -> bool {
        if self.is_sprite {
            return self.style.slot.is_drawn();
        }
        unsafe { IsWindowVisible(self.handle) }.as_bool()
    }

    /// What the screen shows stays until the next [`Self::show`].
    pub fn set_scale(&mut self, scale: f32) -> Result<()> {
        if self.canvas.scale() != scale {
            self.canvas = Canvas::new(self.style, scale, self.is_sprite)?;
            self.sprite_area = None;
            self.last_background_check = None;
        }
        Ok(())
    }

    /// Returns whether the window has to be drawn again.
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

    pub fn hide(&mut self) {
        if self.is_sprite {
            if self.sprite_area.take().is_some() {
                self.style.slot.hide();
                let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE;
                let _ = unsafe { SetWindowPos(self.handle, None, 0, 0, 0, 0, flags) };
            }
            return;
        }
        let _ = unsafe { ShowWindow(self.handle, SW_HIDE) };
    }

    /// Calls `draw` only if the window has to be drawn again.
    pub fn show(
        &mut self,
        game_window: &GameWindow,
        corner: IVec2,
        draw: impl FnOnce(&mut Canvas),
    ) -> Result<()> {
        if self.is_sprite {
            return self.show_sprite(game_window, corner, draw);
        }
        let is_new = !self.is_visible() || self.last_background_check.is_none();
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

    fn show_sprite(
        &mut self,
        game: &GameWindow,
        corner: IVec2,
        draw: impl FnOnce(&mut Canvas),
    ) -> Result<()> {
        let size = self.size();
        let area = [corner, game.corner, game.client_size];
        let has_moved = self.sprite_area.replace(area) != Some(area);
        if has_moved {
            let flags = SWP_NOACTIVATE | SWP_NOZORDER;
            unsafe { SetWindowPos(self.handle, None, corner.x, corner.y, size.x, size.y, flags)? };
        }
        if has_moved || self.style.is_animated {
            self.canvas.redraw(draw);
            let client_size = game.client_size.max(IVec2::ONE).as_vec2();
            let share = |point: IVec2| (point - game.corner).as_vec2() / client_size;
            let ([left, top], [right, bottom]) =
                (share(corner).into(), share(corner + size).into());
            let area = [left, top, right, bottom];
            self.canvas.show_sprite(self.style.slot, area);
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
        if self.is_sprite {
            self.style.slot.hide();
        }
        let _ = unsafe { DestroyWindow(self.handle) };
    }
}
