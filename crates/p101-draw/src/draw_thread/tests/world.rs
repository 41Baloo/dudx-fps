use super::{add_on::AddOn, *};
use crate::{
    draw_thread::{Marker, PLAN_QUEUE},
    plan_renderer::tests::scene::{Color, Quad, TestScene},
};
use p101_mirror::plan::PipelineState;
use p101_scene::{
    extract::MonotonicClock,
    stream::NodeId,
    world_split::{FrameId, WorldFallback},
};
use std::sync::Arc;
use windows::core::s;

const STRIP_COLOR: Color = [0x40, 0x20, 0x10];
const QUAD_COLOR: Color = [255, 0, 0];

/// A game with a strip, and a loop that draws a full-screen quad of ours behind it.
struct SplitGame {
    scene: TestScene,
    quad: NodeId,
    game: TestGame,
}

impl SplitGame {
    fn new() -> Self {
        let game = TestGame::new();
        let plans = PLAN_QUEUE.get_or_init(LiveMirror::plan_queue);
        while plans.pop().is_some() {}
        game.bind_new_texture(STRIP_COLOR);
        game.write_strip(0, 0., D3DLOCK_DISCARD);
        game.use_strips().unwrap();
        game.set_render_state(D3DRS_ZENABLE, 0);
        game.start_loop().unwrap();
        let mut scene = TestScene::new(&game.device.device);
        let quad = scene.add_quad(Quad::FULL_SCREEN);
        Self { scene, quad, game }
    }

    /// Queues the plan of the next frame as the mirror does. Returns the frame.
    fn queue_plan(&mut self, edit: impl FnOnce(&mut FramePlan)) -> FrameId {
        self.scene.plan.number += 1;
        let mut plan = self.scene.plan.clone();
        let frame = FrameId {
            epoch: plan.epoch,
            number: plan.number,
            loop_id: 1,
        };
        plan.timestamp = MonotonicClock::now();
        edit(&mut plan);
        PLAN_QUEUE.get().unwrap().force_push(plan);
        frame
    }

    /// Gives the quad of this frame to the draw thread.
    fn split(&mut self, edit: impl FnOnce(&mut FramePlan)) {
        self.scene.bind_textures();
        let (frame, units) = (self.queue_plan(edit), vec![self.quad]);
        on_game_thread(|game| DrawThread::assign_units(game, frame, units, 1)).unwrap();
        let second_split = on_game_thread(DrawThread::ready_loop_id);
        assert_eq!(second_split, Err(WorldFallback::AlreadySplit));
    }

    /// Draws the strip after the quad, so that it shows whether the settings are the game's again.
    fn draw(&mut self, edit: impl FnOnce(&mut FramePlan)) {
        self.game.device.clear();
        unsafe { self.game.device.device.BeginScene() }.unwrap();
        self.split(edit);
        on_game_thread(|game| DrawThread::insert_marker(game, Marker::BlendedEnd));
        self.game.use_strips().unwrap();
        self.game.draw_strip(0).unwrap();
        unsafe { self.game.device.device.EndScene() }.unwrap();
    }

    fn present(&mut self) {
        self.present_with(|_| {});
    }

    fn present_with(&mut self, edit: impl FnOnce(&mut FramePlan)) {
        self.draw(edit);
        self.game.present().unwrap();
    }
}

/// Returns the colors in the upper left corner, where the strip is, and beside it, where only the
/// quad is.
fn strip_and_quad(screenshot: &Screenshot) -> [Color; 2] {
    [0, 40].map(|x| screenshot.color(x, 0))
}

#[test]
fn takes_only_plan_of_its_frame() {
    let mut split = SplitGame::new();
    let screenshots = split.game.presented();
    let mut present_and_check = |edit: fn(&mut FramePlan), has_plan| {
        split.present_with(edit);
        wait_until(|| on_game_thread(DrawThread::ready_loop_id).is_ok() == has_plan);
    };
    present_and_check(|_| {}, true);
    present_and_check(|plan| plan.number += 1, false);
    present_and_check(|_| {}, true);
    DrawLoop::stop("test", StopReason::Requested);
    let colors = screenshots.try_iter().map(|shown| strip_and_quad(&shown));
    assert_eq!(colors.collect::<Vec<_>>(), [[STRIP_COLOR, QUAD_COLOR]; 2]);
}

#[test]
fn last_frame_waits_for_late_plan() {
    /// Longer than a frame waits while the loop runs, shorter than the last ones do.
    const DELAY: Duration = Duration::from_millis(10);
    let mut split = SplitGame::new();
    let plans = PLAN_QUEUE.get().unwrap();
    let mut last_quad = |has_plan: bool| {
        while plans.pop().is_some() {}
        split.draw(|_| {});
        let plan = plans.pop().unwrap();
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(DELAY);
                has_plan.then(|| plans.force_push(plan))
            });
            DrawLoop::stop("test", StopReason::Requested);
        });
        let [strip, quad] = strip_and_quad(&split.game.device.take_screenshot());
        assert_eq!(strip, STRIP_COLOR);
        split.game.start_loop().unwrap();
        quad
    };
    assert_eq!(last_quad(false), [0; 3]);
    wait_until(|| last_quad(true) == QUAD_COLOR);
}

