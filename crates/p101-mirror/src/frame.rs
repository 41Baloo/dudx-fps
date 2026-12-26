use crate::{
    plan::{Camera, QuadSystem},
    transform::{BoundingSphere, Transform},
};
use hashbrown::HashMap;
use p101_scene::{
    FrustumPlanes,
    stream::{self, NodeId, Particle},
};
use std::time::Duration;

/// Each particle is drawn as a copy of its master, a child of the system.
pub(crate) struct ParticleSystem {
    pub world: Transform,
    pub bound: BoundingSphere,
    pub has_own_rotations: bool,
    pub particles: Vec<Particle>,
}

impl From<stream::Particles<'_>> for ParticleSystem {
    fn from(record: stream::Particles<'_>) -> Self {
        Self {
            world: record.world.into(),
            bound: record.bound.into(),
            has_own_rotations: record.has_own_rotations,
            particles: record.particles.to_vec(),
        }
    }
}

#[derive(Default)]
pub(crate) struct FrameParticles {
    pub systems: HashMap<NodeId, ParticleSystem>,
    pub quad_systems: HashMap<NodeId, QuadSystem>,
}

pub(crate) struct Frame {
    pub number: u64,
    pub timestamp: Duration,
    /// Seconds on the game's clock.
    pub time: f64,
    pub camera: Camera,
    pub world_root: NodeId,
    pub particles: FrameParticles,
    /// The engine's view with its sides widened by [`stream::Camera::MAX_PREDICTED_TURN`].
    our_view: FrustumPlanes,
    engine_view: FrustumPlanes,
}

impl Frame {
    pub fn new(record: &stream::Frame, particles: FrameParticles) -> Self {
        let view = |turn| FrustumPlanes::new(&record.camera, turn).expect("the view has a volume");
        Self {
            number: record.number,
            timestamp: Duration::from_nanos(record.timestamp),
            time: record.time,
            camera: record.camera.into(),
            world_root: record.world_root,
            particles,
            our_view: view(stream::Camera::MAX_PREDICTED_TURN),
            engine_view: view(0.),
        }
    }

    pub fn is_in_our_view(&self, sphere: BoundingSphere) -> bool {
        (self.our_view).intersects(sphere.center.extend(sphere.radius).into())
    }

    pub fn is_in_engine_view(&self, sphere: BoundingSphere) -> bool {
        (self.engine_view).intersects(sphere.center.extend(sphere.radius).into())
    }
}
