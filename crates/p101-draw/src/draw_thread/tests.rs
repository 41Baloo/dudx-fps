mod add_on;
mod locks;
mod other_devices;
mod state_blocks;
mod world;

use super::{
    call_target::CallTarget,
    device_hooks::{self, D3DERR_DEVICELOST, DeviceVtable},
    draw_loop::{DrawLoop, StopReason},
    loop_control::{LoopControl, StartError},
};
use crate::{
    DrawThread, PresentCounts,
    buffer::Buffer,
    testing::{Screenshot, TestDevice},
};
use p101_hooks::{
    Shutdown,
    testing::{TestProcess, on_game_thread},
};
use p101_mirror::{live::LiveMirror, plan::FramePlan};
use std::{
    ffi::c_void,
    ptr::{self, null, null_mut},
    sync::{
        Mutex,
        mpsc::{self, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::{Direct3D9::*, Gdi::RGNDATA},
        UI::WindowsAndMessaging::*,
    },
    core::{HRESULT, Interface},
};

const TIMEOUT: Duration = Duration::from_secs(20);
const SHORT_DELAY: Duration = Duration::from_millis(200);

type BeforePresent = Box<dyn FnMut(&IDirect3DDevice9) -> Option<HRESULT> + Send>;

/// What the running test does before Direct3D's `Present`, or in its place if it returns a result.
static BEFORE_PRESENT: Mutex<Option<BeforePresent>> = Mutex::new(None);

/// Runs [`BEFORE_PRESENT`]. A `Present` that is not of the draw thread must find neither a loop nor its
/// lock in use.
fn before_present(device: &IDirect3DDevice9) -> Option<HRESULT> {
    if thread::current().name() != Some("p101 draw") {
        wait_until(|| !DrawLoop::is_running());
    }
    BEFORE_PRESENT.lock().unwrap().as_mut()?(device)
}

fn wait_until(mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < TIMEOUT, "waited too long");
        thread::sleep(Duration::from_millis(1));
    }
}

type Vertex = [f32; 6];

struct TestGame {
    device: TestDevice,
    vertex_buffer: IDirect3DVertexBuffer9,
}

impl Drop for TestGame {
    fn drop(&mut self) {
        DrawLoop::stop("test", StopReason::Requested);
        if let Ok(mut before_present) = BEFORE_PRESENT.lock() {
            before_present.take();
        }
    }
}

impl TestGame {
    const STRIP_VERTICES: usize = 4;
    const STRIPS: usize = 3;

    /// Makes this thread the game's.
    fn new() -> Self {
        on_game_thread(|_| ());
        let device = TestDevice::new();
        DeviceVtable::install(&device.device).unwrap();
        device_hooks::before_present(before_present);
        let vertex_buffer = Self::create_vertex_buffer(&device);
        Self {
            device,
            vertex_buffer,
        }
    }

    fn running() -> Self {
        let game = Self::new();
        game.use_strips().unwrap();
        game.start_loop().unwrap();
        game
    }

    fn start_loop(&self) -> Result<(), StartError> {
        LoopControl::start_loop(&self.device.device)
    }

    /// Replaces what runs before each `Present`.
    fn before_present(
        &self,
        run: impl FnMut(&IDirect3DDevice9) -> Option<HRESULT> + Send + 'static,
    ) {
        *BEFORE_PRESENT.lock().unwrap() = Some(Box::new(run));
    }

    /// Returns the picture of each frame that is presented from now on.
    fn presented(&self) -> mpsc::Receiver<Screenshot> {
        let (sender, screenshots) = mpsc::channel();
        self.before_present(move |device| {
            let _ = sender.send(Screenshot::read(device));
            None
        });
        screenshots
    }

    /// Presents a frame and waits until the draw thread is in its `Present`. It stays there until the
    /// sender is dropped.
    fn block_draw_thread(&self) -> mpsc::Sender<()> {
        let (blocked, is_blocked) = mpsc::channel();
        let (release, released) = mpsc::channel();
        self.before_present(move |_| {
            let _ = blocked.send(());
            let _ = released.recv();
            None
        });
        self.present().unwrap();
        is_blocked.recv_timeout(TIMEOUT).unwrap();
        release
    }

    fn create_vertex_buffer(device: &TestDevice) -> IDirect3DVertexBuffer9 {
        let length = Self::STRIPS * Self::STRIP_VERTICES * size_of::<Vertex>();
        let usage = D3DUSAGE_DYNAMIC | D3DUSAGE_WRITEONLY;
        device.create_vertex_buffer(length, usage, D3DPOOL_DEFAULT)
    }