/// Another program may take our methods out of the device inside Direct3D's `Present`.
#[test]
fn starts_only_after_pause_and_with_our_methods() {
    let mut split = SplitGame::new();
    let count = || on_game_thread(PresentCounts::now).by_game;
    let present_without_loop = |split: &mut SplitGame, is_due| {
        DrawLoop::stop("test", StopReason::Requested);
        if is_due {
            on_game_thread(|game| DrawThread::set_enabled(game, true));
        }
        split.queue_plan(|_| {});
        let before = count();
        split.game.present().unwrap();
        (count() - before, DrawLoop::is_running())
    };
    assert_eq!(present_without_loop(&mut split, true), (1, true));
    assert_eq!(present_without_loop(&mut split, false), (1, false));
    split.game.before_present(|device| {
        let vtable = device.as_raw().cast::<*mut IDirect3DDevice9_Vtbl>();
        unsafe { vtable.read().write(ptr::read(DeviceVtable::original())) };
        None
    });
    assert_eq!(present_without_loop(&mut split, true), (0, false));
}

/// The add-on does not end the loop, and what it draws is in the extra frames too.
#[test]
fn add_on_draws_into_each_frame() {
    const EXTRA_FRAMES: usize = 5;
    let mut split = SplitGame::new();
    AddOn::load(&split.game.device);
    let screenshots = split.game.presented();
    let (mut frame_count, mut shown) = (0, vec![]);
    wait_until(|| {
        split.present_with(|plan| plan.time = plan.timestamp.as_secs_f64());
        thread::sleep(Duration::from_millis(15));
        frame_count += 1;
        shown.extend(screenshots.try_iter());
        shown.len() > frame_count + EXTRA_FRAMES
    });
    assert!(DrawLoop::is_running());
    DrawLoop::stop("test", StopReason::Requested);
    let first = &shown[0];
    assert!(shown.iter().all(|other| other == first));
    let colors = [(40, 20), (40, 50), (0, 20)].map(|(x, y)| first.color(x, y));
    assert_eq!(colors, [AddOn::COLOR, QUAD_COLOR, STRIP_COLOR]);
    AddOn::unload();
}

#[test]
fn draws_only_with_live_textures() {
    const FRAMES_UNTIL_RELEASE: usize = 40;
    let mut split = SplitGame::new();
    let [released, bound] =
        [1, 2].map(|_| TestDevice::create_texture(&split.game.device.device, QUAD_COLOR));
    let address = released.as_raw().addr() as u64;
    split.scene.textures.extend([released, bound]);
    let screenshots = split.game.presented();
    let shown = |split: &mut SplitGame| {
        split.present();
        strip_and_quad(&screenshots.recv_timeout(TIMEOUT).unwrap())
    };
    assert_eq!(shown(&mut split), [STRIP_COLOR, QUAD_COLOR]);
    split.scene.textures.clear();
    for _ in 0..FRAMES_UNTIL_RELEASE {
        assert_eq!(shown(&mut split), [STRIP_COLOR, QUAD_COLOR]);
    }
    let edit = |state: &mut PipelineState| state.textures[0].texture = address;
    split.scene.edit_pipeline_state(split.quad, edit);
    assert_eq!(shown(&mut split), [STRIP_COLOR, [0; 3]]);
}

/// Runs in isolation because a panic triggers shutdown. A shader constant that no device has makes the
/// draw thread panic.
#[test]
fn panic_loses_no_calls_of_game() {
    TestProcess::run(|| {
        let mut split = SplitGame::new();
        let shader = split.scene.compile_shader(s!("rigid"), s!("vs_2_0"));
        let mut shader = Arc::into_inner(shader).unwrap();
        shader.constants[0].registers = 256..260;
        let edit = |state: &mut PipelineState| state.vertex_shader = Arc::new(shader);
        split.scene.edit_pipeline_state(split.quad, edit);
        let blocked = split.game.block_draw_thread();
        split.split(|_| {});
        unsafe { split.game.device.device.BeginScene() }.unwrap();
        on_game_thread(|game| DrawThread::insert_marker(game, Marker::BlendedEnd));
        unsafe { split.game.device.device.EndScene() }.unwrap();
        split.game.write_strip(0, 20., D3DLOCK_DISCARD);
        split.game.present().unwrap();
        split.split(|_| {});
        split.game.present().unwrap();
        drop(blocked);
        wait_until(Shutdown::is_requested);
        DrawLoop::stop("test", StopReason::Requested);

        let game = &split.game;
        let shown = game.screenshot(|| game.draw_strip(0).unwrap());
        assert_eq!(shown.color(22, 32), STRIP_COLOR);
        assert_eq!(shown.color(41, 32), [0; 3]);
        assert_eq!(game.render_state(D3DRS_ZENABLE), 0);
    });
}
