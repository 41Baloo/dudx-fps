use glam::IVec2;
use p101_draw::has_game_window_class;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::ClientToScreen,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

/// The game's window, and the area in it where the overlay may lie. Lengths are in pixels.
pub struct GameWindow {
    pub handle: HWND,
    /// The upper left corner of the game's picture, on the screen.
    pub corner: IVec2,
    /// The upper left corner of the area, on the screen.
    pub area_corner: IVec2,
    pub area_size: IVec2,
    /// How much larger the overlay is drawn than at 96 DPI and a height of 1080. At least 1.
    pub scale: f32,
}

impl GameWindow {
    const MARGIN: f32 = 8.0;

    /// Returns the game's window, or `None` if it is not in front.
    pub fn in_foreground() -> Option<Self> {
        let handle = unsafe { GetForegroundWindow() };
        let mut process_id = 0;
        unsafe { GetWindowThreadProcessId(handle, Some(&mut process_id)) };
        let is_game = process_id == std::process::id() && has_game_window_class(handle);
        if !is_game || unsafe { IsIconic(handle) }.as_bool() {
            return None;
        }
        let (mut corner, mut client_area) = (POINT::default(), RECT::default());
        unsafe {
            ClientToScreen(handle, &mut corner).ok().ok()?;
            GetClientRect(handle, &mut client_area).ok()?;
        }
        let dpi_scale = unsafe { GetDpiForWindow(handle) } as f32 / 96.0;
        let scale = dpi_scale.max(client_area.bottom as f32 / 1080.0).max(1.0);
        let margin = (Self::MARGIN * scale) as i32;
        let corner = IVec2::new(corner.x, corner.y);
        Some(Self {
            handle,
            corner,
            area_corner: corner + margin,
            area_size: IVec2::new(client_area.right, client_area.bottom) - 2 * margin,
            scale,
        })
    }
}
