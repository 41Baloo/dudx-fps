use super::Transform;
use glam::{Mat3, Mat4, Vec3, camera::lh::proj::directx};
use p101_scene::stream::{self, Frustum};

/// The camera that shows the world. Its x-axis points forward, y up and z to the right.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Camera {
    pub world: Transform,
    pub frustum: Frustum,
    pub is_orthographic: bool,
}

impl Camera {
    /// Returns the forward, up and right axes of the camera.
    pub(crate) fn axes(&self) -> [Vec3; 3] {
        let rotation = self.world.rotation;
        [rotation.x_axis, rotation.y_axis, rotation.z_axis]
    }

    fn view(&self) -> Mat4 {
        let [forward, up, right] = self.axes();
        let rotation = Mat3::from_cols(right, up, forward).transpose();
        Mat4::from_mat3_translation(rotation, rotation * -self.world.translation)
    }

    /// The perspective matrix is written out, because that of `glam` rounds otherwise than the
    /// engine's, and the comparison with its registers would notice.
    fn projection(&self) -> Mat4 {
        let sides = self.frustum;
        let [left, right, top, bottom] = [sides.left, sides.right, sides.top, sides.bottom];
        let [near, far] = [sides.near, sides.far];
        if self.is_orthographic {
            return directx::orthographic(left, right, bottom, top, near, far);
        }
        let [width, height] = [right - left, top - bottom];
        let inverse_depth = 1. / (far - near);
        let [shift_x, shift_y] = [-(left + right) / width, -(top + bottom) / height];
        Mat4::from_cols_array_2d(&[
            [2. / width, 0., 0., 0.],
            [0., 2. / height, 0., 0.],
            [shift_x, shift_y, inverse_depth * far, 1.],
            [0., 0., -(far * near * inverse_depth), 0.],
        ])
    }
}

impl From<stream::Camera> for Camera {
    fn from(value: stream::Camera) -> Self {
        Self {
            world: value.world.into(),
            frustum: value.frustum,
            is_orthographic: value.is_orthographic,
        }
    }
}

/// A shader constant that is computed from the camera, the world transform of a draw or both.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum CameraConstant {
    /// Register `i` holds row `i` of the matrix, or its column `i` if it is transposed.
    Matrix {
        kind: MatrixKind,
        is_inverse: bool,
        is_transposed: bool,
    },
    EyePosition,
    EyeDirection,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum MatrixKind {
    World,
    View,
    Projection,
    WorldView,
    ViewProjection,
    WorldViewProjection,
}

impl CameraConstant {
    pub fn from_name(name: &str) -> Option<Self> {
        let name = match name {
            "EyePos" => return Some(Self::EyePosition),
            "EyeDir" => return Some(Self::EyeDirection),
            "viewInverse" => "InvView",
            _ => name,
        };
        let plain = name.strip_suffix("Transpose").unwrap_or(name);
        Some(Self::Matrix {
            is_inverse: plain.starts_with("Inv"),
            is_transposed: name.ends_with("Transpose"),
            kind: match plain.strip_prefix("Inv").unwrap_or(plain) {
                "World" => MatrixKind::World,
                "View" => MatrixKind::View,
                "Proj" | "Projection" => MatrixKind::Projection,
                "WorldView" => MatrixKind::WorldView,
                "ViewProj" | "ViewProjection" => MatrixKind::ViewProjection,
                "WorldViewProj" | "WorldViewProjection" => MatrixKind::WorldViewProjection,
                _ => return None,
            },
        })
    }

    /// Returns the values of up to four registers. The eye has only the first.
    pub fn rows(self, matrices: &CameraMatrices, world: impl FnOnce() -> Mat4) -> [[f32; 4]; 4] {
        let camera = &matrices.camera;
        let eye = |value: Vec3, w| [value.extend(w).into(), [0.; 4], [0.; 4], [0.; 4]];
        match self {
            Self::EyePosition => eye(camera.world.translation, 1.),
            Self::EyeDirection => eye(camera.axes()[0], 0.),
            Self::Matrix {
                kind,
                is_inverse,
                is_transposed,
            } => {
                let mut matrix = matrices.matrix(kind, world);
                if is_inverse {
                    matrix = matrix.inverse();
                }
                if !is_transposed {
                    matrix = matrix.transpose();
                }
                matrix.to_cols_array_2d()
            }
        }
    }
}

/// A camera with the matrices that shaders get.
#[derive(Clone, Copy, Debug)]
pub struct CameraMatrices {
    pub(super) camera: Camera,
    view: Mat4,
    projection: Mat4,
    view_projection: Mat4,
}

impl Default for CameraMatrices {
    fn default() -> Self {
        Self::new(&Camera::default())
    }
}

impl CameraMatrices {
    pub fn new(camera: &Camera) -> Self {
        let [view, projection] = [camera.view(), camera.projection()];
        Self {
            camera: *camera,
            view,
            projection,
            view_projection: projection * view,
        }
    }

    fn matrix(&self, kind: MatrixKind, world: impl FnOnce() -> Mat4) -> Mat4 {
        match kind {
            MatrixKind::World => world(),
            MatrixKind::View => self.view,
            MatrixKind::Projection => self.projection,
            MatrixKind::WorldView => self.view * world(),
            MatrixKind::ViewProjection => self.view_projection,
            MatrixKind::WorldViewProjection => self.view_projection * world(),
        }
    }
}
