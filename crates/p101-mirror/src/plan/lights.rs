use super::{Draw, Quantity};
use glam::Vec3;
use p101_scene::stream::{Color, Light, LightKind, LightListId};

/// The lights that are on, for the meshes that share the list.
#[derive(Clone, Debug)]
pub(crate) struct LightList {
    pub id: LightListId,
    pub ambient_sum: [f32; 4],
    /// All but the ambient ones.
    lights: Vec<Light>,
}

/// One property of one light. Generated shaders count the lights of each kind, shaders from files
/// count all but the ambient ones together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LightConstant {
    /// `None` if it counts all lights but the ambient ones.
    kind: Option<LightKind>,
    index: usize,
    property: LightProperty,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum LightProperty {
    Ambient,
    Diffuse,
    Specular,
    Position,
    Direction,
    /// Direction from the light to the draw, in the space of the mesh.
    ModelDirection,
    Attenuation,
}

impl LightConstant {
    /// The light that a name without a number means: the second one.
    const UNNUMBERED_INDEX: usize = 1;

    pub fn from_name(name: &str) -> Option<Self> {
        let prefixes = [
            ("Point", Some(LightKind::Point)),
            ("Dir", Some(LightKind::Directional)),
            ("Light", None),
        ];
        let mut prefixes = prefixes.into_iter();
        let (kind, name) =
            prefixes.find_map(|(prefix, kind)| Some((kind, name.strip_prefix(prefix)?)))?;
        let property = name.trim_end_matches(|c: char| c.is_ascii_digit());
        Some(Self {
            kind,
            index: match (kind, &name[property.len()..]) {
                (Some(_), "") => Self::UNNUMBERED_INDEX,
                (_, number) => number.parse().ok()?,
            },
            property: match (kind, property) {
                (_, "Ambient") => LightProperty::Ambient,
                (_, "Diffuse") => LightProperty::Diffuse,
                (_, "Specular") => LightProperty::Specular,
                (Some(LightKind::Point), "WorldPosition") => LightProperty::Position,
                (Some(LightKind::Point), "Attenuation") => LightProperty::Attenuation,
                (Some(LightKind::Directional), "WorldDirection") => LightProperty::Direction,
                (None, "Diff") => LightProperty::Diffuse,
                (None, "Pos") => LightProperty::Position,
                (None, "Dir") => LightProperty::ModelDirection,
                (None, "Atten") => LightProperty::Attenuation,
                _ => return None,
            },
        })
    }

    pub fn quantity(self) -> Quantity {
        match self.property {
            LightProperty::Position => Quantity::Position,
            LightProperty::Direction | LightProperty::ModelDirection => Quantity::Rotation,
            _ => Quantity::Amount,
        }
    }

    /// Returns the value for a light that is not there.
    fn default_value(self) -> [f32; 4] {
        match self.property {
            LightProperty::Direction | LightProperty::ModelDirection => [1., 0., 0., 1.],
            LightProperty::Attenuation => [1., 0., 0., 0.],
            _ => [0., 0., 0., 1.],
        }
    }
}

impl LightList {
    /// A directional light is this far away.
    const FAR: f32 = 1048576.;
    /// A point light that is closer to a draw has no direction.
    const MIN_DISTANCE: f32 = 1e-6;

    pub fn new(id: LightListId, lights: &[Light]) -> Self {
        let is_ambient = |light: &&Light| light.kind == LightKind::Ambient;
        let ambient = lights.iter().filter(is_ambient);
        let ambient_sum: Vec3 = ambient.map(|it| Self::dimmed(it, it.ambient)).sum();
        let others = lights.iter().filter(|it| !is_ambient(it));
        Self {
            id,
            ambient_sum: ambient_sum.extend(1.).into(),
            lights: others.copied().collect(),
        }
    }

    fn dimmed(light: &Light, Color { red, green, blue }: Color) -> Vec3 {
        Vec3::new(red, green, blue) * light.dimmer
    }

    /// Returns a value of a light, or the default if there is no such light.
    pub(super) fn value(&self, constant: LightConstant, draw: &Draw) -> [f32; 4] {
        let lights = self.lights.iter();
        let mut lights = lights.filter(|it| constant.kind.is_none_or(|kind| kind == it.kind));
        let Some(light) = lights.nth(constant.index) else {
            return constant.default_value();
        };
        let is_directional = light.kind == LightKind::Directional;
        let (value, w) = match constant.property {
            LightProperty::Ambient => (Self::dimmed(light, light.ambient), 1.),
            LightProperty::Diffuse => (Self::dimmed(light, light.diffuse), 1.),
            LightProperty::Specular => (Self::dimmed(light, light.specular), 1.),
            LightProperty::Position if is_directional => {
                (Vec3::from(light.direction) * -Self::FAR, 1.)
            }
            LightProperty::Position => (light.position.into(), 1.),
            LightProperty::Direction => (light.direction.into(), 1.),
            LightProperty::ModelDirection => (Self::model_direction(light, draw), 1.),
            LightProperty::Attenuation if is_directional => (Vec3::X, 0.),
            LightProperty::Attenuation => (light.attenuation.into(), 0.),
        };
        value.extend(w).into()
    }

    fn model_direction(light: &Light, draw: &Draw) -> Vec3 {
        let mut direction = light.direction.into();
        if light.kind == LightKind::Point {
            let offset = draw.center - Vec3::from(light.position);
            let distance = offset.length();
            direction = if distance > Self::MIN_DISTANCE {
                offset * (1. / distance)
            } else {
                Vec3::ZERO
            };
        }
        draw.world.rotation.mul_transpose_vec3(direction)
    }
}
