use super::{mesh::Mesh, skins::SkinBinding};
use crate::{
    plan::FallbackReasons,
    transform::{BoundingSphere, Transform},
};
use glam::Vec3;
use p101_scene::stream::{BillboardMode, FigureVisibility, NodeId, NodeKind};
use std::{
    collections::BTreeSet,
    ops::{
        Bound::{Excluded, Unbounded},
        Index, IndexMut,
    },
    sync::Arc,
};

#[derive(Clone, Copy)]
pub(super) enum NodeLocation {
    Ungrouped {
        /// Among the ungrouped nodes, valid only during a regroup.
        index: usize,
    },
    Group {
        key: NodeId,
        entry: usize,
    },
}

impl NodeLocation {
    pub fn ungrouped_index(self) -> Option<usize> {
        match self {
            Self::Ungrouped { index } => Some(index),
            Self::Group { .. } => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Link {
    node: NodeId,
    child_slot: u16,
}

/// Its public fields change only through [`Hierarchy::edit_node`](super::Hierarchy::edit_node).
pub(crate) struct Node {
    pub(super) id: NodeId,
    pub(super) kind: NodeKind,
    pub(super) location: NodeLocation,
    /// Its groups have copies: change it only through `Hierarchy::set_local_transform`.
    pub(super) local_transform: Transform,
    /// Of the figure that begins here, [`FigureVisibility::Shown`] if none does.
    pub figure_visibility: FigureVisibility,
    pub is_hidden: bool,
    /// `None` for other nodes, and for a mode that only the game draws.
    pub billboard: Option<BillboardMode>,
    pub(super) mesh: Option<Box<Mesh>>,
    children: Vec<Link>,
    parent: Option<Link>,
}

impl Node {
    /// For a mesh of unknown bound: always in view, so that the game gets to draw it.
    const UNBOUNDED: BoundingSphere = BoundingSphere {
        center: Vec3::ZERO,
        radius: f32::MAX,
    };

    pub fn parent(&self) -> Option<NodeId> {
        self.parent.map(|link| link.node)
    }

    pub fn child_at(&self, child_slot: u16) -> Option<NodeId> {
        let mut children = self.children.iter();
        let child = children.find(|child| child.child_slot == child_slot)?;
        Some(child.node)
    }

    /// `is_inside_unit` is false for the node that the unit begins with.
    pub fn fallback_reasons(&self, is_inside_unit: bool) -> FallbackReasons {
        let mut reasons = match self.kind {
            NodeKind::Unsupported => FallbackReasons::UNSUPPORTED_NODE,
            NodeKind::BillboardNode if self.billboard.is_none() => {
                FallbackReasons::UNSUPPORTED_NODE
            }
            kind if is_inside_unit && kind.has_particles() => FallbackReasons::NESTED_PARTICLES,
            _ => FallbackReasons::empty(),
        };
        if self.figure_visibility == FigureVisibility::DrawnByGame {
            reasons |= FallbackReasons::MISSING_FIGURE_VISIBILITY;
        }
        reasons
    }

    pub fn is_hidden_or_faded(&self) -> bool {
        self.is_hidden || self.figure_visibility == FigureVisibility::Hidden
    }

    pub fn is_subtree_unit(&self) -> bool {
        matches!(
            self.kind,
            NodeKind::BillboardNode | NodeKind::ParticleSystem | NodeKind::SortAdjustNode
        )
    }

    pub fn binding(&self) -> Option<&Arc<SkinBinding>> {
        self.mesh.as_ref()?.binding.as_ref()
    }

    pub fn bones_and_root(&self) -> impl Iterator<Item = NodeId> {
        let binding = self.binding().into_iter();
        binding.flat_map(|it| it.bones.iter().copied().chain([it.root]))
    }

    pub fn model_bound(&self) -> BoundingSphere {
        match &self.mesh {
            Some(mesh) => mesh.model_bound.unwrap_or(Self::UNBOUNDED),
            None => BoundingSphere::default(),
        }
    }
}

#[derive(Default)]
pub(super) struct NodeTree {
    slots: Vec<Option<Node>>,
    roots: BTreeSet<NodeId>,
    pub added: Vec<NodeId>,
}

impl Index<NodeId> for NodeTree {
    type Output = Node;

    fn index(&self, id: NodeId) -> &Node {
        self.get(id).unwrap()
    }
}

impl IndexMut<NodeId> for NodeTree {
    fn index_mut(&mut self, id: NodeId) -> &mut Node {
        self.get_mut(id).unwrap()
    }
}

impl NodeTree {
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        let node = self.slots.get(id.index())?.as_ref();
        node.filter(|node| node.id == id)
    }

    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        let node = self.slots.get_mut(id.index())?.as_mut();
        node.filter(|node| node.id == id)
    }

    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> {
        std::iter::successors(self[id].parent(), |&ancestor| self[ancestor].parent())
    }

    pub fn is_below_unit(&self, id: NodeId) -> bool {
        let mut ancestors = self.ancestors(id);
        ancestors.any(|ancestor| self[ancestor].is_subtree_unit())
    }

    /// Traversal order goes through all roots: a skin may have bones in an unattached subtree.
    pub fn first(&self) -> Option<NodeId> {
        self.roots.first().copied()
    }

    pub fn next(&self, id: NodeId) -> Option<NodeId> {
        match self[id].children.first() {
            Some(child) => Some(child.node),
            None => self.next_after_subtree(id),
        }
    }

    pub fn next_after_subtree(&self, id: NodeId) -> Option<NodeId> {
        let mut current = id;
        while let Some(Link { node, child_slot }) = self[current].parent {
            let siblings = &self[node].children;
            let next = siblings.partition_point(|sibling| sibling.child_slot <= child_slot);
            if let Some(sibling) = siblings.get(next) {
                return Some(sibling.node);
            }
            current = node;
        }
        let mut later_roots = self.roots.range((Excluded(current), Unbounded));
        later_roots.next().copied()
    }

    pub fn create(&mut self, id: NodeId, kind: NodeKind) {
        let slot = id.index();
        if self.slots.len() <= slot {
            self.slots.resize_with(slot + 1, || None);
        }
        self.slots[slot] = Some(Node {
            id,
            kind,
            location: NodeLocation::Ungrouped { index: 0 },
            local_transform: Transform::IDENTITY,
            figure_visibility: FigureVisibility::Shown,
            is_hidden: false,
            billboard: None,
            mesh: kind.is_mesh().then(|| Box::new(Mesh::new())),
            children: vec![],
            parent: None,
        });
        self.roots.insert(id);
        self.added.push(id);
    }

    pub fn destroy(&mut self, id: NodeId) -> Node {
        let node = self.slots[id.index()].take().unwrap();
        match node.parent {
            Some(parent) => self[parent.node].children.retain(|child| child.node != id),
            None => {
                self.roots.remove(&id);
            }
        }
        node
    }

    pub fn attach(&mut self, id: NodeId, parent: NodeId, child_slot: u16) {
        self.roots.remove(&id);
        self[id].parent = Some(Link {
            node: parent,
            child_slot,
        });
        self.added.push(id);
        let children = &mut self[parent].children;
        let index = children.partition_point(|child| child.child_slot <= child_slot);
        let child = Link {
            node: id,
            child_slot,
        };
        children.insert(index, child);
    }
}
