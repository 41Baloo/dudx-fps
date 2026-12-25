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
        pub add_sequence_name: Method<SequenceNames, AddSequenceName> = code
            .function(BUILD_MANAGER)
            .skip(0x91, "48 8D 05 ?? ?? ?? ?? 49 89 46 60 48 8D 0D")?
            .vtable()?
            .method(0x18, "48 83 C1 18 E9")?,
    }
}

layout! {
    /// The table in which the engine finds the nodes of a figure by name. It keeps those that it has
    /// found.
    ObjectPaletteLayout(code) {
        let [vtable] = code.function(FIND).vtables(FIND_SLOT)?;

        pub find: Method<ObjectPalette, FindObject> = code.function(FIND).method(FIND_SLOT)?,
        pub insert: Method<ObjectPalette, InsertObject> =
            vtable.method(0x98, "48 89 5C 24 10 48 89 74 24 18")?,
        pub clear: Method<ObjectPalette, SimpleMethod<ObjectPalette>> =
            vtable.method(0xa0, "48 83 C1 10 E9")?,
        pub delete: Method<ObjectPalette, DeletePalette> =
            vtable.method(0x0, "48 89 5C 24 08 57 48 83 EC 20 48 8D 05")?,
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
    FIND = "
        48 89 74 24 18 57 48 83 EC 20 44 0F B6 02 33 C0 48 8B FA 48 8B F1 4C 8B CA 45 84 C0 74 19 66
        90 6B C0 21 4D 8D 49 01 45 0F BE C0 41 03 C0 45 0F B6 01 45 84 C0 75 E9 33 D2 F7 71 18 48 8B
        41 20 4C 8B 0C D0 4D 85 C9 74 3A 0F 1F 80 00 00 00 00 4D 8B 41 08 48 8B C7 4C 2B C7 66 0F 1F
        44 00 00 0F B6 10 42 0F B6 0C 00 2B D1 75 07 48 FF C0 85 C9 75 ED 85 D2 0F 84 ?? ?? ?? ?? 4D
        8B 09 4D 85 C9 75 CD 48 83 7E 38 00 0F 84 ?? ?? ?? ?? 48 8B CF 48 89 5C 24 38 E8 ?? ?? ?? ??
        48 8B 4E 38 48 8D 54 24 30 48 89 44 24 30 48 8B 01 FF 90 A0 00 00 00 48 8B 4C 24 30 48 8B D8
        48 3B 0D ?? ?? ?? ?? 74 27 44 0F B7 41 FE BA FF FF FF FF F0 0F C1 51 F8 FF CA 83 FA 01 75 11
        48 8B 0D ?? ?? ?? ?? 48 8D 54 24 30 E8 ?? ?? ?? ?? 48 85 DB 74 12 48 8B 06 4C 8B C3 48 8B D7
        48 8B CE FF 90 98 00 00 00 48 8B C3 48 8B 5C 24 38 48 8B 74 24 40 48 83 C4 20 5F C3 49 8B 41
        10 48 8B 74 24 40";
}
