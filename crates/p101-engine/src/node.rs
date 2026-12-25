use crate::{abi::*, body::update_static, layout::*, symbols::*};

const DELETE_SLOT: u32 = 0x8;
const CLASS_OF_SLOT: u32 = 0x10;
const FIND_BY_NAME_SLOT: u32 = 0xa0;
const DETACH_CHILD_SLOT: u32 = 0x120;
const DETACH_CHILD_AT_SLOT: u32 = 0x128;

layout! {
    /// A node of the scene's tree. Meshes and cameras have its fields up to and including
    /// `collision`.
    NodeLayout(code) {
        let vtable = code.at(build_node::VTABLE).vtable()?.with_method_count(Node::METHOD_COUNT)?;
        let _ = vtable.function_at(DELETE_SLOT)?.skip(0, "48 85 C9 74 0B 48 8B 01")?;
        let find_by_name = vtable.function_at(FIND_BY_NAME_SLOT)?;
        let switch_detach = code.function(DETACH_FROM_SWITCH);
        let [switch, _] = switch_detach.vtables(DETACH_CHILD_SLOT)?;

        pub vtable: Global<Vtable<Node>> = vtable.address(),
        /// The node is deleted when this reaches zero.
        pub reference_count: FieldOffset<Node, u32> = FieldOffset::new(0x8),
        pub name: FieldOffset<Node, *mut Name> = FieldOffset::new(0x10),
        pub first_controller: FieldOffset<Node, *mut Controller> = FieldOffset::new(0x18),
        /// An array of `extra_count` pointers, sorted by the addresses of the names.
        pub extra_data: FieldOffset<Node, *mut *mut ExtraData> = FieldOffset::new(0x20),
        pub extra_count: FieldOffset<Node, u16> = FieldOffset::new(0x28),
        pub flags: FieldOffset<Node, u16> = FieldOffset::new(0x30),
        pub parent: FieldOffset<Node, *mut Node> = FieldOffset::new(0x38),
        /// The world-space bounding sphere of this subtree, as `[x, y, z, radius]`.
        pub world_bound: FieldOffset<Node, [f32; 4]> = FieldOffset::new(0x40),
        pub local: FieldOffset<Node, Transform> = FieldOffset::new(0x50),
        pub world: FieldOffset<Node, Transform> = FieldOffset::new(0x84),
        pub properties: FieldOffset<Node, *mut PropertyLink> = FieldOffset::new(0xc0),
        pub next_property: FieldOffset<PropertyLink, *mut PropertyLink> = FieldOffset::new(0x0),
        pub property: FieldOffset<PropertyLink, *mut Property> = FieldOffset::new(0x10),
        pub property_controller: FieldOffset<Property, *mut Controller> = FieldOffset::new(0x18),
        pub collision: FieldOffset<Node, *mut CollisionObject> = FieldOffset::new(0xd8),
        pub children: FieldOffset<Node, ChildArray> = FieldOffset::new(0xe8),
        /// How a billboard faces the camera, in the low three bits.
        pub billboard_mode: FieldOffset<Node, u16> = FieldOffset::new(0x128),

        pub delete: MethodSlot<Node, SimpleMethod<Node>> = MethodSlot::new(DELETE_SLOT),
        pub class_of: MethodSlot<Node, ClassOf> = MethodSlot::new(CLASS_OF_SLOT),
        /// Runs the controllers of this node, of its properties and of all nodes below it.
        pub update_controllers: Method<Node, UpdateControllers> =
            vtable.method(0x90, "48 89 5C 24 08 57 48 83 EC 30 48 8B 99")?,
        /// Computes the bounds of this node and all below it, each in the node's own space. Only
        /// an update of selected nodes reads them.
        pub update_model_bound: Method<Node, SimpleMethod<Node>> =
            vtable.method(0x98, "48 89 5C 24 10 57 48 81 EC 80")?,
        /// Searches the subtree.
        pub find_by_name: Method<Node, FindByName> =
            vtable.method(FIND_BY_NAME_SLOT, "48 89 5C 24 08 48 89 74 24 10 57")?,
        /// Compares only the object's own name. This is the search of objects without children.
        pub find_self: Function<FindByName> = find_by_name
            .skip(0x2c, "E8 ?? ?? ?? ?? 48 85 C0 75 ?? 0F B7 8F F2 00 00 00")?
            .call_target()?
            .address(),
        /// Lists objects of a given class in this subtree.
        pub collect: Method<Node, CollectByClass> =
            vtable.method(0xa8, "48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 57")?,
        /// Collects the effects of all nodes above, such as lights, and passes them to
        /// [`Self::update_effects_down`].
        pub update_effects: Function<SimpleMethod<Node>> =
            code.at(update_static::UPDATE_EFFECTS).call_target()?.address(),
        /// Gives the node and all below it these effects and their own.
        pub update_effects_down: Method<Node, UpdateEffectsDown> =
            vtable.method(0xf0, "48 89 5C 24 10 48 89 74 24 18 57")?,
        /// Rebuilds the flags that lead an update of selected nodes through the subtree, such as
        /// [`Node::SELECTIVE_UPDATE`].
        pub update_flags: Method<Node, UpdateFlags> =
            vtable.method(0xb0, "48 89 5C 24 10 55 56 57")?,
        /// Updates the whole subtree. This is the walk through the scene.
        pub update: Method<Node, UpdateNode> =
            vtable.method(0xc0, "48 89 5C 24 10 48 89 6C 24 18 57 48 83 EC 30")?,
        /// Computes the world bound of the node, then that of every node above it.
        pub update_ancestor_bounds: Method<Node, SimpleMethod<Node>> =
            vtable.method(0x140, "40 53 48 83 EC 20 48 8B 01")?,

        pub attach_child: Method<Node, AttachChild, 10> =
            vtable.shared_method(0x118, "48 85 D2 0F 84")?,
        pub set_child_at: Method<Node, SetChildAt, 10> =
            vtable.shared_method(0x130, "48 89 5C 24 10 48 89 6C 24 18 56 57 41 57")?,
        pub detach_child: Method<Node, DetachChild, 8> = vtable
            .shared_method(DETACH_CHILD_SLOT, "48 89 5C 24 10 48 89 6C 24 18 56 57 41 54")?,
        pub detach_child_at: Method<Node, DetachChildAt, 8> =
            vtable.shared_method(DETACH_CHILD_AT_SLOT, "40 57 48 83 EC 20")?,
        /// As [`Self::detach_child`], for switch nodes, which show only one of their children.
        pub switch_detach: Method<Node, DetachChild, 2> = switch_detach.method(DETACH_CHILD_SLOT)?,
        pub switch_detach_at: Method<Node, DetachChildAt, 2> =
            switch.shared_method(DETACH_CHILD_AT_SLOT, "48 89 5C 24 08 57 48 83 EC 20")?,
        pub reserve_children: Method<Node, ReserveChildren, 10> =
            vtable.shared_method(0x138, "48 83 EC 28 0F B7 81")?,

        /// The class of all nodes that can have children. The first instruction of [`Self::class_of`]
        /// loads it.
        pub class: Global<Rtti> =
            vtable.function_at(CLASS_OF_SLOT)?.skip(0, "48 8D 05 ?? ?? ?? ?? C3")?.global()?,
        /// The name of the extra data that keeps a node and all below it out of searches by name.
        pub unsearchable_name: Global<*mut Name> =
            find_by_name.skip(0x15, "48 8D 15 ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 85 C0 75")?.global()?,
    }
}