    fn reference_count(&self) -> u32 {
        let device = IDirect3DDevice9::clone(&self.device.device);
        let release = Interface::vtable(&device).base__.Release;
        unsafe { release(device.into_raw()) }
    }

    fn set_render_state(&self, state: D3DRENDERSTATETYPE, value: u32) {
        unsafe { self.device.device.SetRenderState(state, value) }.unwrap();
    }

    fn render_state(&self, state: D3DRENDERSTATETYPE) -> u32 {
        let mut value = 0;
        unsafe { self.device.device.GetRenderState(state, &mut value) }.unwrap();
        value
    }

    fn write_strip(&self, index: usize, left: f32, flags: i32) {
        self.lock_strip(index, flags)(left);
    }

    /// Returns what writes the strip and unlocks the buffer.
    fn lock_strip(&self, index: usize, flags: i32) -> impl FnOnce(f32) {
        let (bytes, mut start) = (Self::STRIP_VERTICES * size_of::<Vertex>(), null_mut());
        let offset = (index * bytes) as u32;
        unsafe { (self.vertex_buffer).Lock(offset, bytes as u32, &mut start, flags as u32) }
            .unwrap();
        assert!(start.addr().is_multiple_of(16));
        move |left| {
            let corner = |[x, y]: [f32; 2]| [left + x, y, 0.5, 1.0, 0.5, 0.5];
            let strip = [[0., 0.], [16., 0.], [0., 64.], [16., 64.]].map(corner);
            unsafe {
                start.cast::<[Vertex; Self::STRIP_VERTICES]>().write(strip);
                self.vertex_buffer.Unlock().unwrap();
            }
        }
    }

    fn use_strips(&self) -> windows::core::Result<()> {
        let device = &self.device.device;
        unsafe {
            device.SetFVF(D3DFVF_XYZRHW | D3DFVF_TEX1)?;
            device.SetStreamSource(0, &self.vertex_buffer, 0, size_of::<Vertex>() as u32)
        }
    }

    fn draw_strip(&self, index: usize) -> windows::core::Result<()> {
        let first_vertex = (index * Self::STRIP_VERTICES) as u32;
        unsafe { (self.device.device).DrawPrimitive(D3DPT_TRIANGLESTRIP, first_vertex, 2) }
    }

    /// Checks that the first strips of the buffer begin at these places.
    fn check_strips(&self, places: &[usize]) {
        let screenshot = self.screenshot(|| {
            self.use_strips().unwrap();
            (0..places.len()).for_each(|index| self.draw_strip(index).unwrap());
        });
        for left in places {
            assert_ne!(screenshot.color(left + 1, 0), screenshot.color(left - 1, 0));
        }
    }

    /// Returns the picture of a scene. Ends the loop.
    fn screenshot(&self, draw: impl FnOnce()) -> Screenshot {
        self.device.clear();
        unsafe { self.device.device.BeginScene() }.unwrap();
        draw();
        unsafe { self.device.device.EndScene() }.unwrap();
        self.device.take_screenshot()
    }

    fn bind_new_texture(&self, color: [u8; 3]) {
        let device = &self.device.device;
        let texture = TestDevice::create_texture(device, color);
        unsafe { device.SetTexture(0, &texture) }.unwrap();
    }

    /// Draws a frame of many kinds of calls. The texture, the strips and a setting differ from frame to frame.
    fn draw(&self, frame: u8) {
        const RED_ONLY: u32 = 1;
        let (device, left) = (&self.device.device, f32::from(frame));
        self.device.clear();
        unsafe { device.BeginScene() }.unwrap();
        if frame.is_multiple_of(4) {
            self.bind_new_texture([0x40, 0x20 + frame, 0x10]);
        }
        self.write_strip(0, left, D3DLOCK_DISCARD);
        self.write_strip(1, 48. - left, D3DLOCK_NOOVERWRITE);
        self.use_strips().unwrap();
        let block = unsafe { device.CreateStateBlock(D3DSBT_ALL) }.unwrap();
        self.set_render_state(D3DRS_COLORWRITEENABLE, RED_ONLY);
        self.draw_strip(0).unwrap();
        unsafe { block.Apply() }.unwrap();
        self.draw_strip(1).unwrap();
        unsafe { device.EndScene() }.unwrap();
    }

    fn present(&self) -> windows::core::Result<()> {
        let device = &self.device.device;
        unsafe { device.Present(null(), null(), HWND::default(), null()) }
    }
}

