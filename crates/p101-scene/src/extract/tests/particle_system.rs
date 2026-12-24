use super::*;
use fastrand::Rng;
use glam::Mat3;
use p101_engine::abi::{
    Property,
    mesh::{MaterialInstance, MeshDrawState, ParticleArrays},
};

/// A master or a particle's copy of one.
#[derive(Clone, Copy)]
pub struct ParticleTree {
    pub master_index: usize,
    pub root: *mut Node,
    pub mesh: TestMesh,
}

/// A particle system that draws a copy of a small tree for each particle.
pub struct TestParticleSystem {
    game: &'static TestGame,
    pub node: *mut Node,
    pub draw_state: *mut MeshDrawState,
    pub arrays: ParticleArrays,
    /// Changes what the next simulations leave in the system.
    pub edit_arrays: fn(&mut ParticleArrays),
    /// An opaque mesh, and a see-through one with two nodes above it.
    pub masters: [ParticleTree; 2],
    pub particles: Vec<ParticleTree>,
    /// The indices of the particles that live on and those of the masters of new ones, for the next
    /// simulation.
    pub next: Option<(Vec<usize>, Vec<usize>)>,
    random: Rng,
}

impl TestParticleSystem {
    pub const MAX_PARTICLES: usize = 6;

    /// Makes a system that shows one particle of each master.
    pub fn new(game: &'static TestGame, has_rotations: bool, seed: u64) -> Self {
        let layout = &game.engine.particles;
        let system = game.node(TestGame::PARTICLE_SYSTEM);
        let opaque = game.mesh();
        opaque.set_alpha(1.);
        let see_through = game.with_file_shader(game.mesh_with_access(TestGame::DYNAMIC_ACCESS));
        let masters = [
            Self::new_master(game, 0, opaque, &[]),
            Self::new_master(game, 1, see_through, &[2., 3.]),
        ];
        game.move_node(masters[1].root, Vec3::Y);
        let roots = TestGame::new_children(&masters.map(|master| master.root));
        layout.masters.set(system, roots);
        let mut arrays = layout.arrays.get(system);
        arrays.positions = Self::array();
        arrays.ages = Self::array();
        arrays.generations = Self::array();
        arrays.sizes = Self::array();
        arrays.scales = Self::array();
        arrays.axes = Self::array();
        if has_rotations {
            arrays.angles = Self::array();
        }
        arrays.tree_parent = game.node("NiNode");
        layout.arrays.set(system, arrays);
        let draw_state = game.engine.mesh.draw_state.address_in(system.cast());
        let draw_state = draw_state.unwrap();
        draw_state.edit(|state| {
            state.properties = TestGame::properties();
            state.effects = TestGame::effects(&[]);
            state.modifiers[0] = TestGame::allocate(layout.complete.vtable().addr(), 0x100);
            state.modifier_count = 1;
            state.enabled_modifiers = 1;
        });
        let mut particles = Self {
            game,
            node: system,
            draw_state,
            arrays,
            edit_arrays: |_| {},
            masters,
            particles: vec![],
            next: None,
            random: Rng::with_seed(seed),
        };
        particles.replace_particles(&[], &[0, 1]);
        particles
    }

    fn array<T: Copy + Default>() -> *mut T {
        TestGame::leak_array(&[T::default(); Self::MAX_PARTICLES])
    }

    /// Makes a master of the mesh, with a new node above it for each position. The mesh gets the first
    /// position and each new node the next one. The topmost node stays where it is.
    fn new_master(
        game: &TestGame,
        master_index: usize,
        mesh: TestMesh,
        positions: &[f32],
    ) -> ParticleTree {
        Self::list_properties(game, &mesh);
        mesh.set_shader_picked(false);
        game.remove_rank(&mesh);
        let mut root = mesh.node;
        for position in positions {
            game.move_node(root, Vec3::splat(*position));
            let parent = game.node("NiNode");
            game.attach(parent, root);
            root = parent;
        }
        ParticleTree {
            master_index,
            root,
            mesh,
        }
    }

