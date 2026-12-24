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

/// The client computed the expected rotations for these transforms.
#[test]
fn orients_billboards_like_the_engine() {
    let rows = |rows: [f32; 9]| Mat3::from_cols_array(&rows).transpose();
    let transform = |rotation, [x, y, z]: [f32; 3], scale| Transform {
        rotation: rows(rotation),
        translation: glam::Vec3::new(x, y, z),
        scale,
    };
    #[rustfmt::skip]
    let (unoriented, camera) = (
        transform([
            0.0465116, -0.906977, -0.418605, 0.209302, 0.418605, -0.883721, 0.976744, -0.0465116, 0.209302,
        ], [10., 20., -5.], 2.),
        transform([
            0.514286, 0.428571, -0.742857, -0.0285714, -0.857143, -0.514286, -0.857143, 0.285714, -0.428571,
        ], [40., -70., 25.], 1.),
    );
    #[rustfmt::skip]
    let expected_rotations = [
        (BillboardMode::ScreenAligned, [
            0.400721, -0.758243, -0.514286, 0.891641, 0.451841, 0.0285714, 0.210711, -0.470007, 0.857143,
        ]),
        (BillboardMode::RotateAboutUp, [
            0.112817, -0.906977, -0.40579, 0.347851, 0.418605, -0.83891, 0.930737, -0.0465116, 0.362719,
        ]),
        (BillboardMode::RigidScreenAligned, [
            -0.742857, 0.428571, -0.514286, -0.514286, -0.857143, 0.0285714, -0.428571, 0.285714, 0.857143,
        ]),
        (BillboardMode::FaceCamera, [
            0.112817, -0.946765, 0.301511, 0.347851, -0.246612, -0.904534, 0.930737, 0.206928, 0.301511,
        ]),
        (BillboardMode::RigidFaceCamera, [
            -0.720743, 0.624196, 0.301511, -0.423245, -0.0517847, -0.904534, -0.548993, -0.77955, 0.301511,
        ]),
    ];
    let camera = Camera {
        world: camera,
        ..Camera::default()
    };
    for (mode, expected) in expected_rotations {
        let transform = camera.orient_billboard(mode, &unoriented);
        let is_near = transform.rotation.abs_diff_eq(rows(expected), 1e-4);
        assert!(is_near, "{mode:?}: {transform:?}");
        assert_eq!(
            (transform.translation, transform.scale),
            (unoriented.translation, 2.)
        );
    }
}

#[test]
fn billboards_do_not_normalize_rotations() {
    let camera = Camera::default();
    let mut world = Transform::IDENTITY;
    world.rotation.x_axis.x = 0.999;
    let turned = camera.orient_billboard(BillboardMode::RigidScreenAligned, &world);
    assert_eq!(turned.rotation.z_axis, -glam::Vec3::X * (0.999 * 0.999));
}
