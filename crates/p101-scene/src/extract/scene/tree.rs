//! The tree of nodes, its checks against the game, and what the engine's cull reaches in it.

mod bones;
mod cull;
mod place;

pub(crate) use cull::SceneView;

use super::{ChildScan, NodeValues, Place, Role, TrackedNode, classes::NodeClass, node::CullCheck};
use crate::{
    extract::{ExtractError, round_robin::RoundRobinArena},
    stream::{NodeId, NodeKind},
};
use hashbrown::HashMap;
use p101_engine::abi::Node;
use p101_hooks::{Address, ClassCache, GameMemory};
use std::{cmp::Ordering, collections::VecDeque, iter::successors};
use thunderdome::Index;

/// Our copy of the game's scene: one [`TrackedNode`] for each node of the world.
pub(crate) struct SceneTree {
    classes: ClassCache<NodeClass>,
    pub(super) nodes: RoundRobinArena<TrackedNode>,
    by_address: HashMap<Address, Index>,
    pub(super) root: Option<Index>,
    /// New nodes whose children are being read, each below the one before it.
    pub(super) new_parents: Vec<Index>,
    /// Nodes whose children were edited, to be searched for new ones after the new parents.
    pub(super) edited_parents: VecDeque<Index>,
    /// The node that was detached last. Its next sibling is the one detached before it.
    pub(super) first_detached: Option<Index>,
    /// Roots of all figures, with or without a game object.
    pub figures: Vec<Index>,
    /// The number of the current update.
    pub update_count: u32,
    /// The current round of checks. What it has checked is not checked again until the game may have
    /// run.
    check_round: u32,
}

impl SceneTree {
    pub const MAX_NODES: usize = 1 << 18;
    pub(super) const MAX_EDITED_PARENTS: usize = 1 << 14;
    /// Longest path from the root to a node.
    pub const MAX_DEPTH: usize = 1 << 8;

    pub(super) fn new() -> Self {
        Self {
            classes: ClassCache::default(),
            nodes: RoundRobinArena::with_capacity(Self::MAX_NODES),
            by_address: HashMap::with_capacity(Self::MAX_NODES),
            root: None,
            new_parents: Vec::with_capacity(Self::MAX_DEPTH),
            edited_parents: VecDeque::with_capacity(Self::MAX_EDITED_PARENTS),
            first_detached: None,
            figures: Vec::with_capacity(Self::MAX_NODES),
            update_count: 0,
            check_round: 0,
        }
    }

