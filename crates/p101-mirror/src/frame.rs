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

/// The particles of one system in a frame. Each is drawn as a copy of its master, a child of the
/// system.
pub(crate) struct ParticleSystem {
    /// The transform that the particles are relative to.
    pub world: Transform,
    pub bound: BoundingSphere,
    /// Whether each particle has a rotation of its own, instead of that of its master.
    pub has_rotations: bool,
    pub particles: Vec<Particle>,
}

impl From<stream::Particles<'_>> for ParticleSystem {
    fn from(record: stream::Particles<'_>) -> Self {
        Self {
            world: record.world.into(),
            bound: record.bound.into(),
            has_rotations: record.has_rotations,
            particles: record.particles.to_vec(),
        }
    }
}

/// The live particles of a frame by their system.
#[derive(Default)]
pub(crate) struct FrameParticles {
    pub systems: HashMap<NodeId, ParticleSystem>,
    pub quad_systems: HashMap<NodeId, QuadSystem>,
}

/// What changes with every frame, apart from the nodes.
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
    /// # Panics
    ///
    /// If the view has no volume. The extraction leaves such a frame to the game.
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

    /// Returns whether any of the sphere is in our view, which is wider than the engine's because the
    /// draw thread may still turn the camera.
    pub fn is_in_our_view(&self, sphere: BoundingSphere) -> bool {
        (self.our_view).intersects(sphere.center.extend(sphere.radius).into())
    }

    pub fn is_in_engine_view(&self, sphere: BoundingSphere) -> bool {
        (self.engine_view).intersects(sphere.center.extend(sphere.radius).into())
    }
}
