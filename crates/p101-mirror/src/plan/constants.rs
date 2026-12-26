use super::{FallbackReasons, PlannedDraw, camera::CameraConstant, lights::LightConstant};
use arrayvec::ArrayVec;
use p101_scene::stream::{AttributeName, Color, TextureTransform};
use std::{fmt, ops::Range};

#[derive(Clone, Debug, PartialEq)]
pub struct ShaderConstant {
    pub registers: Range<u32>,
    source: ConstantSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quantity {
    Rotation,
    Position,
    /// In seconds.
    Time,
    Amount,
}

impl Quantity {
    pub fn is_near(self, engine: f32, ours: f32) -> bool {
        let tolerance = match self {
            Self::Rotation => 0.001,
            Self::Position | Self::Time => 0.1,
            Self::Amount => 0.02 * ours.abs() + f32::EPSILON,
        };
        engine == ours || ours.is_finite() && (engine - ours).abs() <= tolerance
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ConstantSource {
    Camera(CameraConstant),
    MaterialAmbient,
    MaterialDiffuse,
    MaterialSpecular,
    MaterialEmissive,
    MaterialPower,
    FogDensity,
    FogNearFar,
    FogColor,
    AmbientSum,
    Light(LightConstant),
    TextureTransform,
    EnvironmentProjection,
    BumpMatrix,
    Time,
    Attribute(AttributeName),
}

impl fmt::Display for ShaderConstant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.source {
            ConstantSource::Attribute(name) => write!(f, "Attribute {name}"),
            source => write!(f, "{source:?}"),
        }
    }
}

impl ShaderConstant {
    pub(super) fn from_name(name: &str, registers: Range<u32>) -> Option<Self> {
        let attribute = || AttributeName::new(name.as_bytes()).map(ConstantSource::Attribute);
        let source = ConstantSource::from_name(name).or_else(attribute)?;
        let has_valid_size = match source {
            ConstantSource::Camera(CameraConstant::Matrix { .. }) => registers.len() <= 4,
            ConstantSource::TextureTransform => registers.len() == 2,
            ConstantSource::EnvironmentProjection => registers.len() == 4,
            _ => registers.len() == 1,
        };
        has_valid_size.then_some(Self { registers, source })
    }

    pub(super) fn camera(&self) -> Option<CameraConstant> {
        match self.source {
            ConstantSource::Camera(constant) => Some(constant),
            _ => None,
        }
    }

    pub(crate) fn required_inputs(&self) -> FallbackReasons {
        match self.source {
            ConstantSource::AmbientSum | ConstantSource::Light(_) => {
                FallbackReasons::MISSING_LIGHTS
            }
            ConstantSource::TextureTransform => FallbackReasons::MISSING_TEXTURE_TRANSFORM,
            ConstantSource::EnvironmentProjection => FallbackReasons::MISSING_ENVIRONMENT,
            _ => FallbackReasons::empty(),
        }
    }

    /// `register` counts from the first of the constant.
    pub fn quantity(&self, register: usize, component: usize) -> Quantity {
        match self.source {
            ConstantSource::Camera(CameraConstant::Matrix { is_transposed, .. }) => {
                let column = if is_transposed { register } else { component };
                if column == 3 {
                    Quantity::Position
                } else {
                    Quantity::Rotation
                }
            }
            ConstantSource::Camera(CameraConstant::EyePosition) => Quantity::Position,
            ConstantSource::Camera(CameraConstant::EyeDirection)
            | ConstantSource::TextureTransform
            | ConstantSource::EnvironmentProjection => Quantity::Rotation,
            ConstantSource::Light(light) => light.quantity(),
            ConstantSource::Time => Quantity::Time,
            _ => Quantity::Amount,
        }
    }

    pub(crate) fn attribute(&self) -> Option<AttributeName> {
        match self.source {
            ConstantSource::Attribute(name) => Some(name),
            _ => None,
        }
    }
}

impl ConstantSource {
    fn from_name(name: &str) -> Option<Self> {
        if let Some(set) = name.strip_prefix("UVSet") {
            let number = set.strip_suffix("_TexTransform")?;
            let is_number = !number.is_empty() && number.bytes().all(|c| c.is_ascii_digit());
            return is_number.then_some(Self::TextureTransform);
        }
        let name = name.strip_prefix("g_").unwrap_or(name);
        if let Some(constant) = CameraConstant::from_name(name) {
            return Some(Self::Camera(constant));
        }
        Some(match name {
            "MaterialAmbient" => Self::MaterialAmbient,
            "MaterialDiffuse" => Self::MaterialDiffuse,
            "MaterialSpecular" => Self::MaterialSpecular,
            "MaterialEmissive" => Self::MaterialEmissive,
            "MaterialPower" => Self::MaterialPower,
            "FogDensity" => Self::FogDensity,
            "FogNearFar" => Self::FogNearFar,
            "FogColor" => Self::FogColor,
            "AmbientLight" => Self::AmbientSum,
            "curTime" => Self::Time,
            "EnvironmentMapWorldProjectionTransform0" => Self::EnvironmentProjection,
            "BumpMatrix" => Self::BumpMatrix,
            _ => Self::Light(LightConstant::from_name(name)?),
        })
    }
}

impl PlannedDraw<'_> {
    /// One value for each register. May panic if the constant is of neither of the draw's shaders.
    pub fn constant_values(&self, constant: &ShaderConstant) -> ArrayVec<[f32; 4], 4> {
        let (resources, material) = (&self.plan.resources, &self.draw.inputs.material);
        let color = |Color { red, green, blue }: Color, alpha| [red, green, blue, alpha];
        let material_color = |base| color(base, material.alpha);
        let lights = || {
            resources
                .light_list(self.draw.inputs.lights.unwrap())
                .unwrap()
        };
        let value = match constant.source {
            ConstantSource::Camera(camera) => {
                let rows = camera.rows(&self.plan.matrices, || self.draw.world.matrix());
                return rows.into_iter().take(constant.registers.len()).collect();
            }
            ConstantSource::TextureTransform => {
                let TextureTransform { u, v } = self.draw.inputs.texture_transform.unwrap();
                let rows = [u, v].map(|[x, y, offset]| [x, y, 0., offset]);
                return rows.into_iter().collect();
            }
            ConstantSource::EnvironmentProjection => {
                let TextureTransform { u, v } = self.draw.inputs.environment_projection.unwrap();
                let [u, v] = [u, v].map(|[x, y, z]| [x, y, z, 0.5]);
                return [u, v, [0.; 4], [0., 0., 0., 1.]].into();
            }
            ConstantSource::BumpMatrix => [1., 0., 0., 1.],
            ConstantSource::MaterialAmbient => material_color(material.ambient),
            ConstantSource::MaterialDiffuse => material_color(material.diffuse),
            ConstantSource::MaterialSpecular => material_color(material.specular),
            ConstantSource::MaterialEmissive => material_color(material.emissive),
            ConstantSource::MaterialPower => [material.power; 4],
            ConstantSource::FogDensity => [1. / self.fog_length(); 4],
            ConstantSource::FogNearFar => {
                let (start, end) = self.fog_range();
                [start, end, 0., 0.]
            }
            ConstantSource::FogColor => color(self.pipeline_state().render_state.fog.color, 0.),
            ConstantSource::AmbientSum => lights().ambient_sum,
            ConstantSource::Light(light) => lights().value(light, self.draw),
            ConstantSource::Time => [self.draw.shader_time; 4],
            ConstantSource::Attribute(name) => [self.pipeline_state().attribute(name).unwrap(); 4],
        };
        [value].into_iter().collect()
    }
}