layout! {
    /// Named data on a node. Its class decides which kind of value it holds. All values lie at the
    /// same place, behind what the classes have in common.
    ExtraDataLayout(_code) {
        pub name: FieldOffset<ExtraData, *mut Name> = FieldOffset::new(0x10),
        pub text: FieldOffset<ExtraData, *mut Name> = FieldOffset::new(0x18),
        pub float: FieldOffset<ExtraData, f32> = FieldOffset::new(0x18),
        pub integer: FieldOffset<ExtraData, u32> = FieldOffset::new(0x18),
    }
}

layout! {
    /// A controller changes one thing about a node in every update, such as its place or its color.
    /// The controllers of a node form a list.
    ControllerLayout(code) {
        let [transform] = code.function(MOVE_NODE).vtables(0xa0)?;
        let [visibility] = code.function(SHOW_NODE).vtables(0x140)?;

        pub flags: FieldOffset<Controller, u16> = FieldOffset::new(0x10),
        pub target: FieldOffset<Controller, *mut Node> = FieldOffset::new(0x38),
        pub next: FieldOffset<Controller, *mut Controller> = FieldOffset::new(0x40),
        pub transform_vtable: Global<Vtable<Controller>> = transform.address(),
        pub visibility_vtable: Global<Vtable<Controller>> = visibility.address(),
    }
}

signatures! {
    BUILD_NODE = "
        48 8B F1 E8 ?? ?? ?? ?? 48 8D 9E E0 00 00 00 33 ED"
        VTABLE: "48 8D 05 ?? ?? ?? ?? 8B D7 48 89 06 48 8B CB";
    MOVE_NODE = "
        40 53 48 81 EC A0 00 00 00 48 8B D9 0F B7 49 10 0F B6 C1 C0 E8 05 A8 01 0F 85";
    SHOW_NODE = "
        48 8B 51 38 41 B9 FE FF 00 00 0F B7 4A 30 0F B7 C1 66 83 C9 01 66 41 23 C1 45 84 C0 66 0F 45
        C8 B0 01 66 89 4A 30";
    DETACH_FROM_SWITCH = "
        48 89 5C 24 08 57 48 83 EC 20 48 8B DA 48 8B F9 E8 ?? ?? ?? ?? 8B 8F ?? ?? ?? ??
        83 F9 FF 7E 23 0F B7 87 F2 00 00 00 3B C8 7D 0E 48 8B 87 E8 00 00 00
        48 83 3C C8 00 75 0A C7 87 ?? ?? ?? ?? FF FF FF FF 48 8B C3 48 8B 5C 24 30
        48 83 C4 20 5F C3 CC CC CC CC CC CC CC CC CC CC CC CC CC CC CC 48 89 5C 24 08 57
        48 83 EC 20";
}
