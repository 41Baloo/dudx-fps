//! Tracks the device of a small Direct3D program.

use p101_draw::{
    DrawThread, PresentCounts,
    testing::{OffscreenDevice, TestDevice},
};
use p101_hooks::{Shutdown, testing::on_game_thread};
use p101_mirror::{
    live::{LiveMirror, PlanQueue},
    plan::FramePlan,
};
use p101_scene::{stream::Epoch, world_split::WorldFallback};
use std::{ptr::null, thread, time::Duration};
use windows::{
    Win32::{Foundation::HWND, Graphics::Direct3D9::*},
    core::{Interface, w},
};

struct TestGame {
    device: TestDevice,
}

impl TestGame {
    fn new(direct3d: &IDirect3D9, samples: D3DMULTISAMPLE_TYPE) -> Self {
        let device = TestDevice::for_game(direct3d, samples, D3DPRESENT_INTERVAL_ONE);
        let game = Self { device };
        game.assert_vsync_is_off();
        game
    }

    fn present(&self) {
        let device = &self.device.device;
        unsafe { device.Present(null(), null(), HWND::default(), null()) }.unwrap();
    }

    fn reset(&self) {
        let interval = D3DPRESENT_INTERVAL_ONE as u32;
        let mut parameters = self.device.parameters();
        parameters.PresentationInterval = interval;
        unsafe { self.device.device.Reset(&mut parameters) }.unwrap();
        assert_eq!(parameters.PresentationInterval, interval);
        self.assert_vsync_is_off();
    }

    /// The game always asks for vsync.
    fn assert_vsync_is_off(&self) {
        let interval = self.device.parameters().PresentationInterval;
        assert_eq!(interval, D3DPRESENT_INTERVAL_IMMEDIATE as u32);
    }
}

fn present_counts() -> [u64; 2] {
    let counts = on_game_thread(PresentCounts::now);
    [counts.by_game, counts.by_draw_thread]
}

fn has_draw_loop() -> bool {
    on_game_thread(DrawThread::ready_loop_id) != Err(WorldFallback::NoDrawLoop)
}

/// Lets the loop start with the next `Present`.
fn enable_draw_loop(plans: &PlanQueue) {
    plans.force_push(FramePlan {
        epoch: Epoch { number: 1 },
        number: 1,
        timestamp: Duration::MAX,
        ..FramePlan::default()
    });
    on_game_thread(|game| DrawThread::set_enabled(game, true));
}

fn start_draw_loop(game: &TestGame, plans: &PlanQueue) {
    enable_draw_loop(plans);
    game.present();
    assert!(has_draw_loop());
}

fn check_present_counts(game: &TestGame) {
    let [by_game, by_draw_thread] = present_counts();
    game.device.record_state_block();
    game.present();
    let device = &game.device.device;
    let present = || unsafe { device.Present(null(), null(), HWND::default(), null()) };
    thread::scope(|scope| scope.spawn(present).join().unwrap()).unwrap();
    assert_eq!(present_counts(), [by_game + 1, by_draw_thread]);
}

/// Checks that another device on the game's window ends the loop, and that the next one is for the device
/// that the game presents.
fn check_other_device(game: &TestGame, direct3d: &IDirect3D9, plans: &PlanQueue) {
    let (window, mut parameters) = (game.device.window, game.device.parameters());
    let interval = D3DPRESENT_INTERVAL_ONE as u32;
    parameters.PresentationInterval = interval;
    start_draw_loop(game, plans);
    for threads in [0, D3DCREATE_MULTITHREADED] {
        let behavior = (D3DCREATE_HARDWARE_VERTEXPROCESSING | threads) as u32;
        let (adapter, kind, mut other) = (D3DADAPTER_DEFAULT, D3DDEVTYPE_HAL, None);
        unsafe {
            direct3d.CreateDevice(adapter, kind, window, behavior, &mut parameters, &mut other)
        }
        .unwrap();
        assert_eq!(parameters.PresentationInterval, interval);
        assert!(!has_draw_loop());
        start_draw_loop(game, plans);
        drop(other);
        game.present();
        assert!(has_draw_loop());
    }
    on_game_thread(|game| DrawThread::set_enabled(game, false));
}

/// Checks that our `Present`, called by an add-on that has saved it, does nothing but present if the
/// device lacks our vtable.
fn check_saved_present(game: &TestGame, direct3d: &IDirect3D9, plans: &PlanQueue) {
    let behavior = (D3DCREATE_HARDWARE_VERTEXPROCESSING | D3DCREATE_MULTITHREADED) as u32;
    let parameters = game.device.parameters();
    let other = OffscreenDevice::new(direct3d, w!("STATIC"), behavior, parameters);
    let present = Interface::vtable(&*game.device.device).Present;
    let (device, counts) = (other.device.as_raw(), present_counts());
    enable_draw_loop(plans);
    unsafe { present(device, null(), null(), HWND::default(), null()) }.unwrap();
    assert!(!has_draw_loop());
    assert_eq!(present_counts(), counts);
    on_game_thread(|game| DrawThread::set_enabled(game, false));
}

/// Checks that after a shutdown the game's next device keeps the vsync that the game asks for.
fn check_shutdown(direct3d: &IDirect3D9) {
    Shutdown::request("the test");
    let device = TestDevice::for_game(direct3d, D3DMULTISAMPLE_NONE, D3DPRESENT_INTERVAL_ONE);
    let interval = device.parameters().PresentationInterval;
    assert_eq!(interval, D3DPRESENT_INTERVAL_ONE as u32);
}

#[test]
fn tracks_the_device_of_the_game() {
    let plans = LiveMirror::plan_queue();
    DrawThread::set_plan_source(plans.clone());
    let direct3d = OffscreenDevice::create_direct3d();
    unsafe { DrawThread::hook_device_creation(direct3d.as_raw()) };
    for samples in [0, 4] {
        let game = TestGame::new(&direct3d, D3DMULTISAMPLE_TYPE(samples));
        check_present_counts(&game);
        check_other_device(&game, &direct3d, &plans);
        check_saved_present(&game, &direct3d, &plans);
        start_draw_loop(&game, &plans);
        game.reset();
        assert!(!has_draw_loop());
        start_draw_loop(&game, &plans);
    }
    check_shutdown(&direct3d);
}
