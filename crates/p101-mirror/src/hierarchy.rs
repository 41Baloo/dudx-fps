//! The tree of the scene, cut into groups that threads update and cull independently. A group
//! holds every bone of its skins and never cuts a unit, which we draw whole or leave to the game.
//!
//! - *Traversal order*: each node before its children, siblings by their child slots.
//! - *Unit*: a mesh, or the subtree of a billboard, sort-adjusting node or particle system.
//! - *Group*: a run of nodes in traversal order, its *own* nodes, with copies of their ancestors.
//! - *Entry*: the index of a node in its group.
//! - *Key*: the first own node of a group.
//! - *Gap*: the ungrouped nodes before group `i`. The last gap lies after all groups.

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
    groups: Vec<NodeGroup>,
    index_by_key: Vec<usize>,
}

impl Hierarchy {
    pub fn create(&mut self, id: NodeId, kind: NodeKind) {
        self.tree.create(id, kind);
    }

    /// The node must have no children left.
    pub fn destroy(&mut self, id: NodeId) -> Option<PipelineStateRef> {
        self.dissolve_groups_with(id);
        self.tree.destroy(id).mesh?.pipeline_state.ok()
    }

    /// The node must have no parent yet.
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
