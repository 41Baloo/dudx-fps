use glam::IVec2;
use std::{
    ffi::c_void,
    ptr::{null_mut, with_exposed_provenance_mut},
    sync::atomic::{AtomicPtr, Ordering::Relaxed},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::{ClientToScreen, PtInRect},
        System::SystemServices::MK_LBUTTON,
        UI::WindowsAndMessaging::*,
    },
    core::Owned,
};

/// What the hook posts to our windows, a [`MouseEvent`] with the place of the cursor, x and y, as parameters.
const PRESS: u32 = WM_APP;
const RELEASE: u32 = WM_APP + 1;
const RELEASE_ELSEWHERE: u32 = WM_APP + 2;

/// The windows that the player can press while they are visible.
static WINDOWS: [AtomicPtr<c_void>; 2] = [const { AtomicPtr::new(null_mut()) }; 2];
/// The window that was pressed and not released yet, or null.
static PRESSED: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

/// What the left mouse button does to one of our windows, with the place of the cursor on the screen.
pub enum MouseEvent {
    Press(IVec2),
    Release(IVec2),
    /// The button was released where the game gets no `WM_LBUTTONUP`: on its title bar, or outside of its window.
    ReleaseElsewhere,
}

impl MouseEvent {
    /// Takes the next event of this window of the calling thread, or returns `None` if there is none. Call it in each
    /// update, and never let it ask for a range of messages: Windows takes a window for hung if its thread has not
    /// asked for messages of every kind for five seconds.
    pub fn next(window: HWND) -> Option<Self> {
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, Some(window), 0, 0, PM_REMOVE) }.as_bool() {
            let cursor = IVec2::new(message.wParam.0 as i32, message.lParam.0 as i32);
            match message.message {
                PRESS => return Some(Self::Press(cursor)),
                RELEASE => return Some(Self::Release(cursor)),
                RELEASE_ELSEWHERE => return Some(Self::ReleaseElsewhere),
                _ => {}
            }
        }
        None
    }
}

/// A hook of Windows on the messages of the game's thread, until this is dropped. Our windows let the mouse through, so
/// the game gets the presses on them. The hook hands these on to our windows and keeps them from the game. Only one may
/// live at a time.
pub struct MessageHook {
    _hook: Option<Owned<HHOOK>>,
}

impl MessageHook {
    /// Hooks the messages of the thread that owns the game's window. If that fails, our windows are shown but cannot be
    /// moved or resized.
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

    /// Runs on the game's thread for each message that it takes from its queue, or only looks at.
    ///
    /// # Safety
    /// Only Windows may call this, as a `WH_GETMESSAGE` hook.
    unsafe extern "system" fn filter_message(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 && wparam.0 as u32 & PM_REMOVE.0 != 0 {
            let message = with_exposed_provenance_mut::<MSG>(lparam.0 as usize);
            Self::forward_press(unsafe { &mut *message });
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    /// Hands a press on one of our windows and its release on to that window, and clears both messages. The game gets
    /// no message of a release outside its window. The first move without the button stands for that, and so does the
    /// next click on the title bar.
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

    /// Returns the cursor position in a mouse message, on the screen.
    fn cursor(message: &MSG) -> POINT {
        let [x, y] = [message.lParam.0, message.lParam.0 >> 16].map(|axis| i32::from(axis as i16));
        let mut cursor = POINT { x, y };
        let _ = unsafe { ClientToScreen(message.hwnd, &mut cursor) };
        cursor
    }

    /// Returns our visible window at this place on the screen, or `None` if there is none.
    fn window_at(cursor: POINT) -> Option<HWND> {
        let windows = WINDOWS.iter().map(|window| HWND(window.load(Relaxed)));
        let mut visible = windows.filter(|&window| unsafe { IsWindowVisible(window) }.as_bool());
        visible.find(|&window| {
            let mut area = RECT::default();
            unsafe { GetWindowRect(window, &mut area).is_ok() && PtInRect(&area, cursor).as_bool() }
        })
    }
}
