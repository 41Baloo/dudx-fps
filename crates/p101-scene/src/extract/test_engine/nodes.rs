use super::{FieldAccess, StructAccess, TestGame};
use glam::{Mat3, Mat4, Quat, Vec3};
use p101_engine::{
    Global,
    abi::{ChildArray, Controller, Node, Transform, Vtable},
};
use p101_hooks::VtableCopy;
use std::iter::once;

impl TestGame {
    /// Enough for a node of any class.
    pub const NODE_BYTES: usize = 0x300;
    const HIDDEN: u16 = 1;
    /// The flags of a shown node that counts in the bounds of a skin.
    pub const SHOWN_FLAGS: u16 = 0b1110;
    /// The flags of a controller that moves its node by itself.
    const RUNNING: u16 = 1 << 2 | 1 << 3;
    pub const PARTICLE_SYSTEM: &str = "NiPSMeshParticleSystem";
    /// The only billboard mode that [`Self::walk`] can compute, set for every new billboard.
    pub const RIGID_SCREEN_ALIGNED: u16 = 2;
    pub const UNKNOWN_BILLBOARD_MODE: u16 = 5;
    /// A bounding sphere that every view sees.
    pub const EVERYWHERE: [f32; 4] = [0., 0., 0., 1e9];
    /// A bounding sphere behind the camera of a new game.
    pub const BEHIND: [f32; 4] = [-500., 0., 0., 1.];

    /// Makes a node outside the scene. A `NiMesh` made here has nothing to draw.
    pub fn node(&self, class: &str) -> *mut Node {
        let node = Self::allocate(0, Self::NODE_BYTES);
        self.init_node(node, class);
        node
    }

    pub fn add_node(&self, parent: *mut Node, class: &str) -> *mut Node {
        let node = self.node(class);
        self.attach(parent, node);
        node
    }

    pub fn add_nodes(&self, parent: *mut Node, class: &str, count: usize) -> Vec<*mut Node> {
        let nodes = (0..count).map(|_| self.add_node(parent, class));
        nodes.collect()
    }

    /// Adds a node with the name of a figure's root, which no object has as its figure.
    pub fn add_figure_root(&self, parent: *mut Node) -> *mut Node {
        let node = self.add_node(parent, "NiNode");
        self.engine.node.name.set(node, self.intern("BodyNode"));
        node
    }

    /// Turns this memory into a new node, without parent and children.
    pub fn init_node(&self, node: *mut Node, class: &str) {
        node.cast::<[u8; Self::NODE_BYTES]>().set([0; _]);
        node.cast::<usize>().set(Self::vtable(class));
        self.engine.node.flags.set(node, Self::SHOWN_FLAGS);
        self.move_node(node, Vec3::ZERO);
        self.engine.node.world_bound.set(node, Self::EVERYWHERE);
        if class == "NiBillboardNode" {
            let mode = &self.engine.node.billboard_mode;
            mode.set(node, Self::RIGID_SCREEN_ALIGNED);
        }
        if self.has_child_list(node) {
            (self.engine.node.children).set(node, Self::new_children(&[]));
        }
    }

    /// Makes an array of these children. A null child is an empty slot.
    pub fn new_children(children: &[*mut Node]) -> ChildArray {
        let len = children.len().try_into().unwrap();
        let empty = children.iter().filter(|child| child.is_null()).count();
        ChildArray {
            items: children.to_vec().leak().as_mut_ptr(),
            capacity: len,
            len,
            non_null_count: len - empty as u16,
            grow_by: 1,
        }
    }

    /// Overwrites the subtree as if other objects had got its memory.
    pub fn free(&self, root: *mut Node) {
        for node in self.subtree(root) {
            Self::overwrite(node.cast::<[u8; Self::NODE_BYTES]>());
        }
    }

    /// Moves the node, and turns and scales it by its new position.
    pub fn move_node(&self, node: *mut Node, position: Vec3) {
        let rotation = Mat3::from_quat(Quat::from_scaled_axis(position / 7.)).transpose();
        let local = Transform {
            rotation: rotation.to_cols_array(),
            translation: position.to_array(),
            scale: 1. + position.x.sin() / 4.,
        };
        self.engine.node.local.set(node, local);
    }

    pub fn matrix(transform: &Transform) -> Mat4 {
        let rotation = Mat3::from_cols_array(&transform.rotation).transpose();
        Mat4::from_mat3_translation(rotation * transform.scale, transform.translation.into())
    }

    pub fn local_matrix(&self, node: *mut Node) -> Mat4 {
        Self::matrix(&self.engine.node.local.get(node))
    }

    pub fn move_camera(&self, position: Vec3) {
        let (camera, layout) = (self.camera.get().cast(), &self.engine.node);
        self.move_node(camera, position);
        layout.world.set(camera, layout.local.get(camera));
    }

    pub fn has_child_list(&self, node: *mut Node) -> bool {
        let vtable = node.cast::<*mut Vtable<Node>>().get();
        let mut parents = self.engine.node.attach_child.vtables.iter();
        parents.any(|parent| parent.address() == VtableCopy::class_vtable(vtable))
    }

    pub fn is_hidden(&self, node: *mut Node) -> bool {
        self.engine.node.flags.get(node) & Self::HIDDEN != 0
    }

    pub fn set_hidden(&self, node: *mut Node, is_hidden: bool) {
        let flags = &self.engine.node.flags;
        let hidden = if is_hidden { Self::HIDDEN } else { 0 };
        flags.set(node, flags.get(node) & !Self::HIDDEN | hidden);
    }

    pub fn set_transform_controller(&self, node: *mut Node) {
        self.set_controller(node, &self.engine.controller.transform_vtable);
    }

    /// Gives the node an unknown controller and then one of this class, in place of those that it has.
    pub fn set_controller(&self, node: *mut Node, class: &Global<Vtable<Controller>>) {
        let layout = &self.engine.controller;
        let controller = Self::allocate(class.address().addr(), 0x100);
        layout.flags.set(controller, Self::RUNNING);
        let other = Self::allocate(0, 0x100);
        layout.next.set(other, controller);
        self.engine.node.first_controller.set(node, other);
    }

    pub fn children_of(&self, node: *mut Node) -> Vec<*mut Node> {
        if !self.has_child_list(node) {
            return vec![];
        }
        let slots = 0..Self::child_array(node).len;
        let children = slots.map(|slot| Self::child(node, slot));
        children.filter(|child| !child.is_null()).collect()
    }

    pub fn subtree(&self, root: *mut Node) -> Vec<*mut Node> {
        let children = self.children_of(root).into_iter();
        let below = children.flat_map(|child| self.subtree(child));
        once(root).chain(below).collect()
    }
}
