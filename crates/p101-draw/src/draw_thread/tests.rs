mod world;

use super::{
    device_hooks::DeviceVtable,
    draw_loop::{DrawLoop, StopReason},
    loop_control::LoopControl,
};
use crate::{
    DrawThread,
    testing::{Screenshot, TestDevice},
};
use p101_hooks::testing::on_game_thread;
use std::{
    ffi::c_void,
    ptr::{self, null, null_mut},
    sync::{
        Mutex, OnceLock,
        mpsc::{self, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::{Direct3D9::*, Gdi::RGNDATA},
    },
    core::{HRESULT, Interface},
};

const TIMEOUT: Duration = Duration::from_secs(20);

type BeforePresent = Box<dyn FnMut(&IDirect3DDevice9) -> Option<HRESULT> + Send>;

/// What the running test does before Direct3D's `Present`, or in its place if it returns a result.
static BEFORE_PRESENT: Mutex<Option<BeforePresent>> = Mutex::new(None);
/// Direct3D's methods, and then those with a `Present` that runs [`BEFORE_PRESENT`] first.
static METHODS: OnceLock<[IDirect3DDevice9_Vtbl; 2]> = OnceLock::new();

pub fn changed_methods() -> Option<&'static IDirect3DDevice9_Vtbl> {
    METHODS.get().map(|[_, changed]| changed)
}

unsafe extern "system" fn present(
    device: *mut c_void,
    source: *const RECT,
    destination: *const RECT,
    window: HWND,
    dirty: *const RGNDATA,
) -> HRESULT {
    let borrowed = unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }.unwrap();
    let mut before_present = BEFORE_PRESENT.lock().unwrap();
    let result = before_present.as_mut().and_then(|run| run(borrowed));
    drop(before_present);
    let original = METHODS.get().unwrap()[0].Present;
    result.unwrap_or_else(|| unsafe { original(device, source, destination, window, dirty) })
}

fn wait_until(mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < TIMEOUT, "waited too long");
        thread::sleep(Duration::from_millis(1));
    }
}

fn stop_loop() {
    DrawLoop::stop("test", StopReason::ShuttingDown);
}

type Vertex = [f32; 6];
type Strip = [Vertex; 4];

struct TestGame {
    device: TestDevice,
    vertex_buffer: IDirect3DVertexBuffer9,
}

impl Drop for TestGame {
    fn drop(&mut self) {
        stop_loop();
        if let Ok(mut before_present) = BEFORE_PRESENT.lock() {
            before_present.take();
        }
    }
}

impl TestGame {
    fn new() -> Self {
        on_game_thread(|_| ());
        let device = TestDevice::new();
        METHODS.get_or_init(|| {
            let vtable: *const IDirect3DDevice9_Vtbl = Interface::vtable(&*device.device);
            let [original, mut changed] = [(); 2].map(|()| unsafe { ptr::read(vtable) });
            changed.Present = present;
            [original, changed]
        });
        DeviceVtable::install(&device.device).unwrap();
        let (length, usage) = (
            2 * size_of::<Strip>(),
            D3DUSAGE_DYNAMIC | D3DUSAGE_WRITEONLY,
        );
        let (length, usage, pool) = (length as u32, usage as u32, D3DPOOL_DEFAULT);
        let mut buffer = None;
        unsafe {
            (device.device).CreateVertexBuffer(length, usage, 0, pool, &mut buffer, null_mut())
        }
        .unwrap();
        Self {
            device,
            vertex_buffer: buffer.unwrap(),
        }
    }

    fn start_loop(&self) {
        LoopControl::start_loop(&self.device.device).unwrap();
    }

    fn before_present(
        &self,
        run: impl FnMut(&IDirect3DDevice9) -> Option<HRESULT> + Send + 'static,
    ) {
        *BEFORE_PRESENT.lock().unwrap() = Some(Box::new(run));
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
        let (bytes, mut start) = (size_of::<Strip>(), null_mut());
        let corner = |[x, y]: [f32; 2]| [left + x, y, 0.5, 1.0, 0.5, 0.5];
        let strip = [[0., 0.], [16., 0.], [0., 64.], [16., 64.]].map(corner);
        let offset = (index * bytes) as u32;
        unsafe {
            (self
                .vertex_buffer
                .Lock(offset, bytes as u32, &mut start, flags as u32))
            .unwrap();
            start.cast::<Strip>().write(strip);
            self.vertex_buffer.Unlock().unwrap();
        }
    }

