//! The particles of one system, read from the arrays of the engine.

use crate::stream::{Particle, QuadParticle};
use p101_engine::abi::{Plain, mesh::ParticleArrays};
use p101_hooks::{GameMemory, MemoryError};

/// Reads the particles of a system into memory that it keeps.
pub(super) struct ParticleReader {
    particles: Vec<Particle>,
    quads: Vec<QuadParticle>,
}

impl ParticleReader {
    pub const MAX_PARTICLES: usize = 1 << 10;

    pub fn new() -> Self {
        Self {
            particles: Vec::with_capacity(Self::MAX_PARTICLES),
            quads: Vec::with_capacity(Self::MAX_PARTICLES),
        }
    }

    /// Returns the quads, or `None` if they have no positions.
    pub fn read_quads(
        &mut self,
        game: GameMemory<'_>,
        arrays: &ParticleArrays,
    ) -> Result<Option<&[QuadParticle]>, MemoryError> {
        if arrays.positions.is_null() && arrays.count > 0 {
            return Ok(None);
        }
        let quad = QuadParticle {
            position: [0.0; 3],
            size: 1.0,
            angle: 0.0,
            color: u32::MAX,
        };
        let quads = &mut self.quads;
        quads.clear();
        quads.resize(arrays.count as usize, quad);
        Self::read_array(game, arrays.positions, quads, |it, value| {
            it.position = value
        })?;
        Self::read_array(game, arrays.sizes, quads, |it, value| it.size = value)?;
        Self::read_array(game, arrays.scales, quads, |it, value| it.size *= value)?;
        Self::read_array(game, arrays.angles, quads, |it, value| it.angle = value)?;
        Self::read_array(game, arrays.colors, quads, |it, value| it.color = value)?;
        Ok(Some(quads))
    }

    /// Returns the particles, or `None` if one of their arrays is missing. `master_slots` is the length of
    /// the system's list of masters. A number past its end means the last one.
    pub fn read_particles(
        &mut self,
        game: GameMemory<'_>,
        arrays: &ParticleArrays,
        master_slots: u16,
    ) -> Result<Option<&[Particle]>, MemoryError> {
        let is_array_missing = arrays.generations.is_null()
            || arrays.positions.is_null()
            || arrays.sizes.is_null()
            || arrays.scales.is_null()
            || arrays.ages.is_null();
        if is_array_missing && arrays.count > 0 {
            return Ok(None);
        }
        let particle = Particle {
            child_slot: 0,
            position: [0.0; 3],
            scale: 1.0,
            angle: 0.0,
            axis: [0.0; 3],
            age: 0.0,
        };
        let particles = &mut self.particles;
        particles.clear();
        particles.resize(arrays.count as usize, particle);
        let last_slot = master_slots.saturating_sub(1);
        Self::read_array(game, arrays.generations, particles, |it, value| {
            it.child_slot = last_slot.min((value & ParticleArrays::MASTER_MASK) as u16);
        })?;
        Self::read_array(game, arrays.positions, particles, |it, value| {
            it.position = value
        })?;
        Self::read_array(game, arrays.sizes, particles, |it, value| {
            it.scale = value.abs()
        })?;
        Self::read_array(game, arrays.scales, particles, |it, value| {
            it.scale *= value.abs()
        })?;
        Self::read_array(game, arrays.ages, particles, |it, value| it.age = value)?;
        if arrays.has_rotations() {
            Self::read_array(game, arrays.angles, particles, |it, value| it.angle = value)?;
            Self::read_array(game, arrays.axes, particles, |it, value| it.axis = value)?;
        }
        Ok(Some(particles))
    }

    /// Sets one value of every particle, or none if the system has no such array.
    fn read_array<T: Plain + Copy + Default, P>(
        game: GameMemory<'_>,
        mut array: *mut T,
        particles: &mut [P],
        set: impl Fn(&mut P, T),
    ) -> Result<(), MemoryError> {
        if array.is_null() {
            return Ok(());
        }
        let mut values = [T::default(); 32];
        for particles in particles.chunks_mut(values.len()) {
            let values = &mut values[..particles.len()];
            game.read_slice(array, values)?;
            array = array.wrapping_add(particles.len());
            for (particle, value) in particles.iter_mut().zip(values) {
                set(particle, *value);
            }
        }
        Ok(())
    }
}