    /// Moves the material and the textures from the draw state to the list of the node, where a
    /// mesh that is never drawn has them.
    fn list_properties(game: &TestGame, mesh: &TestMesh) {
        let layout = &game.engine.node;
        let properties = mesh.properties.get();
        let mut first = null_mut();
        for property in [
            properties.material.cast(),
            properties.texturing.cast::<Property>(),
        ] {
            let link = TestGame::allocate(0, 0x18);
            layout.property.set(link, property);
            layout.next_property.set(link, first);
            first = link;
        }
        layout.properties.set(mesh.node, first);
        mesh.draw_state.edit(|state| state.properties = null_mut());
    }

    /// Copies the mesh of a master for a new particle. The copy has a shader state, a sort key, a material
    /// and a texturing property of its own, and shares the texture map with its master, and the lights and
    /// the other properties with the system.
    fn copy_mesh(&mut self, original: &TestMesh) -> TestMesh {
        let (game, engine) = (self.game, self.game.engine);
        let (layout, system) = (&engine.node, self.draw_state.get());
        let node: *mut [u8; TestGame::NODE_BYTES] = original.node.cast();
        let node: *mut Node = TestGame::copy(node).cast();
        layout.parent.set(node, null_mut());

        let material = TestGame::copy(original.properties.get().material);
        let properties = TestGame::copy(system.properties);
        properties.edit(|properties| {
            properties.material = material;
            properties.texturing = TestGame::texturing(original.map);
        });
        let draw_state = engine.mesh.draw_state.address_in(node.cast()).unwrap();
        let instances = draw_state.get().material_instances;
        let instances = TestGame::copy(instances.cast::<[MaterialInstance; 2]>());
        let instances: *mut MaterialInstance = instances.cast();
        draw_state.edit(|state| {
            state.material_instances = instances;
            state.properties = properties;
            state.effects = system.effects;
        });

        let sort_key = game.extra_data("Other", &engine.extra_data.integer, 0);
        let (extra_data, count) = (layout.extra_data.get(node), layout.extra_count.get(node));
        let others = (1..count.into()).map(|index| extra_data.wrapping_add(index).get());
        let extra_data: Vec<_> = [sort_key].into_iter().chain(others).collect();
        game.set_extra_data(node, &extra_data);
        let mesh = TestMesh {
            node,
            draw_state,
            instance: instances.wrapping_add(1),
            properties,
            sort_key,
            ..*original
        };
        game.assign_rank(&mesh);
        mesh
    }

    /// Makes a new particle with nodes of its own.
    fn copy_master(&mut self, master: usize) -> ParticleTree {
        let master = self.masters[master];
        let mesh = self.copy_mesh(&master.mesh);
        let (game, layout) = (self.game, &self.game.engine.node);
        let (mut root, mut original) = (mesh.node, master.mesh.node);
        while original != master.root {
            original = layout.parent.get(original);
            let parent = game.node("NiNode");
            layout.local.set(parent, layout.local.get(original));
            game.attach(parent, root);
            root = parent;
        }
        game.set_hidden(root, false);
        ParticleTree {
            root,
            mesh,
            ..master
        }
    }

    /// Replaces and moves the particles, as the engine does when it completes a simulation.
    pub fn complete_simulation(&mut self) {
        let game = self.game;
        if let Some((survivors, new)) = self.next.take() {
            self.replace_particles(&survivors, &new);
        }
        let world = game.walk()[&self.node].world;
        let (scale, rotation, translation) = world.to_scale_rotation_translation();
        let world = Transform {
            rotation: Mat3::from_quat(rotation.conjugate()).to_cols_array(),
            translation: translation.to_array(),
            scale: scale.x,
        };
        let tree_parent = self.arrays.tree_parent;
        game.engine.node.world.set(tree_parent, world);
        for slot in 0..Self::MAX_PARTICLES as u16 {
            let particle = self.particles.get(usize::from(slot));
            let root = particle.map_or(null_mut(), |it| it.root);
            if TestGame::child(tree_parent, slot) != root {
                game.set_at(tree_parent, slot, root);
            }
        }
        (0..self.particles.len()).for_each(|index| self.move_particle(index));
        self.arrays.count = self.particles.len() as u32;
        let mut arrays = self.arrays;
        (self.edit_arrays)(&mut arrays);
        game.engine.particles.arrays.set(self.node, arrays);
    }

