use super::message_hook::MouseEvent;
use windows::{
    Win32::{Graphics::Gdi::InvalidateRect, UI::WindowsAndMessaging::*},
    core::w,
};

/// Wine asks our windows to paint, and repeats that until they do. The game would hang.
#[test]
fn request_to_paint_comes_once() {
    let (flags, class, style) = (WS_EX_NOACTIVATE, w!("STATIC"), WS_POPUP | WS_VISIBLE);
    let window = unsafe {
        CreateWindowExW(
            flags, class, None, style, -20_000, -20_000, 1, 1, None, None, None, None,
        )
    };
    let window = window.unwrap();
    let mut message = MSG::default();
    let mut is_asked_to_paint = || unsafe {
        PeekMessageW(&mut message, Some(window), WM_PAINT, WM_PAINT, PM_NOREMOVE).as_bool()
    };
    unsafe { InvalidateRect(Some(window), None, false) }.unwrap();
    assert!(is_asked_to_paint());
    assert!(MouseEvent::next(window).is_none());
    assert!(!is_asked_to_paint());
    unsafe { DestroyWindow(window) }.unwrap();
}
