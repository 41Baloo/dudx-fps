use super::{members::GroupMembers, nodes::NodeTree, skins::Skins};
use crate::transform::{BoundingSphere, Transform};
use std::mem::take;

/// The transforms and bounds of all members of a group, by their entries. The local transforms and the
/// model bounds are copies of those of the nodes, so that an update reads memory in order.
pub(super) struct GroupTransforms {
    pub local_transforms: Vec<Transform>,
    model_bounds: Vec<BoundingSphere>,
    pub world_transforms: Vec<Transform>,
    pub world_bounds: Vec<BoundingSphere>,
    is_stale: bool,
}

impl GroupTransforms {
    pub fn new(members: &GroupMembers, tree: &NodeTree) -> Self {
        let nodes = members.iter().map(|member| &tree[member.id]);
        Self {
            local_transforms: nodes.clone().map(|node| node.local_transform).collect(),
            model_bounds: nodes.map(|node| node.model_bound()).collect(),
            world_transforms: vec![Transform::IDENTITY; members.len()],
            world_bounds: vec![BoundingSphere::default(); members.len()],
            is_stale: true,
        }
    }

    pub fn set_local_transform(&mut self, entry: usize, local: Transform) {
        self.local_transforms[entry] = local;
        self.is_stale = true;
    }

    pub fn set_model_bound(&mut self, entry: usize, bound: BoundingSphere) {
        self.model_bounds[entry] = bound;
        self.is_stale = true;
    }

    /// Computes all world transforms and bounds, if anything has changed.
    pub fn update(&mut self, members: &GroupMembers, skins: &Skins) {
        if !take(&mut self.is_stale) {
            return;
        }
        for (entry, member) in members.iter().enumerate() {
            let mut world = self.local_transforms[entry];
            if let Some(parent) = member.parent_entry {
                world = self.world_transforms[parent].compose(&world);
            }
            self.world_transforms[entry] = world;
            self.world_bounds[entry] = world.transform_sphere(self.model_bounds[entry]);
        }
        for (entry, bound) in skins.world_bounds(&self.world_transforms) {
            self.world_bounds[entry] = bound;
        }
    }
}
