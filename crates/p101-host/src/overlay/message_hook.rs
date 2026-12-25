use glam::IVec2;
use std::{
    ffi::c_void,
    ptr::{null_mut, with_exposed_provenance_mut},
    sync::atomic::{AtomicPtr, Ordering::Relaxed},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::{ClientToScreen, PtInRect, ValidateRect},
        System::SystemServices::MK_LBUTTON,
        UI::WindowsAndMessaging::*,
    },
    core::Owned,
};

const PRESS: u32 = WM_APP;
const RELEASE: u32 = WM_APP + 1;
const RELEASE_ELSEWHERE: u32 = WM_APP + 2;

static WINDOWS: [AtomicPtr<c_void>; 2] = [const { AtomicPtr::new(null_mut()) }; 2];
static PRESSED: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

/// The points are the cursor's place on the screen.
pub enum MouseEvent {
    Press(IVec2),
    Release(IVec2),
    /// The button was released where the game gets no `WM_LBUTTONUP`: on its title bar, or outside of its window.
    ReleaseElsewhere,
}

impl MouseEvent {
    /// Call it on the window's thread in each update, or Windows takes the window for hung after five seconds.
    pub fn next(window: HWND) -> Option<Self> {
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, Some(window), 0, 0, PM_REMOVE) }.as_bool() {
            let cursor = IVec2::new(message.wParam.0 as i32, message.lParam.0 as i32);
            match message.message {
                PRESS => return Some(Self::Press(cursor)),
                RELEASE => return Some(Self::Release(cursor)),
                RELEASE_ELSEWHERE => return Some(Self::ReleaseElsewhere),
                WM_PAINT => {
                    let _ = unsafe { ValidateRect(Some(window), None) };
                }
                _ => {}
            }
        }
        None
    }
}

/// Only one may live at a time.
pub struct MessageHook {
    _hook: Option<Owned<HHOOK>>,
}

impl MessageHook {
    pub fn new(windows: [HWND; 2], game_window: HWND) -> Self {
        for (slot, window) in WINDOWS.iter().zip(windows) {
            slot.store(window.0, Relaxed);
        }
        PRESSED.store(null_mut(), Relaxed);
        let hook = unsafe {
            let thread_id = GetWindowThreadProcessId(game_window, None);
            SetWindowsHookExW(WH_GETMESSAGE, Some(Self::filter_message), None, thread_id)
        };
        let hook =
            hook.inspect_err(|error| tracing::warn!("overlay cannot be moved or resized: {error}"));
        Self {
            _hook: hook.ok().map(|hook| unsafe { Owned::new(hook) }),
        }
    }

    /// # Safety
    /// Only Windows may call this, as a `WH_GETMESSAGE` hook.
    unsafe extern "system" fn filter_message(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 && wparam.0 as u32 & PM_REMOVE.0 != 0 {
            let message = with_exposed_provenance_mut::<MSG>(lparam.0 as usize);
            Self::forward_press(unsafe { &mut *message });
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    fn forward_press(message: &mut MSG) {
        let is_held = message.wParam.0 as u32 & MK_LBUTTON.0 != 0;
        let event = match message.message {
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => PRESS,
            WM_LBUTTONUP => RELEASE,
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK | WM_NCLBUTTONUP => RELEASE_ELSEWHERE,
            WM_MOUSEMOVE if !is_held => RELEASE_ELSEWHERE,
            _ => return,
        };
        let mut window = HWND(PRESSED.swap(null_mut(), Relaxed));
        if event == PRESS {
            window = Self::window_at(Self::cursor(message)).unwrap_or_default();
            PRESSED.store(window.0, Relaxed);
        }
        if window.0.is_null() {
            return;
        }
        let POINT { x, y } = Self::cursor(message);
        let (x, y) = (WPARAM(x as usize), LPARAM(y as isize));
        let _ = unsafe { PostMessageW(Some(window), event, x, y) };
        if event != RELEASE_ELSEWHERE {
            message.message = WM_NULL;
        }
    }

    fn cursor(message: &MSG) -> POINT {
        let [x, y] = [message.lParam.0, message.lParam.0 >> 16].map(|axis| i32::from(axis as i16));
        let mut cursor = POINT { x, y };
        let _ = unsafe { ClientToScreen(message.hwnd, &mut cursor) };
        cursor
    }

    fn window_at(cursor: POINT) -> Option<HWND> {
        let windows = WINDOWS.iter().map(|window| HWND(window.load(Relaxed)));
        let mut visible = windows.filter(|&window| unsafe { IsWindowVisible(window) }.as_bool());
        visible.find(|&window| {
            let mut area = RECT::default();
            unsafe { GetWindowRect(window, &mut area).is_ok() && PtInRect(&area, cursor).as_bool() }
        })
    }
}
