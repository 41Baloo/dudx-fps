use glam::{Mat3, Mat4, Vec3};
use p101_scene::stream;

/// The three rows of a matrix from the space of a skin to the world.
pub type SkinMatrix = [[f32; 4]; 3];

/// A scale, a rotation and a translation, applied in this order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub rotation: Mat3,
    pub translation: Vec3,
    pub scale: f32,
}

impl Transform {
    pub const IDENTITY: Self = Self {
        rotation: Mat3::IDENTITY,
        translation: Vec3::ZERO,
        scale: 1.,
    };

    pub fn matrix(&self) -> Mat4 {
        Mat4::from_mat3_translation(self.rotation * self.scale, self.translation)
    }

    /// Returns the transform that applies `child` first and then this one.
    pub(crate) fn compose(&self, child: &Self) -> Self {
        Self {
            rotation: self.rotation * child.rotation,
            translation: self.transform_point(child.translation),
            scale: self.scale * child.scale,
        }
    }

    /// Returns the transform that undoes this one. It is not finite if the scale is 0.
    pub(crate) fn inverse(&self) -> Self {
        let (rotation, scale) = (self.rotation.transpose(), 1. / self.scale);
        Self {
            rotation,
            translation: rotation * self.translation * -scale,
            scale,
        }
    }

    pub(crate) fn transform_point(&self, point: Vec3) -> Vec3 {
        self.translation + self.rotation * point * self.scale
    }

    pub(crate) fn transform_sphere(&self, sphere: BoundingSphere) -> BoundingSphere {
        BoundingSphere {
            center: self.transform_point(sphere.center),
            radius: self.scale * sphere.radius,
        }
    }

    pub(crate) fn is_finite(&self) -> bool {
        self.rotation.is_finite() && self.translation.is_finite() && self.scale.is_finite()
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl From<stream::Transform> for Transform {
    fn from(value: stream::Transform) -> Self {
        Self {
            rotation: Mat3::from_cols_array_2d(&{ value.rotation }).transpose(),
            translation: value.translation.into(),
            scale: value.scale,
        }
    }
}

/// A sphere around what is drawn. The radius of an empty one is 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct BoundingSphere {
    pub center: Vec3,
    pub radius: f32,
}

impl BoundingSphere {
    /// Two centers that are closer count as one.
    const MIN_DISTANCE: f32 = 1e-6;

    pub fn is_finite(&self) -> bool {
        self.center.is_finite() && self.radius.is_finite()
    }

    /// Returns the sphere around both, by the engine's own steps so that it rounds alike. They take an
    /// empty one as a point.
    pub fn enclose(self, other: Self) -> Self {
        let to_self = self.center - other.center;
        let radius_difference = other.radius - self.radius;
        if radius_difference * radius_difference >= to_self.length_squared() {
            return if radius_difference >= 0. { other } else { self };
        }
        let distance = to_self.length();
        let center = if distance > Self::MIN_DISTANCE {
            other.center + to_self * ((distance - radius_difference) / (distance + distance))
        } else {
            self.center
        };
        Self {
            center,
            radius: (other.radius + distance + self.radius) * 0.5,
        }
    }
}

impl From<stream::BoundingSphere> for BoundingSphere {
    fn from(value: stream::BoundingSphere) -> Self {
        Self {
            center: value.center.into(),
            radius: value.radius,
        }
    }
}

#[test]
fn matrix_and_inverse_match_the_transform() {
    let combined = Transform {
        rotation: Mat3::from_cols(Vec3::Y, Vec3::Z, Vec3::X),
        translation: Vec3::new(1., 8., 3.),
        scale: 8.,
    };
    assert_eq!(combined.inverse().compose(&combined), Transform::IDENTITY);
    let corner = combined.matrix().transform_point3(Vec3::new(1., 2., 3.));
    assert_eq!(corner, combined.transform_point(Vec3::new(1., 2., 3.)));
}

#[test]
fn enclosing_sphere_covers_both() {
    let sphere = |x, radius| BoundingSphere {
        center: Vec3::X * x,
        radius,
    };
    let [small, large, far] = [sphere(1., 1.), sphere(0., 3.), sphere(8., 1.)];
    for (a, b, expected) in [
        (small, large, large),
        (large, small, large),
        (large, far, sphere(3., 6.)),
        (far, large, sphere(3., 6.)),
        (sphere(0., 0.), sphere(4., 0.), sphere(2., 2.)),
        (sphere(0., 0.), sphere(1e-6, 0.), sphere(0., 5e-7)),
    ] {
        assert_eq!(a.enclose(b), expected);
    }
}