    pub(super) fn clear(&mut self) {
        self.by_address.clear();
        self.nodes.clear();
        self.classes.clear();
        self.root = None;
        self.new_parents.clear();
        self.edited_parents.clear();
        self.first_detached = None;
        self.figures.clear();
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn contains(&self, index: Index) -> bool {
        self.nodes.contains(index)
    }

    pub(super) fn find(&self, node: *mut Node) -> Option<Index> {
        self.find_address(Address::from_ptr(node))
    }

    pub fn find_address(&self, address: Address) -> Option<Index> {
        self.by_address.get(&address).copied()
    }

    #[inline]
    pub fn find_complete(&self, node: *mut Node) -> Option<Index> {
        let index = self.find(node)?;
        self.nodes[index].is_complete().then_some(index)
    }

    pub(super) fn index_of(&self, node: NodeId) -> Option<Index> {
        let index = self.nodes.contains_slot(node.slot);
        index.filter(|&index| NodeId::from(index) == node)
    }

    /// Returns the root once the whole scene has been read.
    pub fn complete_root(&self) -> Option<Index> {
        self.root.filter(|&root| self.nodes[root].is_complete())
    }

    /// Returns whether a node above the mesh is not complete yet. `false` for a mesh that has left the tree.
    pub fn is_in_incomplete_subtree(&self, mesh: Index) -> bool {
        let is_unread = |index| !self.nodes[index].is_complete();
        self.nodes.contains(mesh) && self.with_ancestors(mesh).any(is_unread)
    }

    /// Reads a node that is not in the tree and adds it.
    pub(super) fn insert(
        &mut self,
        game: GameMemory<'_>,
        game_node: *mut Node,
        place: Option<Place>,
    ) -> Result<Index, ExtractError> {
        if self.nodes.len() == Self::MAX_NODES {
            return Err(ExtractError::TooManyNodes);
        }
        let node = self.read_node(game, game_node, place)?;
        let index = self.nodes.insert(node);
        self.by_address.insert(Address::from_ptr(game_node), index);
        if let Some(place) = place {
            self.link(index, place.parent);
        }
        Ok(index)
    }

    pub(super) fn remove(&mut self, index: Index) -> TrackedNode {
        let node = self.nodes.remove(index).expect("the node is in the tree");
        self.by_address.remove(&Address::from_ptr(node.game_node));
        if node.figure.is_some()
            && let Some(position) = self.figures.iter().position(|figure| *figure == index)
        {
            self.figures.swap_remove(position);
        }
        node
    }

    fn read_node(
        &mut self,
        game: GameMemory<'_>,
        game_node: *mut Node,
        place: Option<Place>,
    ) -> Result<TrackedNode, ExtractError> {
        let vtable = game.read_vtable(game_node)?;
        let classify = |class| NodeClass::from_class(game, vtable, class);
        let class = self.classes.get_or_classify(game, vtable, classify)?;
        let parent = place.map(|place| &self.nodes[place.parent]);
        let depth = parent.map_or(0, |parent| parent.depth + 1);
        if usize::from(depth) == Self::MAX_DEPTH {
            return Err(ExtractError::TreeTooDeep);
        }
        Ok(TrackedNode {
            game_node,
            vtable,
            class,
            place,
            checked_round: self.check_round,
            cull: CullCheck::default(),
            child_scan: ChildScan::New { next_slot: 0 },
            skin_root: None,
            skeleton_position: None,
            moving_position: None,
            needs_transform: false,
            is_moved_by_controller: false,
            values: NodeValues::read(game, game_node, class.kind)?,
            first_child: None,
            next_sibling: None,
            previous_sibling: None,
            depth,
            child_count: 0,
            role: parent.map_or(Role::AboveUnits, |parent| parent.role.of_child(class.kind)),
            waits_for_shader: false,
            is_in_particle_system: parent.is_some_and(|parent| {
                parent.is_in_particle_system || parent.class.kind == NodeKind::ParticleSystem
            }),
            last_check: self.update_count,
            figure: None,
        })
    }

    /// Makes the node the first child of its parent.
    fn link(&mut self, index: Index, parent: Index) {
        let parent = &mut self.nodes[parent];
        parent.child_count += 1;
        let next = parent.first_child.replace(index);
        if let Some(next) = next {
            self.nodes[next].previous_sibling = Some(index);
        }
        self.nodes[index].next_sibling = next;
    }

    /// Takes the node out of the tree. It is removed with all below it in this or a later update.
    pub(super) fn detach(&mut self, index: Index) {
        if self.root == Some(index) {
            self.root = None;
            self.new_parents.clear();
        }
        let next_detached = self.first_detached.replace(index);
        let node = &mut self.nodes[index];
        let next = std::mem::replace(&mut node.next_sibling, next_detached);
        let previous = node.previous_sibling.take();
        let place = node.place.take();
        if let Some(next) = next {
            self.nodes[next].previous_sibling = previous;
        }
        if let Some(previous) = previous {
            self.nodes[previous].next_sibling = next;
        }
        if let Some(place) = place {
            let parent = &mut self.nodes[place.parent];
            parent.child_count -= 1;
            if previous.is_none() {
                parent.first_child = next;
            }
        }
    }

    /// Yields the node itself and then its ancestors up to the root.
    pub(super) fn with_ancestors(&self, index: Index) -> impl Iterator<Item = Index> {
        successors(Some(index), |&index| self.nodes[index].parent())
    }

    pub(super) fn children(&self, parent: Index) -> impl Iterator<Item = Index> {
        let first = self.nodes[parent].first_child;
        successors(first, |&child| self.nodes[child].next_sibling)
    }

    pub(super) fn child_at(&self, parent: Index, slot: u16) -> Option<Index> {
        let place = Some(Place { parent, slot });
        self.children(parent)
            .find(|&child| self.nodes[child].place == place)
    }

    pub(super) fn is_child_at(&self, child: *mut Node, place: Place) -> bool {
        let child = self.find(child);
        child.is_some_and(|child| self.nodes[child].place == Some(place))
    }

    /// Returns the next node below the root in a walk that takes parents before their children.
    pub(super) fn next_in_subtree(&self, root: Index, index: Index) -> Option<Index> {
        let child = self.nodes[index].first_child;
        child.or_else(|| self.next_after_subtree(root, index))
    }

    /// Like [`Self::next_in_subtree`], but leaves out what is below the node.
    pub(super) fn next_after_subtree(&self, root: Index, index: Index) -> Option<Index> {
        let mut done = index;
        while done != root {
            let node = &self.nodes[done];
            if node.next_sibling.is_some() {
                return node.next_sibling;
            }
            done = node.parent()?;
        }
        None
    }

    /// Compares the places of two nodes in the scene, of which neither is above the other.
    pub(super) fn scene_order(&self, mut a: Place, mut b: Place) -> Ordering {
        while a.parent != b.parent {
            let [above_a, above_b] = [a, b].map(|place| &self.nodes[place.parent]);
            let order = above_a.depth.cmp(&above_b.depth);
            if order.is_ge() {
                let Some(place) = above_a.place else {
                    break;
                };
                a = place;
            }
            if order.is_le() {
                let Some(place) = above_b.place else {
                    break;
                };
                b = place;
            }
        }
        a.slot.cmp(&b.slot)
    }

    pub fn prefetch_tracked_node(&self, game: GameMemory<'_>, index: Index) {
        if let Some(node) = self.nodes.get(index) {
            game.prefetch((&raw const *node).cast::<[u8; TrackedNode::HOT_BYTES]>());
        }
    }

    pub fn prefetch_parent(&self, game: GameMemory<'_>, index: Index) {
        if let Some(parent) = self.nodes.get(index).and_then(TrackedNode::parent) {
            self.prefetch_tracked_node(game, parent);
        }
    }

    #[inline]
    pub fn prefetch(&self, game: GameMemory<'_>, index: Index) {
        if let Some(node) = self.nodes.get(index) {
            let layout = &game.engine().node;
            self.prefetch_tracked_node(game, index);
            game.prefetch_vtable(node.game_node);
            NodeValues::prefetch(game, node.game_node);
            game.prefetch_field(&layout.world_bound, node.game_node);
            game.prefetch_field(&layout.children, node.game_node);
        }
    }
}