/// While the draw thread is blocked, frames queue up, and it drops all but the last.
#[test]
fn shows_same_pixels_with_draw_thread() {
    const LAST_FRAME: u8 = 7;
    let game = TestGame::new();
    let last_picture = |unblock: Option<mpsc::Sender<()>>| {
        for frame in 0..LAST_FRAME {
            game.draw(frame);
            game.present().unwrap();
        }
        game.draw(LAST_FRAME);
        drop(unblock);
        game.device.take_screenshot()
    };
    let expected = last_picture(None);
    let [left, right] = [8, 55].map(|x| expected.color(x, 0));
    assert_eq!([left, right], [[0x40, 0, 0], [0x40, 0x24, 0x10]]);
    game.start_loop().unwrap();
    assert!(last_picture(None) == expected);
    game.start_loop().unwrap();
    let blocked = game.block_draw_thread();
    assert!(last_picture(Some(blocked)) == expected);
}

/// The shutdown waits for the end of the loop meanwhile, but not forever.
#[test]
fn game_waits_for_late_draw_thread() {
    let game = TestGame::new();
    game.start_loop().unwrap();
    let blocked = game.block_draw_thread();
    thread::scope(|threads| {
        let released_at = threads.spawn(|| {
            let start = Instant::now();
            DrawThread::wait_for_loop_end();
            assert!(start.elapsed() > DrawThread::SHUTDOWN_TIMEOUT);
            thread::sleep(SHORT_DELAY);
            let released_at = Instant::now();
            drop(blocked);
            released_at
        });
        (0..40).for_each(|_| game.present().unwrap());
        assert!(Instant::now() > released_at.join().unwrap() && DrawLoop::is_running());
    });
}

/// Direct3D may send a message from the draw thread, which the waiting thread has to answer.
#[test]
fn window_message_resets_nothing_during_wait() {
    unsafe extern "system" fn reset_on_message(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message != WM_APP {
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
        let (device, mut parameters) = (lparam.0 as *mut c_void, D3DPRESENT_PARAMETERS::default());
        let device = unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }.unwrap();
        let mut reset = || unsafe { device.Reset(&mut parameters) }.map_err(|error| error.code());
        let results = [reset(), CallTarget::run_direct(reset)];
        LRESULT((results == [Err(D3DERR_DEVICELOST); 2]).into())
    }
    let game = TestGame::new();
    let window = game.device.window;
    unsafe { SetWindowLongPtrW(window, GWLP_WNDPROC, reset_on_message as *const () as isize) };
    let (window, (sender, answers)) = (window.0.addr(), mpsc::channel());
    game.before_present(move |device| {
        let (window, device) = (HWND(window as *mut c_void), device.as_raw());
        let device = Some(LPARAM(device as isize));
        let _ = sender.send(unsafe { SendMessageW(window, WM_APP, None, device) });
        None
    });
    game.start_loop().unwrap();
    game.present().unwrap();
    DrawLoop::stop("test", StopReason::Requested);
    assert_eq!(answers.try_recv(), Ok(LRESULT(1)));
}

#[test]
fn reports_device_lost_to_game() {
    let game = TestGame::new();
    game.before_present(|_| Some(D3DERR_DEVICELOST));
    game.start_loop().unwrap();
    let mut error = None;
    wait_until(|| {
        error = game.present().err();
        error.is_some()
    });
    assert_eq!(error.unwrap().code(), D3DERR_DEVICELOST);
    assert!(!DrawLoop::is_running());
}

#[test]
fn second_thread_survives_restarts() {
    const RUNS: u32 = 300;
    let game = TestGame::new();
    let device = &game.device.device;
    let count_before = game.reference_count();
    thread::scope(|threads| {
        let (_running, stopped) = mpsc::channel::<()>();
        threads.spawn(move || {
            while stopped.try_recv() == Err(TryRecvError::Empty) {
                unsafe { device.SetRenderState(D3DRS_BLENDFACTOR, 0) }.unwrap();
            }
        });
        for run in 0..RUNS {
            game.start_loop().unwrap();
            game.present().unwrap();
            game.set_render_state(D3DRS_TEXTUREFACTOR, run);
            let second_thread_stops_loop = run % 2 == 0;
            wait_until(|| !second_thread_stops_loop || !DrawLoop::is_running());
            DrawLoop::stop("test", StopReason::Requested);
            assert_eq!(game.render_state(D3DRS_TEXTUREFACTOR), run);
        }
    });
    assert_eq!(count_before, game.reference_count());
}
