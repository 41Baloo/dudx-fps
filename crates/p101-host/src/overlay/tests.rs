use super::{
    Overlay,
    canvas::{Canvas, CanvasStyle},
    fps_display::FpsDisplay,
    frame_times::FrameTimes,
    game_window::GameWindow,
    layered_window::LayeredWindow,
    message_hook::{MessageHook, MouseEvent},
    movable_window::MovableWindow,
    placement::Placement,
    watermark::Watermark,
};
use crate::refresh_rate_limit::RefreshRateLimit;
use glam::{IVec2, ivec2};
use std::{
    fs, iter,
    path::PathBuf,
    sync::{Mutex, PoisonError},
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::*, Graphics::Gdi::InvalidateRect, System::SystemServices::MK_LBUTTON,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

static MESSAGE_HOOK_LOCK: Mutex<()> = Mutex::new(());

fn game_window(area_corner: IVec2, area_size: IVec2, scale: f32) -> GameWindow {
    GameWindow {
        handle: HWND::default(),
        corner: IVec2::ZERO,
        area_corner,
        area_size,
        scale,
    }
}

fn assert_draws_within(style: &CanvasStyle, scale: f32, draw: impl FnOnce(&mut Canvas)) {
    let mut canvas = Canvas::new(style, scale).unwrap();
    canvas.redraw(draw);
    let width = canvas.size().x as usize;
    let rows: Vec<&[u32]> = canvas.pixels().chunks(width).collect();
    let is_lit = |pixel: &u32| *pixel != 0;
    let is_drawn = |part: &[&[u32]]| part.iter().any(|row| row.iter().any(is_lit));
    let (upper, lower) = rows.split_at(rows.len() / 2);
    assert!(is_drawn(upper) && is_drawn(lower));
    let sides = rows.iter().flat_map(|row| [&row[0], &row[width - 1]]);
    let mut edges = sides.chain(rows[0]).chain(rows[rows.len() - 1]);
    assert!(!edges.any(is_lit));
}

fn reaches_game(game_window: HWND, message: u32, held_buttons: usize, cursor: IVec2) -> bool {
    let position = LPARAM((cursor.y as isize) << 16 | cursor.x as u16 as isize);
    let handle = Some(game_window);
    let mut received = MSG::default();
    let mut receive = |removal| unsafe {
        assert!(PeekMessageW(&mut received, handle, message, message, removal).as_bool());
        received.message == message
    };
    unsafe { PostMessageW(handle, message, WPARAM(held_buttons), position) }.unwrap();
    assert!(receive(PM_NOREMOVE));
    receive(PM_REMOVE)
}

#[test]
fn draws_everything_within_its_window() {
    const HOUR: u64 = 3_600_000;
    let mut display = FpsDisplay::default();
    let slow_frames = [7, 200, HOUR, 9, 40, 80, 7].map(Duration::from_millis);
    let short_frames = iter::repeat_n(Duration::from_micros(500), 1000);
    for frame_time in slow_frames.into_iter().chain(short_frames) {
        display.update(FrameTimes::with_extra_frame(frame_time));
    }
    for scale in [1.0, 4.0 / 3.0, 2.0] {
        assert_draws_within(&FpsDisplay::STYLE, scale, |canvas| {
            display.draw(canvas, Some(144), true);
        });
        assert_draws_within(&Watermark::STYLE, scale, Watermark::draw);
    }
}

#[test]
fn follows_game_and_stays_visible() {
    let style = &Watermark::STYLE;
    let mut window = MovableWindow::new(style, PathBuf::new(), Placement::TOP_CENTER).unwrap();
    let handle = window.handle();
    let is_visible = || unsafe { IsWindowVisible(handle) }.as_bool();
    let mut was_visible_at_redraw = Vec::new();
    for (left, game_width, scale) in [
        (-20_000, 1000, 1.0),
        (-19_000, 600, 1.0),
        (-19_000, 600, 2.0),
        (-19_000, 600, 2.0001),
    ] {
        let game = game_window(ivec2(left, -20_000), ivec2(game_width, 500), scale);
        let draw = |_: &mut _| was_visible_at_redraw.push(is_visible());
        window.update(&game, draw).unwrap();
        let mut area = RECT::default();
        unsafe { GetWindowRect(handle, &mut area) }.unwrap();
        let width = area.right - area.left;
        assert_eq!(width, (style.size.x * scale) as i32);
        assert_eq!(area.left, left + (game_width - width) / 2);
        assert!(is_visible());
        assert_ne!(unsafe { GetForegroundWindow() }, handle);
    }
    assert_eq!(was_visible_at_redraw, [false, true, true, true]);
}

#[test]
fn watermark_stays_visible_when_fps_toggles() {
    let _lock = MESSAGE_HOOK_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let game = game_window(IVec2::splat(-20_000), ivec2(1000, 500), 1.0);
    let folder = tempfile::tempdir().unwrap();
    let mut overlay = Overlay::new(&game, folder.path()).unwrap();
    let is_visible = |window: &MovableWindow| unsafe { IsWindowVisible(window.handle()) }.as_bool();
    let watermark = (!cfg!(feature = "no-watermark")).then_some(true);
    for is_fps_hidden in [true, false, true, false] {
        overlay.update_windows(&game, is_fps_hidden).unwrap();
        assert_eq!(is_visible(&overlay.fps_window), !is_fps_hidden);
        assert_eq!(overlay.watermark_window.as_ref().map(is_visible), watermark);
    }
}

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

#[test]
fn left_drag_moves_and_left_click_enlarges() {
    const LEFT_HELD: usize = MK_LBUTTON.0 as usize;
    let _lock = MESSAGE_HOOK_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let style = &Watermark::STYLE;
    let size = style.size.as_ivec2();
    let game = game_window(IVec2::splat(-20_000), ivec2(1000, 500), 1.0);
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("watermark.txt");
    let saved = || Placement::load(&file).map(|saved| (saved.corner(&game, size), saved.scale));
    let new_window = |file| MovableWindow::new(style, file, Placement::TOP_CENTER).unwrap();
    let (mut window, window_of_game) = (new_window(file.clone()), new_window(PathBuf::new()));
    let game_handle = window_of_game.handle();
    let _message_hook = MessageHook::new([HWND::default(), window.handle()], game_handle);
    let reaches_game =
        |message, held_buttons, cursor| reaches_game(game_handle, message, held_buttons, cursor);
    let left_press_reaches_game = |cursor| reaches_game(WM_LBUTTONDOWN, LEFT_HELD, cursor);
    let left_release_reaches_game = |cursor| reaches_game(WM_LBUTTONUP, 0, cursor);
    let start = Placement::TOP_CENTER.corner(&game, size);
    let (thrown, dragged, elsewhere) = (start + 10, start + ivec2(-12, 5), start + 300);

    assert!(left_press_reaches_game(start));
    assert!(left_release_reaches_game(start));
    window.update(&game, |_| ()).unwrap();
    assert_eq!(saved(), None);

    assert!(!left_press_reaches_game(start));
    assert!(reaches_game(WM_MOUSEMOVE, LEFT_HELD, thrown));
    assert!(!left_release_reaches_game(thrown));
    window.update(&game, |_| ()).unwrap();
    assert_eq!(saved(), Some((thrown, 1.0)));

    assert!(!left_press_reaches_game(thrown));
    window.take_mouse_events(&game);
    for _ in 0..2 {
        window.move_left_press(&game, dragged);
    }
    assert_eq!(saved(), Some((thrown, 1.0)));
    assert!(reaches_game(WM_MOUSEMOVE, 0, elsewhere));
    window.update(&game, |_| ()).unwrap();
    assert_eq!(saved(), Some((dragged, 1.0)));

    assert!(left_press_reaches_game(elsewhere));
    assert!(left_release_reaches_game(dragged));
    assert!(!left_press_reaches_game(dragged));
    window.take_mouse_events(&game);
    assert_eq!(saved(), Some((dragged, 1.0)));
    assert!(!left_release_reaches_game(dragged + 3));
    window.update(&game, |_| ()).unwrap();
    assert_eq!(saved(), Some((dragged, 1.5)));

    for message in [WM_MOUSEMOVE, WM_NCLBUTTONUP, WM_NCLBUTTONDOWN] {
        assert!(!left_press_reaches_game(dragged));
        assert!(reaches_game(message, 0, elsewhere));
        assert!(left_release_reaches_game(elsewhere));
        window.update(&game, |_| ()).unwrap();
        assert_eq!(saved(), Some((dragged, 1.5)));
    }

    assert!(!left_press_reaches_game(dragged));
    window.hide();
    assert!(!left_release_reaches_game(elsewhere));
    assert!(left_press_reaches_game(dragged));
    window.update(&game, |_| ()).unwrap();
    assert_eq!(saved(), Some((dragged, 1.5)));

    window.begin_left_press(&game, dragged);
    window.move_left_press(&game, start - 5000);
    assert_eq!(saved(), Some((dragged, 1.5)));
    window.hide();
    assert_eq!(fs::read_to_string(&file).unwrap(), "0 0 1.5");
}

#[test]
fn right_click_switches_and_saves_limit() {
    let _lock = MESSAGE_HOOK_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let window_of_game = LayeredWindow::new(&Watermark::STYLE).unwrap();
    let game = GameWindow {
        handle: window_of_game.handle(),
        ..game_window(IVec2::splat(-20_000), ivec2(1000, 500), 1.0)
    };
    let folder = tempfile::tempdir().unwrap();
    let saved = |file| fs::read_to_string(folder.path().join(file)).unwrap_or_default();
    let mut overlay = Overlay::new(&game, folder.path()).unwrap();
    let mut limit = || {
        overlay.update_windows(&game, false).unwrap();
        (RefreshRateLimit::is_on(), saved("refresh_rate_limit.txt"))
    };
    let reaches_game = |message, cursor| reaches_game(game.handle, message, 0, cursor);
    let right_click_reaches_game = |start, end| {
        [
            reaches_game(WM_RBUTTONDOWN, start),
            reaches_game(WM_RBUTTONUP, end),
        ]
    };
    let place = |placement: Placement, style: &CanvasStyle| {
        placement.corner(&game, style.size.as_ivec2()) + 1
    };
    let fps = place(Placement::TOP_CENTER, &FpsDisplay::STYLE);
    let watermark = place(Placement::BELOW_GAME_BUTTONS, &Watermark::STYLE);
    let elsewhere = fps + 200;
    assert_eq!(limit(), (false, "".into()));

    for [start, end] in [[elsewhere, fps], [watermark, watermark]] {
        assert_eq!(right_click_reaches_game(start, end), [true, true]);
        assert_eq!(limit(), (false, "".into()));
    }
    assert_eq!(right_click_reaches_game(fps, elsewhere), [false, false]);
    assert_eq!(limit(), (false, "".into()));

    for (right_press, is_on, text) in [
        (WM_RBUTTONDOWN, true, "on"),
        (WM_RBUTTONDBLCLK, false, "off"),
    ] {
        assert!(!reaches_game(right_press, fps));
        assert!(reaches_game(WM_MOUSEMOVE, fps));
        assert!(!reaches_game(WM_RBUTTONUP, fps));
        assert_eq!(limit(), (is_on, text.into()));
    }

    assert!(!reaches_game(WM_LBUTTONDOWN, fps));
    assert_eq!(right_click_reaches_game(fps, fps), [false, false]);
    assert!(!reaches_game(WM_LBUTTONUP, fps));
    assert_eq!(limit(), (true, "on".into()));
    assert_eq!(saved("overlay.txt"), "0.5 0 1.5");

    RefreshRateLimit::toggle(&folder.path().join("missing"));
    assert!(!RefreshRateLimit::is_on());
}
