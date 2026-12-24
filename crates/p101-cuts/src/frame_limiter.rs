//! The frame limiter, which the host skips only while the game's window is in front.

use crate::{
    Cuts,
    cut::{Cut, CutError},
};
use p101_engine::abi::Client;
use p101_hooks::Game;
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{GetWindowInfo, WINDOWINFO, WS_ACTIVECAPTION, WS_MINIMIZE},
};

static CUT: Cut = Cut::new("frame limiter");

impl Cuts {
    /// Returns whether to skip the frame limiter: only while the title bar of the game's window is
    /// active and the window is not minimized. The limiter chooses how long it sleeps by the same
    /// two. Returns `false` if they cannot be read.
    pub fn should_skip_frame_limiter(game: Game<'_>, client: *mut Client) -> bool {
        CUT.run(|| {
            let window = game.read_field(&game.engine().client.window, client)?;
            let mut info = WINDOWINFO {
                cbSize: size_of::<WINDOWINFO>() as u32,
                ..Default::default()
            };
            unsafe { GetWindowInfo(HWND(window), &mut info) }.map_err(|_| CutError::NoWindow)?;
            let is_active = info.dwWindowStatus == WS_ACTIVECAPTION.0;
            Ok(is_active && !info.dwStyle.contains(WS_MINIMIZE))
        })
    }
}
