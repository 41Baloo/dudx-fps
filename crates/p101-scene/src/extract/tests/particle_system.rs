use super::*;
use fastrand::Rng;
use p101_engine::abi::Property;
use std::mem::take;

#[derive(Clone, Copy)]
pub struct ParticleTree {
    pub master_index: usize,
    pub root: *mut Node,
    pub mesh: TestMesh,
}

pub struct TestParticleSystem {
    game: &'static TestGame,
    pub node: *mut Node,
    pub draw_state: *mut MeshDrawState,
    pub arrays: ParticleArrays,
    /// A mesh, and one with a node above it.
    pub masters: [ParticleTree; 2],
    pub particles: Vec<ParticleTree>,
    random: Rng,
}

impl TestParticleSystem {
    const MAX_PARTICLES: usize = 6;

    pub fn new(game: &'static TestGame, seed: u64) -> Self {
        let layout = &game.engine.particles;
        let system = game.node(TestGame::PARTICLE_SYSTEM);
        let masters = [0, 1].map(|master_index| {
            let mesh = game.mesh(TestGame::DYNAMIC_ACCESS);
            Self::list_properties(game, &mesh);
            mesh.instance.edit(|instance| instance.state = 1);
            game.remove_rank(&mesh);
            let mut root = mesh.node;
            if master_index == 1 {
                game.move_node(root, Vec3::splat(2.));
                root = game.node("NiNode");
                game.attach(root, mesh.node);
            }
            ParticleTree {
                master_index,
                root,
                mesh,
            }
        });
        let roots = TestGame::new_children(&masters.map(|master| master.root));
        layout.masters.set(system, roots);
        let mut arrays = layout.arrays.get(system);
        arrays.positions = Self::array();
        arrays.ages = Self::array();
        arrays.generations = Self::array();
        arrays.sizes = Self::array();
        arrays.scales = Self::array();
        arrays.axes = Self::array();
        if seed.is_multiple_of(2) {
            arrays.angles = Self::array();
        }
        arrays.tree_parent = game.node("NiNode");
        let draw_state = game.engine.mesh.draw_state.address_in(system.cast());
        let draw_state = draw_state.unwrap();
        draw_state.edit(|state| {
            state.properties = TestGame::properties();
            state.effects = TestGame::effects(&[]);
            state.modifiers[0] = new_object(layout.complete.vtable().addr(), 0x100);
            state.modifier_count = 1;
            state.enabled_modifiers = 1;
        });
        Self {
            game,
            node: system,
            draw_state,
            arrays,
            masters,
            particles: vec![],
            random: Rng::with_seed(seed),
        }
    }

    fn array<T: Copy + Default>() -> *mut T {
        TestGame::leak_array(&[T::default(); Self::MAX_PARTICLES])
    }

    /// Moves the material and the textures from the draw state to the list of the node, where a
    /// mesh that is never drawn has them.
    fn list_properties(game: &TestGame, mesh: &TestMesh) {
        let layout = &game.engine.node;
        let properties = mesh.properties.get();
        let mut first = null_mut();
        let texturing: *mut Property = properties.texturing.cast();
        for property in [properties.material.cast(), texturing] {
            let link = new_object(0, 0x18);
            layout.property.set(link, property);
            layout.next_property.set(link, first);
            first = link;
        }
        layout.properties.set(mesh.node, first);
        mesh.draw_state.edit(|state| state.properties = null_mut());
    }

    fn copy_master(&self, master: &ParticleTree) -> ParticleTree {
        let mesh = self.game.copy_mesh(&master.mesh, self.draw_state.get());
        let mut root = mesh.node;
        if master.root != master.mesh.node {
            root = self.game.node("NiNode");
            self.game.attach(root, mesh.node);
        }
        self.game.set_hidden(root, false);
        ParticleTree {
            root,
            mesh,
            ..*master
        }
    }

    /// Lets some particles die, starts new ones and moves all, as the engine does when it completes a
    /// simulation.
    pub fn complete_simulation(&mut self, is_changing: bool) {
        let game = self.game;
        if is_changing || self.particles.is_empty() {
            self.replace_particles();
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
        let old_roots = game.child_slots(tree_parent);
        for slot in 0..Self::MAX_PARTICLES {
            let root = self.particles.get(slot).map_or(null_mut(), |it| it.root);
            if old_roots.get(slot).copied().unwrap_or_default() != root {
                game.set_child(tree_parent, slot, root);
            }
        }
        (0..self.particles.len()).for_each(|index| self.move_particle(index));
        self.arrays.count = self.particles.len() as u32;
        game.engine.particles.arrays.set(self.node, self.arrays);
    }

    fn replace_particles(&mut self) {
        let (survivors, dead): (Vec<_>, Vec<_>) = take(&mut self.particles)
            .into_iter()
            .partition(|_| self.random.u8(0..8) != 0);
        dead.iter().for_each(|particle| self.free(particle));
        self.particles = survivors;
        self.random.shuffle(&mut self.particles);
        while self.particles.len() < Self::MAX_PARTICLES && self.random.u8(0..4) != 0 {
            let master = self.masters[self.random.usize(0..2)];
            self.particles.push(self.copy_master(&master));
        }
    }

    fn free(&self, particle: &ParticleTree) {
        let properties = particle.mesh.properties.get();
        self.game.detach(self.arrays.tree_parent, particle.root);
        self.game.free(particle.root);
        TestGame::overwrite(properties.material);
        TestGame::overwrite(properties.texturing);
        TestGame::overwrite(particle.mesh.properties);
    }

    fn move_particle(&mut self, index: usize) {
        let (tree, arrays) = (&mut self.particles[index], &self.arrays);
        let mut random = || self.random.f32() * 2. - 1.;
        let position = Vec3::new(random(), random(), random()) * 20.;
        let axis = Vec3::new(random(), random(), 2.).normalize();
        let (size, scale, angle) = (random() + 1.5, random(), random() * 3.);
        let age = random() + 1.;
        let generation = self.random.u32(..) << 12 | tree.master_index as u32;
        let layout = &self.game.engine.node.local;
        let mut rotation = layout.get(self.masters[tree.master_index].root).rotation;
        tree.mesh.time = arrays.ages.wrapping_add(index);
        tree.mesh.time.set(age);
        (arrays.positions.wrapping_add(index)).set(position.to_array());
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

    pub fn delete(&self) {
        for master in &self.masters {
            self.game.free(master.root);
            self.game.delete_buffers(&master.mesh);
        }
        self.game.free(self.arrays.tree_parent);
    }
}
