//! The tree of the scene, cut into groups that threads update and cull independently. For each frame
//! [`Hierarchy::update_and_cull`] brings the groups up to date and lists the draws.
//!
//! A *unit* is what we draw whole or leave to the game: a mesh, or a billboard, a sort-adjusting node
//! or a particle system with all below it.
//!
//! A group is a run of nodes in traversal order, its *own* nodes, with copies of the ancestors above
//! it. Traversal order has each node before its children, and siblings by their child slots. A
//! group holds every bone of its skins and never cuts a unit.
//!
//! An *entry* is the index of a node in its group. The *key* of a group is its first own node, which
//! stays the same while other groups come and go, unlike the index in [`Hierarchy::groups`].
//!
//! An edit of the tree or of a skin's bones dissolves the groups it touches. Their nodes and all new
//! ones then lie in the gaps between the groups that remain, and [`Hierarchy::regroup`] cuts each gap
//! into new groups. Gap `i` lies before group `i`, the last one after all groups. A node that moves,
//! or is shown or hidden, only makes its groups compute again.

mod billboard;
mod cull;
mod group;
mod members;
mod mesh;
mod nodes;
mod particles;
mod regroup;
mod skins;
mod transforms;
mod ungrouped;
mod visibility;

pub(crate) use skins::SkinBinding;

use crate::{
    frame::Frame,
    plan::{DrawLists, MeshInputs, Resources},
    scene::PipelineStateRef,
    transform::{BoundingSphere, Transform},
};
use cull::CullContext;
use group::NodeGroup;
use mesh::Mesh;
use nodes::{Node, NodeLocation, NodeTree};
use p101_hooks::WorkerPool;
use p101_scene::stream::{NodeId, NodeKind};
use std::{mem::replace, sync::Arc};

#[derive(Default)]
pub(crate) struct Hierarchy {
    tree: NodeTree,
    /// In traversal order.
    groups: Vec<NodeGroup>,
    /// The index in `groups` of each group, by the slot of its key.
    index_by_key: Vec<usize>,
}

impl Hierarchy {
    pub fn create(&mut self, id: NodeId, kind: NodeKind) {
        self.tree.create(id, kind);
    }

    /// Removes a node that has no children left. Returns the pipeline state of its mesh, or `None` if
    /// it has none.
    pub fn destroy(&mut self, id: NodeId) -> Option<PipelineStateRef> {
        self.dissolve_groups_with(id);
        self.tree.destroy(id).mesh?.pipeline_state.ok()
    }

    /// Attaches a node that has no parent yet. If it becomes a part of a unit, the group with the unit
    /// dissolves too, so that one group gets all of it.
    pub fn attach(&mut self, id: NodeId, parent: NodeId, child_slot: u16) {
        self.dissolve_groups_with(id);
        self.tree.attach(id, parent, child_slot);
        if self.tree.is_below_unit(id) {
            self.dissolve_groups_with(parent);
        }
    }

    pub fn set_local_transform(&mut self, id: NodeId, local: Transform) {
        self.tree[id].local_transform = local;
        for (group, entry) in self.groups_with(id) {
            group.transforms.set_local_transform(entry, local);
        }
    }

    /// Returns a node whose public fields the caller may change. Its groups then list anew what they
    /// show.
    pub fn edit_node(&mut self, id: NodeId) -> &mut Node {
        for (group, _) in self.groups_with(id) {
            group.visibility.invalidate();
        }
        &mut self.tree[id]
    }

    pub fn mesh_mut(&mut self, id: NodeId) -> &mut Mesh {
        self.tree[id].mesh.as_mut().unwrap()
    }

    pub fn inputs_mut(&mut self, mesh: NodeId) -> &mut MeshInputs {
        &mut self.mesh_mut(mesh).inputs
    }

    /// Sets the bound of a mesh and, for a skin, its bones. The group of a skin dissolves, because the
    /// new one has to hold all bones.
    pub fn bind_mesh(
        &mut self,
        id: NodeId,
        bound: Option<BoundingSphere>,
        binding: Option<SkinBinding>,
    ) {
        let mesh = self.mesh_mut(id);
        mesh.model_bound = bound;
        let old_binding = replace(&mut mesh.binding, binding.map(Arc::new));
        if mesh.binding.is_some() || old_binding.is_some() {
            self.dissolve_groups_with(id);
        } else {
            let bound = self.tree[id].model_bound();
            for (group, entry) in self.groups_with(id) {
                group.transforms.set_model_bound(entry, bound);
            }
        }
    }

    /// Returns each group that holds the node, with its entry there: the one that has it as its own,
    /// and directly after it those that have a copy.
    fn groups_with(&mut self, id: NodeId) -> impl Iterator<Item = (&mut NodeGroup, usize)> {
        let tree = &self.tree;
        let first = match tree[id].location {
            NodeLocation::Group { key, .. } => self.index_by_key[key.index()],
            NodeLocation::Ungrouped { .. } => self.groups.len(),
        };
        let groups = self.groups[first..].iter_mut();
        groups.map_while(move |group| {
            let entry = group.members.find(tree, id)?;
            Some((group, entry))
        })
    }

    fn dissolve_groups_with(&mut self, id: NodeId) {
        for (group, _) in self.groups_with(id) {
            group.is_dissolved = true;
        }
    }

    /// Returns what there is to draw in a frame.
    pub fn update_and_cull(
        &mut self,
        frame: &Frame,
        resources: &Resources,
        pool: &WorkerPool,
    ) -> DrawLists {
        self.regroup();
        let context = CullContext {
            tree: &self.tree,
            resources,
            frame,
        };
        pool.for_each(self.groups.iter_mut(), |group| {
            group.update_and_cull(&context)
        });
        DrawLists::merge(&self.groups)
    }
}
