use super::{Camera, CameraMatrices, Draw, FramePlan};
use glam::{Mat3, Quat, Vec3};
use hashbrown::HashMap;
use p101_scene::stream::{self, NodeId};
use std::array;

/// In units per second.
const MAX_SPEED: f32 = 2500.;
/// In units per second.
const MAX_CAMERA_SPEED: f32 = 10_000.;
/// In units between two frames.
const MAX_CAMERA_DISTANCE: f32 = 150.;
/// In radians between two frames.
const MAX_CAMERA_TURN: f32 = 60_f32.to_radians();
/// In seconds.
const MAX_FRAME_TIME: f64 = 0.06;
const MAX_STEPS: f64 = 4.;

impl Camera {
    fn turn_since(&self, previous: &Self, frame_time: f32) -> Option<(Quat, f32)> {
        let turn = self.world.rotation * previous.world.rotation.transpose();
        let turn = Quat::from_mat3(&turn).normalize();
        let (_, angle) = turn.to_axis_angle();
        let distance = (self.world.translation).distance(previous.world.translation);
        let is_jump = self.frustum != previous.frustum
            || self.is_orthographic != previous.is_orthographic
            || distance > (MAX_CAMERA_SPEED * frame_time).min(MAX_CAMERA_DISTANCE)
            || angle > MAX_CAMERA_TURN;
        (!is_jump).then_some((turn, angle))
    }

    fn extrapolate(&self, previous: &Self, turn: Quat, steps: f32) -> Option<Self> {
        let mut next = *self;
        next.world.translation += (self.world.translation - previous.world.translation) * steps;
        if self.world.rotation != previous.world.rotation {
            let rotation = Quat::IDENTITY.slerp(turn, steps);
            next.world.rotation = Mat3::from_quat(rotation) * self.world.rotation;
        }
        next.world.is_finite().then_some(next)
    }
}

impl Draw {
    /// `in_view` moves a place of the previous frame along with the camera.
    fn continues(&self, previous: &Self, in_view: impl Fn(Vec3) -> Vec3, frame_time: f32) -> bool {
        let before = previous.world.translation;
        let is_near = |place| self.world.translation.distance(place) <= MAX_SPEED * frame_time;
        let aged = self.shader_time - previous.shader_time;
        self.mesh == previous.mesh
            && (is_near(before) || is_near(in_view(before)))
            && (!self.is_particle || aged > 0. && aged < 3. * frame_time)
    }
}

impl FramePlan {
    pub fn continues(&self, previous: &Self) -> bool {
        self.camera_turn_since(previous).is_some()
    }

    fn camera_turn_since(&self, previous: &Self) -> Option<(Quat, f32)> {
        let frame_time = self.time - previous.time;
        if self.epoch != previous.epoch
            || self.world_root != previous.world_root
            || frame_time <= 0.
            || frame_time > MAX_FRAME_TIME
        {
            return None;
        }
        self.camera()
            .turn_since(&previous.camera(), frame_time as f32)
    }

    /// `seconds` may be negative, back to the previous frame at most. Returns `None` if the camera
    /// has jumped, or if `previous` is not of the same world and shortly before this plan.
    pub fn extrapolate(&self, previous: &Self, seconds: f64) -> Option<Self> {
        let (turn, angle) = self.camera_turn_since(previous)?;
        let frame_time = self.time - previous.time;
        let limit = f64::from(stream::Camera::MAX_PREDICTED_TURN / angle).min(MAX_STEPS);
        let steps = (seconds / frame_time).clamp(-limit.min(1.), limit);
        let mut next = self.clone();
        next.time += steps * frame_time;
        let (frame_time, steps) = (frame_time as f32, steps as f32);
        let (camera, previous_camera) = (self.camera(), previous.camera());
        let next_camera = camera.extrapolate(&previous_camera, turn, steps)?;
        next.matrices = CameraMatrices::new(&next_camera);
        let in_view = |place: Vec3| {
            camera.world.translation + turn * (place - previous_camera.world.translation)
        };

        let previous_draws = previous.lists.draws.iter().map(|draw| (draw.id, draw));
        let previous_draws: HashMap<_, _> = previous_draws.collect();
        for draw in &mut next.lists.draws {
            let before = previous_draws.get(&draw.id);
            let Some(before) = before.filter(|before| draw.continues(before, in_view, frame_time))
            else {
                continue;
            };
            draw.world.translation += (draw.world.translation - before.world.translation) * steps;
            draw.center += (draw.center - before.center) * steps;
            draw.shader_time += (draw.shader_time - before.shader_time) * steps;
            if !draw.matrix_range.is_empty()
                && self.geometry_version(draw.mesh) == previous.geometry_version(draw.mesh)
            {
                let now = next.lists.skin_matrices[draw.matrix_range].as_flattened_mut();
                let then = previous.lists.skin_matrices[before.matrix_range].as_flattened();
                for (now, then) in now.iter_mut().zip(then) {
                    *now = array::from_fn(|i| now[i] + (now[i] - then[i]) * steps);
                }
            }
        }
        Some(next)
    }

    fn geometry_version(&self, mesh: NodeId) -> Option<u64> {
        Some(self.geometry(mesh.index())?.version)
    }
}
