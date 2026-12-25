use crate::{plan::Camera, transform::Transform};
use glam::{Mat3, Quat};
use p101_scene::stream::BillboardMode;

impl Camera {
    /// Rotates a billboard's world transform to face this camera, in the same steps as the engine. The
    /// rotation need not be orthonormal, so its product with its transpose does not cancel out.
    pub(super) fn orient_billboard(
        &self,
        mode: BillboardMode,
        unoriented: &Transform,
    ) -> Transform {
        let rotation = unoriented.rotation;
        let to_camera = self.world.translation - unoriented.translation;
        let [forward, up, right] = self.axes();
        let screen_aligned = Mat3::from_cols(right, up, -forward);
        let facing = || {
            let arc = Quat::from_rotation_arc(-forward, to_camera.normalize_or(-forward));
            Mat3::from_quat(arc) * screen_aligned
        };
        let local = |axes: Mat3| rotation.transpose() * axes;
        let upright = |axes: Mat3| {
            let turn = f32::atan2(-axes.x_axis.y, axes.y_axis.y);
            axes * Mat3::from_rotation_z(turn)
        };
        let turn = match mode {
            BillboardMode::ScreenAligned => upright(local(screen_aligned)),
            BillboardMode::RotateAboutUp => {
                let camera = rotation.transpose() * to_camera;
                Mat3::from_rotation_y(f32::atan2(camera.x, camera.z))
            }
            BillboardMode::RigidScreenAligned => local(screen_aligned),
            BillboardMode::FaceCamera => upright(local(facing())),
            BillboardMode::RigidFaceCamera => local(facing()),
        };
        Transform {
            rotation: rotation * turn,
            ..*unoriented
        }
    }
}
