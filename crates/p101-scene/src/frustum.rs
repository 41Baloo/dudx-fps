use crate::stream::Camera;
use glam::{Mat3, Vec3, Vec4};

/// The six planes of a camera's frustum, each with a normal of length one that points inwards.
#[derive(Clone, Copy)]
pub struct FrustumPlanes([Vec4; 6]);

impl FrustumPlanes {
    /// How far [`Self::wider_than_engine`] moves the planes outwards.
    const MARGIN: f32 = 1.0;

    /// Returns a frustum that holds all that the game's own cull finds and all that can come into sight when the
    /// draw thread turns the camera, or `None` if that of the camera has no volume or a plane is not finite.
    pub fn wider_than_engine(camera: &Camera) -> Option<Self> {
        Self::new(camera, 0.)?;
        let Self(planes) = Self::new(camera, Camera::MAX_PREDICTED_TURN)?;
        Some(Self(planes.map(|plane| plane + Self::MARGIN * Vec4::W)))
    }

    /// Returns the frustum of the camera, or `None` if it has no volume or a plane is not finite. The sides of a
    /// perspective one lean outwards by `turn`, an angle in radians.
    pub fn new(camera: &Camera, turn: f32) -> Option<Self> {
        let edges = camera.frustum;
        let has_sides = edges.left < edges.right && edges.bottom < edges.top;
        let has_depth = edges.near < edges.far && (camera.is_orthographic || edges.near > 0.);
        if !has_sides || !has_depth {
            return None;
        }
        let position = Vec3::from(camera.world.translation);
        let rotation = Mat3::from_cols_array_2d(&{ camera.world.rotation }).transpose();
        let [forward, up, right] = [rotation.x_axis, rotation.y_axis, rotation.z_axis];
        let slope = turn.tan();
        let side = |axis: Vec3, edge: f32| {
            if camera.is_orthographic {
                (axis, edge)
            } else {
                (axis * (1. + edge * slope) - forward * (edge - slope), 0.)
            }
        };
        let planes = [
            (forward, edges.near),
            (-forward, -edges.far),
            side(right, edges.left),
            side(-right, -edges.right),
            side(up, edges.bottom),
            side(-up, -edges.top),
        ]
        .map(|(normal, offset)| {
            let normal = normal.normalize();
            normal.extend(-(normal.dot(position) + offset))
        });
        planes
            .iter()
            .all(|it| it.is_finite())
            .then_some(Self(planes))
    }

    /// Returns whether the sphere, given as its center and its radius, reaches in front of every plane.
    #[inline]
    pub fn intersects(&self, [x, y, z, radius]: [f32; 4]) -> bool {
        let center = Vec4::new(x, y, z, 1.);
        let is_behind = |plane: &Vec4| plane.dot(center) <= -radius;
        !self.0.iter().any(is_behind)
    }
}
