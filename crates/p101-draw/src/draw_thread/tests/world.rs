use super::*;
use crate::{
    draw_thread::{Marker, PLAN_QUEUE},
    testing::{Color, Quad, TestScene},
};
use p101_hooks::{Shutdown, testing::TestProcess};
use p101_mirror::{
    live::LiveMirror,
    plan::{Camera, CameraMatrices, Transform},
};
use p101_scene::{
    extract::MonotonicClock,
    stream::{self, NodeId},
    world_split::FrameId,
};
use std::sync::Arc;

const STRIP_COLOR: Color = [0x40, 0x20, 0x10];
const QUAD_COLOR: Color = [255, 0, 0];
const ADD_ON_COLOR: Color = [0x20, 0xA0, 0x60];

/// A game with a strip, and a loop that draws a full-screen quad of ours behind it.
struct SplitGame {
    scene: TestScene,
    quad: NodeId,
    game: TestGame,
}

impl SplitGame {
    fn new() -> Self {
        let game = TestGame::new();
        PLAN_QUEUE.get_or_init(LiveMirror::plan_queue);
        game.bind_new_texture(STRIP_COLOR);
        game.write_strip(0, 0., D3DLOCK_DISCARD);
        game.set_render_state(D3DRS_ZENABLE, 0);
        game.start_loop();
        let mut scene = TestScene::new(&game.device.device);
        let quad = scene.add_quad(Quad::FULL_SCREEN);
        Self { scene, quad, game }
    }

    fn split(&mut self) {
        self.scene.bind_textures();
        let plan = &mut self.scene.plan;
        plan.number += 1;
        plan.timestamp = MonotonicClock::now();
        plan.time = plan.timestamp.as_secs_f64();
        let frame = FrameId {
            epoch: plan.epoch,
            number: plan.number,
            loop_id: 1,
        };
        PLAN_QUEUE.get().unwrap().force_push(plan.clone());
        on_game_thread(|game| DrawThread::assign_units(game, frame, vec![self.quad], 1)).unwrap();
    }

    /// Draws the strip after the quad, so that it shows whether the settings are the game's again.
    fn present(&mut self) {
        self.game.device.clear();
        unsafe { self.game.device.device.BeginScene() }.unwrap();
        self.split();
        on_game_thread(|game| DrawThread::insert_marker(game, Marker::BlendedEnd));
        self.game.draw_strip(0);
        unsafe { self.game.device.device.EndScene() }.unwrap();
        self.game.present().unwrap();
    }
}

static OUR_METHODS: OnceLock<IDirect3DDevice9_Vtbl> = OnceLock::new();

unsafe extern "system" fn paint_and_present(
    device: *mut c_void,
    source: *const RECT,
    destination: *const RECT,
    window: HWND,
    dirty: *const RGNDATA,
) -> HRESULT {
    let square = D3DRECT {
        x1: 32,
        y1: 0,
        x2: 64,
        y2: 32,
    };
    let [red, green, blue] = ADD_ON_COLOR;
    let (target, color) = (D3DCLEAR_TARGET as u32, [0xFF, red, green, blue]);
    unsafe {
        let borrowed = IDirect3DDevice9::from_raw_borrowed(&device).unwrap();
        (borrowed.Clear(1, &square, target, u32::from_be_bytes(color), 1., 0)).unwrap();
        (OUR_METHODS.get().unwrap().Present)(device, source, destination, window, dirty)
    }
}

/// The overlay does not end the loop, and what it paints is in the extra frames too, if the PC is fast enough
/// for some.
#[test]
fn overlay_paints_into_each_frame() {
    let mut split = SplitGame::new();
    let vtable: *const IDirect3DDevice9_Vtbl = Interface::vtable(&*split.game.device.device);
    unsafe {
        OUR_METHODS.get_or_init(|| ptr::read(vtable));
        (*vtable.cast_mut()).Present = paint_and_present;
    }
    let (sender, screenshots) = mpsc::channel();
    split.game.before_present(move |device| {
        let _ = sender.send(Screenshot::read(device));
        None
    });
    for _ in 0..40 {
        split.present();
        thread::sleep(Duration::from_millis(25));
    }
    assert!(DrawLoop::is_running());
    stop_loop();
    let shown: Vec<_> = screenshots.try_iter().collect();
    assert!(!shown.is_empty());
    for screenshot in shown {
        let colors = [(40, 20), (40, 50), (0, 20)].map(|(x, y)| screenshot.color(x, y));
        assert_eq!(colors, [ADD_ON_COLOR, QUAD_COLOR, STRIP_COLOR]);
    }
}

/// Runs in isolation because a panic triggers shutdown. A shader constant that no device has makes the
/// draw thread panic.
#[test]
fn panic_loses_no_calls_of_game() {
    TestProcess::run(|| {
        let mut split = SplitGame::new();
        let shader = TestScene::compile_shader("rigid", "vs_2_0");
        let mut shader = Arc::into_inner(shader).unwrap();
        shader.constants[0].registers = 256..260;
        (split.scene).edit_pipeline_state(split.quad, |state| state.vertex_shader = shader.into());
        let blocked = split.game.block_draw_thread();
        split.present();
        split.game.write_strip(0, 20., D3DLOCK_DISCARD);
        split.present();
        drop(blocked);
        wait_until(Shutdown::is_requested);
        stop_loop();

        let game = &split.game;
        game.draw_scene(|| game.draw_strip(0));
        let shown = game.device.take_screenshot();
        assert_eq!([22, 41].map(|x| shown.color(x, 32)), [STRIP_COLOR, [0; 3]]);
        assert_eq!(game.render_state(D3DRS_ZENABLE), 0);
    });
}

#[test]
fn figure_moves_on_with_fast_camera() {
    let device = TestDevice::new();
    let mut scene = TestScene::new(&device.device);
    let [figure, teleported] = [0; 2].map(|_| scene.add_quad(Quad::FULL_SCREEN));
    scene.draw_mut(figure).world.translation.x = 300.;
    let previous = scene.plan.clone();

    let (sin, cos) = 0.1_f32.sin_cos();
    let world = Transform::from(stream::Transform {
        rotation: [[cos, 0., sin], [0., 1., 0.], [-sin, 0., cos]],
        translation: [0., 0., -42.],
        scale: 1.,
    });
    let camera = previous.camera();
    scene.plan.matrices = CameraMatrices::new(&Camera { world, ..camera });
    scene.plan.time += 0.01;
    let start = scene.draw_mut(figure).world.translation;
    let translation = world.matrix().transform_point3(start);
    scene.draw_mut(figure).world = world;
    scene.draw_mut(figure).world.translation = translation;
    scene.shift(teleported, 200.);

    let shown = scene.plan.extrapolate(&previous, 0.002).unwrap();
    let [figure, still] = [figure, teleported].map(|it| shown.lists.draws[it.index()]);
    let expected = translation + (translation - start) * 0.2;
    assert!((figure.world.translation).abs_diff_eq(expected, 0.001));
    assert_eq!(still, *scene.draw_mut(teleported));
}
