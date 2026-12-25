use p101_engine::{
    Engine,
    abi::{CameraController, Timer},
};
use p101_hooks::{Decision, Feature, Game, HookError, HookSet, Live, MemoryError, hook_site};
use std::{
    cell::Cell,
    f32::consts::{PI, TAU},
};

static FEATURE: Feature = Feature::new("smooth camera");

hook_site!(
    UpdateCamera(controller: *mut CameraController, timer: *mut Timer),
    game before SmoothCamera::smooth_angles, after SmoothCamera::restore_angles,
);

thread_local! {
    static LAST: Cell<Option<SmoothCamera>> = const { Cell::new(None) };
}

#[derive(Clone, Copy)]
pub struct SmoothCamera {
    controller: *mut CameraController,
    is_turned_by_mouse: u8,
    angles: [SmoothAngle; 3],
}

impl SmoothCamera {
    pub fn start(engine: Live<Engine>) -> Result<(), HookError> {
        let mut hooks = HookSet::default();
        let mut feature = hooks.for_feature(engine, &FEATURE);
        feature.add(|e| &e.camera_controller.update, UpdateCamera::site())?;
        hooks.install()
    }

    /// The swing back behind the player waits for the last glide.
    fn smooth_angles(
        game: Game<'_>,
        controller: *mut CameraController,
        _: *mut Timer,
    ) -> Decision<Option<Self>, ()> {
        let engine = game.engine().get();
        let fields = &engine.camera_controller;
        let camera = game.batch::<_, MemoryError>(|game| {
            let last = LAST.take().filter(|last| last.controller == controller);
            let frame_length = game.read_field(&engine.client.frame_length, game.client()?)?;
            let is_turned_by_mouse = game.read_field(&fields.is_turned_by_mouse, controller)?;
            let targets = game.read_field(&fields.angles, controller)?;
            let by_mouse =
                last.is_some_and(|last| (last.is_turned_by_mouse | is_turned_by_mouse) != 0);
            let mut angles = last.map(|last| last.angles).unwrap_or_default();
            for (angle, target) in angles.iter_mut().zip(targets) {
                angle.follow(target, frame_length, by_mouse);
            }
            let camera = Self {
                controller,
                is_turned_by_mouse,
                angles,
            };
            let shown = angles.map(SmoothAngle::shown);
            unsafe {
                game.write_field(&fields.angles, controller, shown)?;
                if camera.delays_swing() {
                    game.write_field(&fields.is_turned_by_mouse, controller, 1)?;
                }
            }
            Ok(camera)
        });
        Decision::Forward(camera.ok())
    }

    fn restore_angles(game: Game<'_>, camera: Option<Self>, (): ()) {
        let Some(mut camera) = camera else { return };
        let fields = &game.engine().get().camera_controller;
        if camera.delays_swing() {
            _ = unsafe { game.write_field(&fields.is_turned_by_mouse, camera.controller, 0) };
        }
        let updated = game.read_field(&fields.angles, camera.controller);
        for (angle, updated) in camera.angles.iter_mut().zip(updated.into_iter().flatten()) {
            if updated != angle.shown() {
                angle.target = updated;
                angle.behind = 0.0;
            }
        }
        LAST.set(Some(camera));
        let targets = camera.angles.map(|angle| angle.target);
        _ = unsafe { game.write_field(&fields.angles, camera.controller, targets) };
    }

    fn delays_swing(&self) -> bool {
        self.is_turned_by_mouse == 0 && self.angles.iter().any(|angle| angle.behind != 0.0)
    }
}

#[derive(Clone, Copy, Default)]
struct SmoothAngle {
    target: f32,
    behind: f32,
    speed: f32,
    since_step: f32,
}

impl SmoothAngle {
    /// In radians.
    const MAX_BEHIND: f32 = 0.012;
    /// In radians. The game lets smaller and smaller steps follow each pixel.
    const MIN_PIXEL_STEP: f32 = 0.003;
    const GLIDE_SECONDS: f32 = 0.2;
    const MEAN_SECONDS: f32 = 0.03;

    fn shown(self) -> f32 {
        self.target - self.behind
    }

    fn follow(&mut self, target: f32, seconds: f32, by_mouse: bool) {
        let turn = (target - self.target + PI).rem_euclid(TAU) - PI;
        let step = if by_mouse { turn } else { 0.0 };
        self.target = target;
        self.since_step += seconds;
        if step.abs() > Self::MIN_PIXEL_STEP {
            self.speed = (self.speed * Self::MEAN_SECONDS + step.abs())
                / (Self::MEAN_SECONDS + self.since_step);
            self.since_step = 0.0;
        }
        let time_left = Self::GLIDE_SECONDS - self.since_step;
        if time_left <= seconds {
            self.behind = 0.0;
            self.speed = 0.0;
            return;
        }
        let behind = self.behind + step;
        let moved = seconds * self.speed.max(behind.abs() / time_left);
        let left = (behind.abs() - moved).clamp(0.0, Self::MAX_BEHIND);
        self.behind = left.copysign(behind);
    }
}
