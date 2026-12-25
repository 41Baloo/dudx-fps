use glam::IVec2;
use p101_hooks::LoadedModule;
use std::{
    ffi::c_void,
    ptr::{null_mut, with_exposed_provenance_mut},
    sync::atomic::{AtomicBool, AtomicPtr, Ordering::Relaxed},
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

const LEFT_PRESS: u32 = WM_APP;
const LEFT_RELEASE: u32 = WM_APP + 1;
const LEFT_RELEASE_ELSEWHERE: u32 = WM_APP + 2;
const RIGHT_CLICK: u32 = WM_APP + 3;

static FPS_WINDOW: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static WATERMARK_WINDOW: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static LEFT_PRESSED_WINDOW: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static IS_RIGHT_PRESSED: AtomicBool = AtomicBool::new(false);

/// The points are the cursor's place on the screen.
pub enum MouseEvent {
    LeftPress(IVec2),
    LeftRelease(IVec2),
    /// Where the game gets no `WM_LBUTTONUP`: on its title bar, or outside its window.
    LeftReleaseElsewhere,
    RightClick,
}

impl MouseEvent {
    /// Call it on the window's thread in each update, or Windows takes the window for hung after five seconds.
    pub fn next(window: HWND) -> Option<Self> {
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, Some(window), 0, 0, PM_REMOVE) }.as_bool() {
            let cursor = IVec2::new(message.wParam.0 as i32, message.lParam.0 as i32);
            match message.message {
                LEFT_PRESS => return Some(Self::LeftPress(cursor)),
                LEFT_RELEASE => return Some(Self::LeftRelease(cursor)),
                LEFT_RELEASE_ELSEWHERE => return Some(Self::LeftReleaseElsewhere),
                RIGHT_CLICK => return Some(Self::RightClick),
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
    pub fn new([fps_window, watermark_window]: [HWND; 2], game_window: HWND) -> Self {
        FPS_WINDOW.store(fps_window.0, Relaxed);
        WATERMARK_WINDOW.store(watermark_window.0, Relaxed);
        LEFT_PRESSED_WINDOW.store(null_mut(), Relaxed);
        IS_RIGHT_PRESSED.store(false, Relaxed);
        let hook = unsafe {
            let thread_id = GetWindowThreadProcessId(game_window, None);
            SetWindowsHookExW(WH_GETMESSAGE, Some(Self::filter_message), None, thread_id)
        };
        let hook = hook.inspect_err(|error| tracing::warn!("overlay takes no clicks: {error}"));
        Self {
            _hook: hook.ok().map(|hook| unsafe { Owned::new(hook) }),
        }
    }

    /// # Safety
    /// Only Windows may call this, as a `WH_GETMESSAGE` hook.
    unsafe extern "system" fn filter_message(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 && wparam.0 as u32 & PM_REMOVE.0 != 0 {
            let message = unsafe { &mut *with_exposed_provenance_mut::<MSG>(lparam.0 as usize) };
            Self::forward_left_button(message);
            Self::forward_right_button(message);
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    fn forward_left_button(message: &mut MSG) {
        let is_left_held = message.wParam.0 as u32 & MK_LBUTTON.0 != 0;
        let event = match message.message {
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => LEFT_PRESS,
            WM_LBUTTONUP => LEFT_RELEASE,
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK | WM_NCLBUTTONUP => LEFT_RELEASE_ELSEWHERE,
            WM_MOUSEMOVE if !is_left_held => LEFT_RELEASE_ELSEWHERE,
            _ => return,
        };
        let mut window = HWND(LEFT_PRESSED_WINDOW.swap(null_mut(), Relaxed));
        if event == LEFT_PRESS {
            window = Self::window_at(Self::cursor(message)).unwrap_or_default();
            LEFT_PRESSED_WINDOW.store(window.0, Relaxed);
        }
        if window.0.is_null() {
            return;
        }
        let POINT { x, y } = Self::cursor(message);
        let (x, y) = (WPARAM(x as usize), LPARAM(y as isize));
        let _ = unsafe { PostMessageW(Some(window), event, x, y) };
        if event != LEFT_RELEASE_ELSEWHERE {
            message.message = WM_NULL;
        }
    }

    fn forward_right_button(message: &mut MSG) {
        let is_press = match message.message {
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => true,
            WM_RBUTTONUP => false,
            _ => return,
        };
        let fps_window = Some(HWND(FPS_WINDOW.load(Relaxed)));
        let is_over_fps = Self::window_at(Self::cursor(message)) == fps_window;
        let was_pressed = IS_RIGHT_PRESSED.swap(is_press && is_over_fps, Relaxed);
        let is_ours = if is_press { is_over_fps } else { was_pressed };
        if !is_ours {
            return;
        }
        message.message = WM_NULL;
        if !is_press && is_over_fps {
            let _ = unsafe { PostMessageW(fps_window, RIGHT_CLICK, WPARAM(0), LPARAM(0)) };
        }
    }

    fn cursor(message: &MSG) -> POINT {
        let [x, y] = [message.lParam.0, message.lParam.0 >> 16].map(|axis| i32::from(axis as i16));
        let mut cursor = POINT { x, y };
        let _ = unsafe { ClientToScreen(message.hwnd, &mut cursor) };
        cursor
    }

    fn window_at(cursor: POINT) -> Option<HWND> {
        let windows = [&FPS_WINDOW, &WATERMARK_WINDOW].map(|window| HWND(window.load(Relaxed)));
        windows.into_iter().find(|&window| {
            let mut area = RECT::default();
            unsafe {
                (LoadedModule::is_wine() || IsWindowVisible(window).as_bool())
                    && GetWindowRect(window, &mut area).is_ok()
                    && PtInRect(&area, cursor).as_bool()
            }
        })
    }
}
