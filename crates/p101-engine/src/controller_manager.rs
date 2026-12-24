use crate::{abi::*, layout::*, symbols::*};

const FIND_SLOT: u32 = 0x90;

layout! {
    /// The controller that plays the animations of a figure. It finds the nodes that they move by
    /// name, through its palette.
    ControllerManagerLayout(code) {
        pub vtable: Global<Vtable<Controller>> =
            code.at(build_manager::VTABLE).vtable()?.address(),
        pub palette: FieldOffset<Controller, *mut ObjectPalette> = FieldOffset::new(0xa8),
        /// The names of all that the animations of the figure move, in [`Self::target_ids`].
        pub binding: FieldOffset<Controller, *mut PoseBinding> = FieldOffset::new(0xb0),
        /// What was found for these names, in [`Self::targets`].
        pub handler: FieldOffset<Controller, *mut PoseHandler> = FieldOffset::new(0xc0),
        pub target_count: FieldOffset<PoseHandler, u32> = FieldOffset::new(0xa0),
        pub targets: FieldOffset<PoseHandler, *mut AnimationTarget> = FieldOffset::new(0xa8),
        /// Differs from [`Self::target_count`] only while the engine binds an animation.
        pub expected_target_count: FieldOffset<PoseBinding, u16> = FieldOffset::new(0x1a),
        pub target_ids: FieldOffset<PoseBinding, *mut TargetId> = FieldOffset::new(0x28),
        pub target_id_count: FieldOffset<PoseBinding, u16> = FieldOffset::new(0x30),
        /// Adds the name of a sequence, before the controller binds the sequence.
        pub add_sequence_name: Method<SequenceNames, AddSequenceName> =
            code.function(BUILD_MANAGER).skip(0x91).vtable()?.method(0x18)?,
    }
}

layout! {
    /// The table in which the engine finds the nodes of a figure by name. It keeps those that it has
    /// found.
    ObjectPaletteLayout(code) {
        let [vtable] = code.function(FIND).vtables(FIND_SLOT)?;

        pub find: Method<ObjectPalette, FindObject> = vtable.method(FIND_SLOT)?,
        pub insert: Method<ObjectPalette, InsertObject> = vtable.method(0x98)?,
        pub clear: Method<ObjectPalette, SimpleMethod<ObjectPalette>> = vtable.method(0xa0)?,
        pub delete: Method<ObjectPalette, DeletePalette> = vtable.method(0x0)?,
        pub bucket_count: FieldOffset<ObjectPalette, u32> = FieldOffset::new(0x18),
        pub buckets: FieldOffset<ObjectPalette, *mut *mut PaletteEntry> = FieldOffset::new(0x20),
        pub search_root: FieldOffset<ObjectPalette, *mut Node> = FieldOffset::new(0x38),
    }
}

signatures! {
    BUILD_MANAGER = "
        48 89 5C 24 ?? 48 89 6C 24 ?? 48 89 74 24 ?? 57 41 56 41 57 48 83 EC 30 49 8B D9 41 0F B6 F8
        48 8B F2 4C 8B F1 E8 ?? ?? ?? ?? 45 33 FF"
        VTABLE: "48 8D 05 ?? ?? ?? ?? 49 89 06";
    FIND = "48 89 74 24 18 57 48 83 EC 20 44 0F B6 02 33 C0 48 8B FA 48 8B F1 4C 8B CA 45 84 C0";
}
