use super::{cull::Culler, mesh::Mesh};
use crate::{
    frame::ParticleSystem,
    plan::{Draw, FallbackReasons},
    transform::Transform,
};
use glam::Mat3;
use p101_scene::{stream::Particle, world_split::DrawId};

#[derive(Clone, Copy)]
struct ParticleTransforms {
    /// Before billboards turn to the camera, for culling and sorting.
    unoriented: Transform,
    /// After that, for drawing.
    oriented: Transform,
}

impl ParticleSystem {
    /// Returns the transform that a particle gives its master: its own place and scale, and its own
    /// rotation if the particles have one.
    fn local_transform(&self, particle: &Particle, master_rotation: Mat3) -> Transform {
        let rotation = if self.has_rotations {
            Mat3::from_axis_angle(particle.axis.into(), -particle.angle)
        } else {
            master_rotation
        };
        Transform {
            rotation,
            translation: particle.position.into(),
            scale: particle.scale,
        }
    }
}

impl Culler<'_> {
    pub(super) fn add_quad_system(
        &mut self,
        system_entry: usize,
        mesh: &Mesh,
    ) -> Result<(), FallbackReasons> {
        let quad_systems = &self.context.frame.particles.quad_systems;
        match quad_systems.get(&self.members[system_entry].id) {
            Some(system) if !system.particles.is_empty() => {
                self.add_mesh(system_entry, mesh, system.bound.into(), |_| system.world)
            }
            _ => Ok(()),
        }
    }

    /// Adds a copy of its master for each particle in our view. One outside does not make the system
    /// partly visible, unlike a mesh below a billboard.
    pub(super) fn add_particle_system(
        &mut self,
        system_entry: usize,
    ) -> Result<(), FallbackReasons> {
        let (tree, frame, members) = (self.context.tree, self.context.frame, self.members);
        let unit = members[system_entry].id;
        let system = frame.particles.systems.get(&unit);
        let Some(system) = system.filter(|it| frame.is_in_our_view(it.bound)) else {
            return Ok(());
        };
        let mut placed = vec![];
        for (index, particle) in system.particles.iter().enumerate() {
            let master = tree[unit].child_at(particle.child_slot);
            let master_entry = master.and_then(|master| members.find(tree, master));
            let master_entry = master_entry.ok_or(FallbackReasons::INVALID_PARTICLES)?;
            placed.clear();
            for entry in members.subtrees.range(master_entry) {
                let transforms = self.place_in_copy(entry, master_entry, system, particle, &placed);
                placed.push(transforms);
                if let Some(transforms) = transforms {
                    let id = DrawId::of_particle(unit, index, members[entry].id);
                    self.add_particle_mesh(id, entry, particle.age, transforms)?;
                }
            }
        }
        Ok(())
    }

    /// Adds the draw of a node in a particle's copy of its master, if it is a mesh in our view. One
    /// that we cannot draw leaves the system to the game even out of view.
    fn add_particle_mesh(
        &mut self,
        id: DrawId,
        entry: usize,
        age: f32,
        transforms: ParticleTransforms,
    ) -> Result<(), FallbackReasons> {
        let frame = self.context.frame;
        let node = &self.context.tree[self.members[entry].id];
        let is_inside_unit = true;
        let reasons = node.fallback_reasons(is_inside_unit);
        if !reasons.is_empty() {
            return Err(reasons);
        }
        let Some(mesh) = &node.mesh else {
            return Ok(());
        };
        if transforms.oriented.scale == 0. {
            return Ok(());
        }
        let world_bound = transforms.unoriented.transform_sphere(node.model_bound());
        let draw = self.new_draw(id, node.id, mesh, transforms.oriented, world_bound, None)?;
        if frame.is_in_our_view(world_bound) {
            if !frame.is_in_engine_view(world_bound) {
                self.lists.partly_visible.insert(id.unit);
            }
            self.lists.draws.push(Draw {
                is_particle: true,
                time: age,
                ..draw
            });
        }
        Ok(())
    }

    /// Returns the transforms of a node in a particle's copy of its master, or `None` if it or a node
    /// above it is hidden or faded, which does not count for the master itself. `placed` holds those of
    /// the nodes before it.
    fn place_in_copy(
        &self,
        entry: usize,
        master_entry: usize,
        system: &ParticleSystem,
        particle: &Particle,
        placed: &[Option<ParticleTransforms>],
    ) -> Option<ParticleTransforms> {
        let member = &self.members[entry];
        let node = &self.context.tree[member.id];
        let local = self.transforms.local_transforms[entry];
        let (parent, local) = if entry == master_entry {
            let system_transforms = ParticleTransforms {
                unoriented: system.world,
                oriented: system.world,
            };
            let local = system.local_transform(particle, local.rotation);
            (system_transforms, local)
        } else if node.is_hidden_or_faded() {
            return None;
        } else {
            (placed[member.parent_entry.unwrap() - master_entry]?, local)
        };
        let world = parent.oriented.compose(&local);
        let camera = &self.context.frame.camera;
        Some(ParticleTransforms {
            unoriented: parent.unoriented.compose(&local),
            oriented: node
                .billboard
                .map_or(world, |mode| camera.orient_billboard(mode, &world)),
        })
    }
}
