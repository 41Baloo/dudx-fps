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
    pub fn active_game_window(game: Game<'_>, client: *mut Client) -> Option<HWND> {
        CUT.run(|| {
            let window = HWND(game.read_field(&game.engine().client.window, client)?);
            let mut info = WINDOWINFO {
                cbSize: size_of::<WINDOWINFO>() as u32,
                ..Default::default()
            };
            unsafe { GetWindowInfo(window, &mut info) }.map_err(|_| CutError::NoWindow)?;
            let is_active = info.dwWindowStatus == WS_ACTIVECAPTION.0;
            let is_minimized = info.dwStyle.contains(WS_MINIMIZE);
            Ok((is_active && !is_minimized).then_some(window))
        })
    }
}
