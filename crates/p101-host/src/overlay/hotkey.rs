use std::mem::replace;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_F9, VK_MENU, VK_SHIFT,
};

/// The key F9. Holding it counts as one press.
#[derive(Default)]
pub struct Hotkey {
    is_down: bool,
}

impl Hotkey {
    /// Returns whether the key was pressed since the last call. A press with Ctrl, Alt or Shift does not count. Call
    /// it while another program is in front too, or a key that is held since then counts as a new press.
    pub fn is_pressed(&mut self) -> bool {
        let is_down = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(key.0.into()) } < 0;
        let was_down = replace(&mut self.is_down, is_down(VK_F9));
        self.is_down && !was_down && ![VK_CONTROL, VK_MENU, VK_SHIFT].into_iter().any(is_down)
    }
}
