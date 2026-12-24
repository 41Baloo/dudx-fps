use crate::cut::CutError;
use hashbrown::HashSet;
use p101_engine::abi::{
    DenseArray, Node, ParticleInput, Vtable,
    mesh::{MeshDrawState, SkinningModifier},
};
use p101_hooks::{Class, ClassCache, Game};

/// The kinds of the engine's objects that the scan follows.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum ObjectKind {
    Node,
    Mesh,
    /// The modifier that moves a mesh with bones.
    Skin,
    ParticleSystem,
    /// A step of a particle system in which forces or colliders move the particles.
    InfluenceStep,
}

impl ObjectKind {
    /// Returns the kind of a class, or `None` if the scan does not follow its objects.
    fn from_class(class: Class<'_>) -> Result<Option<Self>, CutError> {
        for class in class.with_bases() {
            let kind = match class?.name()?.as_bytes() {
                b"NiNode" => Self::Node,
                b"NiMesh" => Self::Mesh,
                b"NiSkinningMeshModifier" => Self::Skin,
                b"NiPSParticleSystem" => Self::ParticleSystem,
                b"NiPSSimulatorForcesStep" | b"NiPSSimulatorCollidersStep" => Self::InfluenceStep,
                _ => continue,
            };
            return Ok(Some(kind));
        }
        Ok(None)
    }
}

/// The nodes of a figure whose transforms its skins and particle systems read. It holds other
/// addresses too, because we do not know which words of a particle input point to nodes.
#[derive(Default)]
pub(super) struct UsedNodes {
    nodes: HashSet<*mut Node>,
    kinds: ClassCache<Option<ObjectKind>>,
    pointers: Vec<*mut Node>,
}

impl UsedNodes {
    /// Bones of a mesh, or emitters, steps or influences of a particle system.
    const MAX_INPUTS: usize = 4096;

    pub fn clear(&mut self) {
        self.nodes.clear();
    }

    pub fn contains(&self, node: *mut Node) -> bool {
        self.nodes.contains(&node)
    }

    /// Returns the kind of an object with this vtable, or `None` if the scan does not follow it.
    pub fn kind_of<T>(
        &mut self,
        game: Game<'_>,
        vtable: *mut Vtable<T>,
    ) -> Result<Option<ObjectKind>, CutError> {
        self.kinds
            .get_or_classify(**game, vtable, ObjectKind::from_class)
    }

    /// Marks the bones of a mesh's skin as used, and the parent of its root bone.
    pub fn mark_skin_bones(&mut self, game: Game<'_>, mesh: *mut Node) -> Result<(), CutError> {
        let layout = &game.engine().mesh;
        let draw_state: MeshDrawState = game.read_field(&layout.draw_state, mesh.cast())?;
        let modifiers = draw_state.modifiers.get(..draw_state.modifier_count.into());
        for &modifier in modifiers.ok_or(CutError::InvalidLength)? {
            if self.kind_of(game, game.read_vtable(modifier)?)? == Some(ObjectKind::Skin) {
                let skin: SkinningModifier = game.read(modifier.cast())?;
                let count = skin.bone_count as usize;
                if count > Self::MAX_INPUTS {
                    return Err(CutError::TooManyBones);
                }
                self.pointers.clear();
                game.read_to_vec(skin.bones, count, &mut self.pointers)?;
                self.nodes.insert(skin.root_parent);
                self.nodes.extend(&self.pointers);
            }
        }
        Ok(())
    }

    /// Marks nodes whose transforms a particle system reads.
    pub fn mark_particle_inputs(
        &mut self,
        game: Game<'_>,
        system: *mut Node,
    ) -> Result<(), CutError> {
        let layout = &game.engine().particles;
        self.mark_pointers_of(game, game.read_field(&layout.emitters, system)?)?;
        let simulator = game.read_field(&layout.simulator, system)?;
        if simulator.is_null() {
            return Ok(());
        }
        for step in Self::read_array(game, game.read_field(&layout.steps, simulator)?)? {
            if self.kind_of(game, game.read_vtable(step)?)? == Some(ObjectKind::InfluenceStep) {
                self.mark_pointers_of(game, game.read_field(&layout.influences, step)?)?;
            }
        }
        Ok(())
    }

    /// Marks as used everything that these objects could point to.
    fn mark_pointers_of(
        &mut self,
        game: Game<'_>,
        inputs: DenseArray<ParticleInput>,
    ) -> Result<(), CutError> {
        const MAX_POINTERS: usize = ParticleInput::MAX_SIZE / size_of::<*mut Node>();
        self.pointers.clear();
        for input in Self::read_array(game, inputs)? {
            game.read_to_vec(input.cast(), MAX_POINTERS, &mut self.pointers)?;
        }
        self.nodes.extend(&self.pointers);
        Ok(())
    }

    fn read_array<T: 'static>(
        game: Game<'_>,
        array: DenseArray<T>,
    ) -> Result<Vec<*mut T>, CutError> {
        if array.len > array.capacity {
            return Err(CutError::InvalidLength);
        }
        if array.len as usize > Self::MAX_INPUTS {
            return Err(CutError::TooManyParticleInputs);
        }
        let mut items = Vec::new();
        game.read_to_vec(array.items, array.len as usize, &mut items)?;
        Ok(items)
    }
}
