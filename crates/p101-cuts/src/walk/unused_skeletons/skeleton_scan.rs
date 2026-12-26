use super::{
    UnusedSkeletons,
    used_nodes::{ObjectKind, UsedNodes},
};
use crate::{cut::CutError, engine_tree::EngineTree};
use p101_engine::abi::Node;
use p101_hooks::{Game, MemoryError};

struct ScannedNode {
    node: *mut Node,
    parent_index: Option<usize>,
    subtree_size: usize,
    hidden_by: Option<*mut Node>,
    is_unused: bool,
}

pub(super) struct UnusedSkeleton {
    pub root: *mut Node,
    pub hidden_by: *mut Node,
}

#[derive(Default)]
pub(super) struct SkeletonScan {
    /// Each node after its parent.
    scanned: Vec<ScannedNode>,
    used_nodes: UsedNodes,
    children: Vec<*mut Node>,
}

impl SkeletonScan {
    const MAX_NODES: usize = 4096;
    const MAX_CONTROLLERS: usize = 16;
    /// The game keeps pointers to smaller hidden subtrees, so those never count as unused.
    const MIN_NODES: usize = 8;

    pub fn nodes(&self) -> impl Iterator<Item = *mut Node> {
        self.scanned.iter().map(|scanned| scanned.node)
    }

    pub fn unused_skeletons(&self) -> impl Iterator<Item = UnusedSkeleton> {
        self.scanned.iter().filter_map(|scanned| {
            let parent = &self.scanned[scanned.parent_index?];
            let is_root = scanned.is_unused && !parent.is_unused;
            let is_large = scanned.subtree_size >= Self::MIN_NODES;
            (is_root && is_large).then_some(UnusedSkeleton {
                root: scanned.node,
                hidden_by: scanned.hidden_by?,
            })
        })
    }

    pub fn run(
        &mut self,
        game: Game<'_>,
        world_root: *mut Node,
        figure: *mut Node,
    ) -> Result<(), CutError> {
        self.scanned.clear();
        self.used_nodes.clear();
        self.add(game, figure, world_root, None)?;
        let mut next = 0;
        while next < self.scanned.len() {
            self.scan_node(game, next)?;
            next += 1;
        }
        self.propagate_usage();
        Ok(())
    }

    fn add(
        &mut self,
        game: Game<'_>,
        node: *mut Node,
        parent: *mut Node,
        parent_index: Option<usize>,
    ) -> Result<(), CutError> {
        if game.read_field(&game.engine().node.parent, node)? != parent {
            return Err(CutError::WrongParent);
        }
        if self.scanned.len() == Self::MAX_NODES {
            return Err(CutError::TooManyNodes);
        }
        self.scanned.push(ScannedNode {
            node,
            parent_index,
            subtree_size: 1,
            hidden_by: parent_index.and_then(|index| self.scanned[index].hidden_by),
            is_unused: false,
        });
        Ok(())
    }

    fn scan_node(&mut self, game: Game<'_>, index: usize) -> Result<(), CutError> {
        let scanned = &mut self.scanned[index];
        let node = scanned.node;
        if game.read_field(&game.engine().node.flags, node)? & Node::HIDDEN != 0 {
            scanned.hidden_by = Some(node);
        }
        let vtable = game.read_vtable(node)?;
        scanned.is_unused = scanned.hidden_by.is_some()
            && scanned.parent_index.is_some()
            && UnusedSkeletons::may_be_unused(game, vtable)
            && Self::is_transform_only(game, node)?;
        match self.used_nodes.kind_of(game, vtable)? {
            Some(ObjectKind::Node) => self.add_children(game, index),
            Some(ObjectKind::Mesh) => self.used_nodes.mark_skin_bones(game, node),
            Some(ObjectKind::ParticleSystem) => self.used_nodes.mark_particle_inputs(game, node),
            Some(ObjectKind::Skin | ObjectKind::InfluenceStep) | None => Ok(()),
        }
    }

    fn is_transform_only(game: Game<'_>, node: *mut Node) -> Result<bool, MemoryError> {
        let engine = game.engine();
        let layout = &engine.node;
        if game.read_field(&layout.reference_count, node)? != 1
            || game.read_field(&layout.world_bound, node)?[3] != 0.0
            || !game.read_field(&layout.properties, node)?.is_null()
            || !game.read_field(&layout.collision, node)?.is_null()
        {
            return Ok(false);
        }
        let mut controller = game.read_field(&layout.first_controller, node)?;
        for _ in 0..Self::MAX_CONTROLLERS {
            if controller.is_null() {
                return Ok(true);
            }
            if game.read_vtable(controller)? != engine.controller.transform_vtable.address() {
                return Ok(false);
            }
            controller = game.read_field(&engine.controller.next, controller)?;
        }
        Ok(false)
    }

    fn add_children(&mut self, game: Game<'_>, parent_index: usize) -> Result<(), CutError> {
        let node = self.scanned[parent_index].node;
        EngineTree::read_children(game, node, &mut self.children)?;
        for index in 0..self.children.len() {
            self.add(game, self.children[index], node, Some(parent_index))?;
        }
        Ok(())
    }

    fn propagate_usage(&mut self) {
        let mut rest = self.scanned.as_mut_slice();
        while let [before @ .., scanned] = rest {
            scanned.is_unused &= !self.used_nodes.contains(scanned.node);
            if let Some(index) = scanned.parent_index {
                before[index].is_unused &= scanned.is_unused;
                before[index].subtree_size += scanned.subtree_size;
            }
            rest = before;
        }
    }
}
