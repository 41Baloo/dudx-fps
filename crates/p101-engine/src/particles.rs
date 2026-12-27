use crate::{abi::mesh::ParticleArrays, abi::*, layout::*, symbols::*};

const UPDATE_SLOT: u32 = 0x160;

layout! {
    /// A mesh with more fields. A mesh particle system has a node tree for each particle, a quad
    /// system draws a quad for each.
    ParticleLayout(code) {
        let [vtable] = code.function(UPDATE_TREES).vtables(UPDATE_SLOT)?;
        let [quad_generator] = code.function(MAKE_QUADS).vtables(0xc0)?;

        pub arrays: FieldOffset<Node, ParticleArrays> = ParticleArrays::field_offset(),
        /// Undrawn templates for the particle trees.
        pub masters: FieldOffset<Node, ChildArray> = FieldOffset::new(0x2d0),
        pub last_update_time: FieldOffset<Node, f32> = FieldOffset::new(0x1d0),
        /// The objects that create the particles. Like forces and colliders, they point to nodes
        /// without owning them.
        pub emitters: FieldOffset<Node, DenseArray<ParticleInput>> = FieldOffset::new(0x1a8),
        pub simulator: FieldOffset<Node, *mut Simulator> = FieldOffset::new(0x198),
        pub steps: FieldOffset<Simulator, DenseArray<SimulatorStep>> = FieldOffset::new(0x30),
        /// The forces or the colliders of a step. Other kinds of steps have no such list.
        pub influences: FieldOffset<SimulatorStep, DenseArray<ParticleInput>> =
            FieldOffset::new(0x50),
        /// Makes the tree of a new particle, with the lights of its system.
        pub make_tree: Method<Node, MakeParticleTree> =
            vtable.method(0x150, "89 54 24 10 53 48 83 EC 50 48 89 6C 24 70")?,
        pub update_trees: Method<Node, UpdateNode> =
            code.function(UPDATE_TREES).method(UPDATE_SLOT)?,
        /// [`Self::update_trees`] begins with it.
        pub store_time: Function<UpdateNode> =
            code.at(update_trees::STORE_TIME).call_target()?.address(),
        /// Collects the system and those of its trees that the camera can see. One cull of the
        /// scene can call it more than once.
        pub cull: Method<Node, CullNode> =
            vtable.method(0x108, "48 89 5C 24 08 57 48 83 EC 20 48 8B FA")?,
        /// Waits for the simulation, removes dead particles and adds new ones.
        pub complete: Method<Simulator, CompleteSimulation> =
            code.function(COMPLETE_SIMULATION).method(0xc8)?,
        /// Joins the bounds of the particles' trees into that of the node above them. The engine
        /// calls it after [`Self::complete`].
        pub update_bound: Method<BoundUpdater, UpdateParticleBound> =
            code.function(UPDATE_BOUND).method(0x90)?,
        /// The modifier that turns every particle of a quad system into a quad facing the camera.
        pub quad_generator_vtable: Global<Vtable<MeshModifier>> = quad_generator.address(),
    }
}

signatures! {
    UPDATE_TREES = "
        40 53 41 56 48 81 EC 88 00 00 00 48 8B 05 ?? ?? ?? ?? 48 33 C4 48 89 44 24 58 4C 8B F2
        48 8B D9"
        STORE_TIME: "E8 ?? ?? ?? ?? 8B 83 D8 01 00 00";
    COMPLETE_SIMULATION = "
        48 89 6C 24 18 48 89 74 24 20 57 41 54 41 57 48 83 EC 20 45 33 E4 40 32 ED";
    UPDATE_BOUND = "48 89 5C 24 20 55 56 41 54 41 55 41 57 48 8B EC 48 81 EC 80 00 00 00";
    MAKE_QUADS = "4C 89 4C 24 20 4C 89 44 24 18 55 53 56 41 56 48 8D 6C 24 C1 48 81 EC D8 00 00 00";
}