    fn draw_strip(&self, index: u32) {
        let (device, stride) = (&self.device.device, size_of::<Vertex>() as u32);
        unsafe {
            device.SetFVF(D3DFVF_XYZRHW | D3DFVF_TEX1).unwrap();
            (device.SetStreamSource(0, &self.vertex_buffer, 0, stride)).unwrap();
            (device.DrawPrimitive(D3DPT_TRIANGLESTRIP, 4 * index, 2)).unwrap();
        }
    }

    fn draw_scene(&self, draw: impl FnOnce()) {
        self.device.clear();
        unsafe { self.device.device.BeginScene() }.unwrap();
        draw();
        unsafe { self.device.device.EndScene() }.unwrap();
    }

    fn bind_new_texture(&self, color: [u8; 3]) {
        let device = &self.device.device;
        let texture = TestDevice::create_texture(device, color);
        unsafe { device.SetTexture(0, &texture) }.unwrap();
    }

    fn draw(&self, frame: u8) {
        const RED_ONLY: u32 = 1;
        let left = f32::from(frame);
        self.draw_scene(|| {
            if frame.is_multiple_of(4) {
                self.bind_new_texture([0x40, 0x20 + frame, 0x10]);
            }
            if frame < 5 {
                self.write_strip(0, left, D3DLOCK_DISCARD);
                self.write_strip(1, 48. - left, D3DLOCK_NOOVERWRITE);
            }
            let block = unsafe { self.device.device.CreateStateBlock(D3DSBT_ALL) }.unwrap();
            self.set_render_state(D3DRS_COLORWRITEENABLE, RED_ONLY);
            self.draw_strip(0);
            unsafe { block.Apply() }.unwrap();
            self.draw_strip(1);
        });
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
    game.start_loop();
    assert!(last_picture(None) == expected);
    game.start_loop();
    game.write_strip(0, 30., D3DLOCK_DISCARD);
    let blocked = game.block_draw_thread();
    assert!(last_picture(Some(blocked)) == expected);
}

/// The game resets its device when its window gets another size. Direct3D refuses that while anything still
/// holds the back buffer.
#[test]
fn device_resets_while_draw_thread_runs() {
    on_game_thread(|_| ());
    let device = TestDevice::new();
    DeviceVtable::install(&device.device).unwrap();
    for _ in 0..2 {
        LoopControl::start_loop(&device.device).unwrap();
        device.clear();
        device.reset().unwrap();
        assert!(!DrawLoop::is_running());
    }
}

/// Meanwhile the loop gives up objects that nobody needs any more, and only the block needs the texture.
#[test]
fn state_block_keeps_its_texture() {
    const FRAMES_UNTIL_RELEASE: usize = 40;
    const COLOR: [u8; 3] = [0x10, 0x20, 0x30];
    let game = TestGame::new();
    let device = &game.device.device;
    game.start_loop();
    game.write_strip(0, 0., D3DLOCK_DISCARD);
    game.bind_new_texture(COLOR);
    let block = unsafe { device.CreateStateBlock(D3DSBT_ALL) }.unwrap();
    unsafe { device.SetTexture(0, None) }.unwrap();
    for _ in 0..FRAMES_UNTIL_RELEASE {
        game.present().unwrap();
    }
    unsafe { block.Apply() }.unwrap();
    assert!(DrawLoop::is_running());
    game.draw_scene(|| game.draw_strip(0));
    assert_eq!(game.device.take_screenshot().color(8, 0), COLOR);
}

#[test]
fn reports_device_lost_to_game() {
    const DEVICE_LOST: HRESULT = HRESULT(0x8876_0868_u32 as i32);
    let game = TestGame::new();
    game.before_present(|_| Some(DEVICE_LOST));
    game.start_loop();
    let mut error = None;
    wait_until(|| {
        error = game.present().err();
        error.is_some()
    });
    assert_eq!(error.unwrap().code(), DEVICE_LOST);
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
            game.start_loop();
            game.present().unwrap();
            game.set_render_state(D3DRS_TEXTUREFACTOR, run);
            let second_thread_stops_loop = run % 2 == 0;
            wait_until(|| !second_thread_stops_loop || !DrawLoop::is_running());
            stop_loop();
            assert_eq!(game.render_state(D3DRS_TEXTUREFACTOR), run);
        }
    });
    assert_eq!(count_before, game.reference_count());
}