    /// Makes the material of the system opaque and gives it to all particles. Their masters keep only
    /// their textures.
    pub fn share_material(&self) {
        let layout = &self.game.engine.node;
        let material = self.draw_state.get().properties.get().material;
        material.edit(|material| material.alpha = 1.);
        for particle in &self.particles {
            let properties = particle.mesh.properties;
            properties.edit(|properties| properties.material = material);
        }
        for master in &self.masters {
            let texturing = layout.properties.get(master.mesh.node);
            layout.next_property.set(texturing, null_mut());
        }
    }

    /// Lets some particles die and new ones start, from the next simulation on.
    pub fn show_random(&mut self) {
        let random = &mut self.random;
        let mut survivors: Vec<_> = (0..self.particles.len()).collect();
        survivors.retain(|_| random.u8(0..8) != 0);
        random.shuffle(&mut survivors);
        let free = survivors.len()..Self::MAX_PARTICLES;
        let is_new = |_: &usize| random.u8(0..4) != 0;
        let count = free.take_while(is_new).count();
        let masters: Vec<_> = (0..count).map(|_| random.usize(0..2)).collect();
        self.next = Some((survivors, masters));
    }

    fn replace_particles(&mut self, survivors: &[usize], masters: &[usize]) {
        let old = std::mem::take(&mut self.particles);
        for (index, particle) in old.iter().enumerate() {
            if !survivors.contains(&index) {
                self.free(particle);
            }
        }
        self.particles = survivors.iter().map(|&index| old[index]).collect();
        for &master in masters {
            let particle = self.copy_master(master);
            self.particles.push(particle);
        }
    }

    /// Takes the particle off the system and overwrites it as if other objects had got its memory.
    fn free(&mut self, particle: &ParticleTree) {
        let properties = particle.mesh.properties.get();
        self.game.detach(self.arrays.tree_parent, particle.root);
        self.game.free(particle.root);
        TestGame::overwrite(properties.material);
        TestGame::overwrite(properties.texturing);
        TestGame::overwrite(particle.mesh.properties);
    }

    /// Gives the particle a random place, size and rotation.
    fn move_particle(&mut self, index: usize) {
        let (tree, arrays) = (&mut self.particles[index], &self.arrays);
        let mut random = || self.random.f32() * 2. - 1.;
        let position = Vec3::new(random(), random(), random()) * 20.;
        let axis = Vec3::new(random(), random(), 2.).normalize();
        let (size, scale, angle) = (random() + 1.5, random(), random() * 3.);
        let age = random() + 1.;
        if let Some(inputs) = &mut tree.mesh.file_inputs {
            inputs.time = arrays.ages.wrapping_add(index);
        }
        let generation = self.random.u32(..) << 12 | tree.master_index as u32;
        let layout = &self.game.engine.node.local;
        let mut rotation = layout.get(self.masters[tree.master_index].root).rotation;
        (arrays.positions.wrapping_add(index)).set(position.to_array());
        arrays.ages.wrapping_add(index).set(age);
        arrays.generations.wrapping_add(index).set(generation);
        arrays.sizes.wrapping_add(index).set(size);
        arrays.scales.wrapping_add(index).set(scale);
        arrays.axes.wrapping_add(index).set(axis.to_array());
        if !arrays.angles.is_null() {
            arrays.angles.wrapping_add(index).set(angle);
            rotation = Mat3::from_axis_angle(axis, angle).to_cols_array();
        }
        let local = Transform {
            rotation,
            translation: position.to_array(),
            scale: (size * scale).abs(),
        };
        layout.set(tree.root, local);
    }

    /// Frees the masters with their buffers and the particles, but not the node of the system.
    pub fn delete(&self) {
        for master in &self.masters {
            self.game.free(master.root);
            self.game.delete_buffers(&master.mesh);
        }
        self.game.free(self.arrays.tree_parent);
    }
}
