use super::PlannedDraw;
use crate::transform::Transform;
use glam::Vec3;
use p101_scene::stream::{BoundingSphere, QuadParticle, QuadParticles};
use zerocopy::{Immutable, IntoBytes};

/// A particle system that draws each particle as a square facing the camera.
#[derive(Clone, Debug, PartialEq)]
pub struct QuadSystem {
    /// Where the frame has it. An extra frame moves only [`Draw::world`](super::Draw::world) on.
    pub world: Transform,
    /// The world bound of all particles, for culling and sorting.
    pub bound: BoundingSphere,
    pub particles: Vec<QuadParticle>,
}

impl From<QuadParticles<'_>> for QuadSystem {
    fn from(record: QuadParticles<'_>) -> Self {
        Self {
            world: record.world.into(),
            bound: record.bound,
            particles: record.particles.to_vec(),
        }
    }
}

/// A corner of a particle in the space of its system.
#[repr(C)]
#[derive(Clone, Copy, Debug, IntoBytes, Immutable)]
pub struct QuadVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub texture_coordinates: [f32; 2],
    pub color: u32,
}

impl QuadVertex {
    /// Returns the corners counterclockwise from the top left.
    fn quad(particle: &QuadParticle, up: Vec3, right: Vec3) -> [Self; 4] {
        let (sin, cos) = particle.angle.sin_cos();
        let (up, right) = (up * cos + right * sin, right * cos - up * sin);
        [(-1., 1.), (-1., -1.), (1., -1.), (1., 1.)].map(|(x, y)| Self {
            position: (Vec3::from(particle.position) + (right * x + up * y) * particle.size).into(),
            normal: right.cross(up).into(),
            texture_coordinates: [(1. + x) / 2., (1. - y) / 2.],
            color: particle.color,
        })
    }
}

impl<'a> PlannedDraw<'a> {
    /// Returns a quad facing the camera for each particle, or `None` for an ordinary mesh.
    pub fn quads(&self) -> Option<impl ExactSizeIterator<Item = [QuadVertex; 4]> + use<'a>> {
        let system = self.plan.quad_systems.get(&self.draw.mesh)?;
        let to_system = self.draw.world.rotation.transpose();
        let [_, up, right] = self.plan.camera().axes().map(|axis| to_system * axis);
        let particles = system.particles.iter();
        Some(particles.map(move |particle| QuadVertex::quad(particle, up, right)))
    }
}
