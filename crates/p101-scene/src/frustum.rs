use crate::stream::Camera;
use glam::{Mat3, Vec3, Vec4};

/// The normals have length one and point inwards.
#[derive(Clone, Copy)]
pub struct FrustumPlanes([Vec4; 6]);

impl FrustumPlanes {
    const MARGIN: f32 = 1.0;

    pub fn wider_than_engine(camera: &Camera) -> Option<Self> {
        Self::new(camera, 0.)?;
        let Self(planes) = Self::new(camera, Camera::MAX_PREDICTED_TURN)?;
        Some(Self(planes.map(|plane| plane + Self::MARGIN * Vec4::W)))
    }

    /// `turn` leans the sides of a perspective frustum outwards, in radians.
    /// `None` if the frustum has no volume or a plane is not finite.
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

    #[inline]
    pub fn intersects(&self, [x, y, z, radius]: [f32; 4]) -> bool {
        let center = Vec4::new(x, y, z, 1.);
        let is_behind = |plane: &Vec4| plane.dot(center) <= -radius;
        !self.0.iter().any(is_behind)
    }
}
