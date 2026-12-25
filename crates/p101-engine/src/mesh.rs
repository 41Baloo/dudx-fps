use crate::{abi::mesh::MeshDrawState, abi::*, layout::*, symbols::*};

layout! {
    /// What a mesh has behind the fields that it shares with a [node](crate::NodeLayout).
    MeshLayout(code) {
        let [mesh, _screen_elements] = code.function(DRAW_IMMEDIATE).vtables(0x118)?;
        let vtable = mesh.with_method_count(Mesh::METHOD_COUNT)?;

        pub vtable: Global<Vtable<Mesh>> = vtable.address(),
        pub draw_state: FieldOffset<Mesh, MeshDrawState> = MeshDrawState::field_offset(),
        /// The bounding sphere in the mesh's own space, as `[x, y, z, radius]`.
        pub local_bound: FieldOffset<Mesh, [f32; 4]> = FieldOffset::new(0x108),
    }
}

signatures! {
    DRAW_IMMEDIATE = "
        48 89 5C 24 10 48 89 74 24 18 57 48 83 EC 20 48 8B FA C7 44 24 34 00 80 40 80";
}
