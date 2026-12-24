use super::{PipelineState, extras::Extras};
use crate::{
    extract::{
        fallback::MeshFallback,
        meshes::{inputs::InputPointers, shaders::ShaderCache, watched_reader::WatchedReader},
        scene::{ParticleMesh, SceneTracker, SceneTree},
    },
    stream::SortKey,
};
use arrayvec::ArrayVec;
use p101_engine::abi::{
    Node, Property, Vtable,
    mesh::{MeshDrawState, PropertyState, Shader},
};
use p101_hooks::GameMemory;
use thunderdome::Index;

impl PipelineState {
    /// Reads the pipeline state of a mesh in a master, the tree that a particle system repeats for each
    /// particle. The engine never draws a master, so the shader and the lights come from a particle that it
    /// has drawn. Fails if the particles may differ.
    ///
    /// Particles come and go, so only the master and the system are watched.
    pub fn read_master_mesh(
        reader: &mut WatchedReader<'_>,
        shaders: &mut ShaderCache,
        scene: &mut SceneTracker,
        mesh: Index,
        game_mesh: *mut Node,
    ) -> Result<Self, MeshFallback> {
        let game = reader.game;
        let (particle, particle_state, shader) = Self::find_drawn_particle(reader, scene, mesh)?;
        let system = scene.tree.check_place(game, particle.system)?;
        let system_state = reader.read(reader.draw_state_address(system))?;
        if particle_state.modifier_count != 0 || particle_state.effects != system_state.effects {
            return Err(MeshFallback::VariesPerParticle);
        }
        let system_properties = reader.read(system_state.properties)?;
        let particle_properties = game.read(particle_state.properties)?;
        let shared_properties = MasterProperties::read(reader, &scene.tree, mesh)?.find_shared(
            game,
            &particle_properties,
            &system_properties,
        )?;
        let pointers = InputPointers {
            path: None,
            effects: particle_state.effects,
            ..InputPointers::default()
        };
        let extras = &mut Extras::new(game_mesh);
        let properties = &shared_properties;
        let mut state =
            Self::read_with_properties(reader, shaders, extras, shader, properties, pointers)?;
        if state.input_pointers.has_controller {
            return Err(MeshFallback::VariesPerParticle);
        }
        if state.is_blended() {
            let shares_material = shared_properties.material == system_properties.material;
            state.render_state.sort_key = Some(reader.unwatched(|reader| {
                SortKey::from_particle(reader, particle.game_node, &state, shares_material)
            })?);
        }
        Ok(state)
    }

    /// Returns a particle's copy of the mesh for which the engine has picked a shader, with its draw state
    /// and that shader. Fails with `NoActiveShader` if none of the first copies has one.
    fn find_drawn_particle(
        reader: &mut WatchedReader<'_>,
        scene: &SceneTracker,
        mesh: Index,
    ) -> Result<(ParticleMesh, MeshDrawState, *mut Shader), MeshFallback> {
        const MAX_TRIED: usize = 64;
        let copies = scene.particles.meshes().iter();
        for particle in copies.filter(|copy| copy.original == mesh).take(MAX_TRIED) {
            let draw_state = reader.draw_state_address(particle.game_node);
            let draw_state = reader.game.read(draw_state)?;
            match reader.unwatched(|reader| Self::read_active_shader(reader, &draw_state)) {
                Err(MeshFallback::NoActiveShader | MeshFallback::ShaderChangesPerDraw) => {}
                shader => return Ok((*particle, draw_state, shader?)),
            }
        }
        Err(MeshFallback::NoActiveShader)
    }
}

/// The properties of a master's mesh and of the nodes above it up to the master, each with its class. The
/// nearest comes first.
struct MasterProperties(ArrayVec<(*mut Vtable<Property>, *mut Property), { Self::MAX }>);

impl MasterProperties {
    const MAX: usize = 32;

    fn read(
        reader: &mut WatchedReader<'_>,
        tree: &SceneTree,
        mesh: Index,
    ) -> Result<Self, MeshFallback> {
        let layout = &reader.engine().node;
        let mut properties = ArrayVec::new();
        for game_node in tree.nodes_up_to_master(mesh) {
            let mut link = reader.read_field(&layout.properties, game_node)?;
            while !link.is_null() {
                let property = reader.read_field(&layout.property, link)?;
                let pushed = properties.try_push((reader.game.read_vtable(property)?, property));
                pushed.map_err(|_| MeshFallback::TooManyProperties)?;
                link = reader.read_field(&layout.next_property, link)?;
            }
        }
        Ok(Self(properties))
    }

    /// Returns the properties that all particles share: the master's of each class, or else the
    /// system's. Fails if this particle has one of its own.
    fn find_shared(
        &self,
        game: GameMemory<'_>,
        particle: &PropertyState,
        system: &PropertyState,
    ) -> Result<PropertyState, MeshFallback> {
        let mut shared = *particle;
        shared.alpha = self.find(game, shared.alpha, system.alpha)?;
        shared.depth = self.find(game, shared.depth, system.depth)?;
        shared.fog = self.find(game, shared.fog, system.fog)?;
        shared.material = self.find(game, shared.material, system.material)?;
        shared.shade = self.find(game, shared.shade, system.shade)?;
        shared.stencil = self.find(game, shared.stencil, system.stencil)?;
        shared.texturing = self.find(game, shared.texturing, system.texturing)?;
        shared.wireframe = self.find(game, shared.wireframe, system.wireframe)?;
        Ok(shared)
    }

    fn find<T>(
        &self,
        game: GameMemory<'_>,
        particle: *mut T,
        system: *mut T,
    ) -> Result<*mut T, MeshFallback> {
        let vtable = game.read_vtable(particle.cast())?;
        if let Some((_, from_master)) = self.0.iter().find(|(other, _)| *other == vtable) {
            Ok(from_master.cast())
        } else if particle == system {
            Ok(system)
        } else {
            Err(MeshFallback::VariesPerParticle)
        }
    }
}
