use super::{FieldAccess, StructAccess, TestGame};
use glam::{Mat3, Mat4, Vec3};
use indexmap::IndexMap;
use p101_engine::abi::Node;

/// What a node has to be in the mirror.
#[derive(Clone, Copy)]
pub struct SceneNode {
    pub world: Mat4,
    pub is_shown: bool,
    /// `false` for a node that only the game can draw, and for all below it.
    pub is_supported: bool,
    /// The outermost billboard or sort-adjusting node from the root to this one.
    pub group: Option<*mut Node>,
}

/// Nodes by address in scene order, each before its children.
pub type SceneNodes = IndexMap<*mut Node, SceneNode>;

impl TestGame {
    /// Returns every node of the sky and of the world, hidden ones too.
    pub fn walk(&self) -> SceneNodes {
        let mut nodes = SceneNodes::new();
        for root in self.sky.get().into_iter().chain([self.root.get()]) {
            let outside = SceneNode {
                world: Mat4::IDENTITY,
                is_shown: true,
                is_supported: true,
                group: None,
            };
            self.walk_subtree(root, outside, &mut nodes);
        }
        nodes
    }

    /// Adds the node and all below it to `nodes`. `parent` is what the walk has found for the node above.
    pub fn walk_subtree(&self, node: *mut Node, parent: SceneNode, nodes: &mut SceneNodes) {
        let is_class = |class| node.cast::<usize>().get() == Self::vtable(class);
        let mut found = SceneNode {
            world: parent.world * self.local_matrix(node),
            is_shown: parent.is_shown && !self.is_hidden(node),
            ..parent
        };
        if is_class("NiLODNode") {
            found.is_supported = false;
        } else if is_class(Self::PARTICLE_SYSTEM) {
            found.is_supported &= parent.group.is_none();
        } else if is_class("NiBillboardNode") {
            let mode = self.engine.node.billboard_mode.get(node) & 7;
            found.is_supported &= mode == Self::RIGID_SCREEN_ALIGNED;
            found.world = self.turn_to_camera(found.world);
            found.group.get_or_insert(node);
        } else if is_class("NiSortAdjustNode") {
            found.group.get_or_insert(node);
        }
        nodes.insert(node, found);
        for child in self.children_of(node) {
            self.walk_subtree(child, found, nodes);
        }
    }

    /// Aligns a billboard with the screen.
    fn turn_to_camera(&self, world: Mat4) -> Mat4 {
        let camera = self.local_matrix(self.camera.get().cast());
        let axes = [Vec3::Z, Vec3::Y, Vec3::NEG_X];
        let [right, up, back] = axes.map(|axis| camera.transform_vector3(axis).normalize());
        let rotation = Mat3::from_cols(right, up, back);
        let scale = world.x_axis.length();
        Mat4::from_mat3_translation(rotation * scale, world.w_axis.truncate())
    }
}
