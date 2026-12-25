mod targets;

use super::{SceneTracker, SceneTree, TrackedNode, TransformBits};
use crate::{
    FrustumPlanes,
    extract::{
        context::ExtractContext, error::Interrupt, fallback::FigureFallback,
        round_robin::RoundRobin,
    },
    stream::{NodeTransform, Transform, TransformsChanged},
};
use hashbrown::{DefaultHashBuilder, HashTable};
use p101_engine::abi::{Controller, Node};
use p101_hooks::{GameMemory, MemoryError};
use std::{hash::BuildHasher, ops::Range};
use targets::{Target, Targets};
use thunderdome::Index;

pub(crate) struct PoseTracker {
    skeletons: RoundRobin<Skeleton>,
    nodes: Vec<PosedNode>,
    outside_targets: HashTable<OutsideTarget>,
    changed: Vec<NodeTransform>,
    built_count: u32,
    hasher: DefaultHashBuilder,
}

/// The figure root, needed bones and the nodes between them, parents first.
struct Skeleton {
    figure: Index,
    node_range: Range<usize>,
    targets: Option<Targets>,
    target_hash: u64,
    last_check_due: u32,
    has_outside_targets: bool,
    fallback: Option<FigureFallback>,
}

impl Skeleton {
    const MAX_NODES: usize = 1 << 10;
    /// In updates.
    const CHECK_INTERVAL: u32 = 32;
}

/// A target that is not in its figure. It need not be in the scene.
#[derive(PartialEq)]
struct OutsideTarget {
    game_node: *mut Node,
    figure: Index,
}

struct PosedNode {
    index: Index,
    game_node: *mut Node,
    local: TransformBits,
}

impl PosedNode {
    fn new(index: Index, node: &TrackedNode) -> Self {
        Self {
            index,
            game_node: node.game_node,
            local: node.values.local,
        }
    }
}

impl PoseTracker {
    const MAX_SKELETONS: usize = 1 << 11;
    const MAX_NODES: usize = 1 << 15;
    const PREFETCH_DISTANCE: usize = 8;

    pub(super) fn new() -> Self {
        Self {
            skeletons: RoundRobin::with_capacity(Self::MAX_SKELETONS),
            nodes: Vec::with_capacity(Self::MAX_NODES),
            outside_targets: HashTable::with_capacity(Self::MAX_NODES),
            changed: Vec::with_capacity(Skeleton::MAX_NODES),
            built_count: 0,
            hasher: DefaultHashBuilder::default(),
        }
    }

    pub(super) fn clear(&mut self) {
        self.skeletons.clear();
        self.nodes.clear();
        self.outside_targets.clear();
    }

    fn has_room(&self) -> bool {
        self.skeletons.len() < Self::MAX_SKELETONS
            && self.nodes.len() + Skeleton::MAX_NODES <= Self::MAX_NODES
    }

    pub(super) fn invalidate_skeletons(&mut self, tree: &SceneTree, node: Index) {
        for ancestor in tree.with_ancestors(node) {
            if let Some(position) = tree.nodes[ancestor].skeleton_position {
                self.skeletons[usize::from(position)].targets = None;
            }
        }
    }

    fn add_outside_target(&mut self, skeleton: &mut Skeleton, game_node: *mut Node) {
        if self.outside_targets.len() == Self::MAX_NODES {
            skeleton.fallback = Some(FigureFallback::TooManyTargets);
            return;
        }
        skeleton.has_outside_targets = true;
        let new = OutsideTarget {
            game_node,
            figure: skeleton.figure,
        };
        let hash = |target: &OutsideTarget| self.hasher.hash_one(target.game_node);
        let entry = (self.outside_targets).entry(hash(&new), |it| *it == new, hash);
        entry.or_insert(new);
    }

    fn is_outside_target(&self, tree: &SceneTree, index: Index) -> bool {
        let game_node = tree.nodes[index].game_node;
        let is_inside = |figure| tree.with_ancestors(index).any(|it| it == figure);
        let is_same = |it: &OutsideTarget| it.game_node == game_node && !is_inside(it.figure);
        let hash = self.hasher.hash_one(game_node);
        self.outside_targets.find(hash, is_same).is_some()
    }

    pub fn update(
        &mut self,
        context: &mut ExtractContext<'_>,
        frustum: &FrustumPlanes,
    ) -> Result<(), Interrupt> {
        for _ in 0..self.skeletons.len() {
            context.budget.check()?;
            let Some(position) = self.skeletons.next_index() else {
                return Ok(());
            };
            if let Some(ahead) = self.skeletons.get(position + Self::PREFETCH_DISTANCE) {
                let bound = &context.game.engine().node.world_bound;
                let game_root = self.nodes[ahead.node_range.start].game_node;
                context.game.prefetch_field(bound, game_root);
            }
            let mut range = self.skeletons[position].node_range.clone();
            let game_root = self.nodes[range.start].game_node;
            if !Self::may_be_in_view(context.game, game_root, frustum)? {
                range.end = range.start + 1;
            }
            self.send_pose(context, range)?;
        }
        Ok(())
    }

    fn may_be_in_view(
        game: GameMemory<'_>,
        game_root: *mut Node,
        frustum: &FrustumPlanes,
    ) -> Result<bool, MemoryError> {
        const MARGIN: f32 = 100.0;
        let bound = &game.engine().node.world_bound;
        let [x, y, z, radius] = game.read_field(bound, game_root)?;
        Ok(radius <= 0.0 || frustum.intersects([x, y, z, 2.0 * radius + MARGIN]))
    }

    fn send_pose(
        &mut self,
        context: &mut ExtractContext<'_>,
        range: Range<usize>,
    ) -> Result<(), MemoryError> {
        let (nodes, game) = (&mut self.nodes[range], context.game);
        let layout = &game.engine().node;
        for node in &*nodes {
            game.prefetch_field(&layout.local, node.game_node);
        }
        self.changed.clear();
        for node in nodes {
            let local: TransformBits = game.read_field_as(&layout.local, node.game_node)?;
            if local != node.local {
                node.local = local;
                self.changed.push(NodeTransform {
                    node: node.index.into(),
                    local: Transform::from_array(local.map(f32::from_bits)),
                });
            }
        }
        if !self.changed.is_empty() {
            let transforms = &self.changed;
            context.stream.push(&TransformsChanged { transforms });
        }
        Ok(())
    }
}

impl SceneTracker {
    pub(super) fn update_skeleton(
        &mut self,
        context: &mut ExtractContext<'_>,
        figure: Index,
        controller_manager: *mut Controller,
    ) -> Result<Option<FigureFallback>, Interrupt> {
        let game = context.game;
        let (targets, fallback) = Targets::find(game, controller_manager)?;
        let old_position = self.tree.nodes[figure].skeleton_position;
        if let Some(position) = old_position
            && self.check_skeleton(game, position, figure, targets)?
        {
            let skeleton = &self.poses.skeletons[usize::from(position)];
            return Ok(fallback.or(skeleton.fallback));
        }
        context.budget.check()?;
        if let Some(position) = old_position {
            self.remove_skeleton(position);
        }
        Ok(fallback.or(self.add_skeleton(context, figure, targets)?))
    }

    fn check_skeleton(
        &mut self,
        game: GameMemory<'_>,
        skeleton_position: u16,
        figure: Index,
        targets: Targets,
    ) -> Result<bool, MemoryError> {
        let update_count = self.tree.update_count;
        let skeleton = &mut self.poses.skeletons[usize::from(skeleton_position)];
        if skeleton.figure != figure || skeleton.targets != Some(targets) {
            return Ok(false);
        }
        let age = update_count.wrapping_sub(skeleton.last_check_due);
        if age < Skeleton::CHECK_INTERVAL {
            return Ok(true);
        }
        if targets.hash(game, self.poses.hasher.build_hasher())? != skeleton.target_hash {
            return Ok(false);
        }
        skeleton.last_check_due = update_count.wrapping_sub(age % Skeleton::CHECK_INTERVAL);
        Ok(true)
    }

    fn add_skeleton(
        &mut self,
        context: &mut ExtractContext<'_>,
        figure: Index,
        targets: Targets,
    ) -> Result<Option<FigureFallback>, MemoryError> {
        if !self.poses.has_room() {
            return Ok(Some(FigureFallback::TooManySkeletons));
        }
        let target_hash = targets.hash(context.game, self.poses.hasher.build_hasher())?;
        self.poses.built_count = self.poses.built_count.wrapping_add(1);
        let age = self.poses.built_count % Skeleton::CHECK_INTERVAL;
        let first = self.poses.nodes.len();
        let mut skeleton = Skeleton {
            figure,
            node_range: first..first + 1,
            targets: Some(targets),
            target_hash,
            last_check_due: self.tree.update_count.wrapping_sub(age),
            has_outside_targets: false,
            fallback: None,
        };
        let root = &mut self.tree.nodes[figure];
        root.skeleton_position = Some(self.poses.skeletons.len() as u16);
        self.poses.nodes.push(PosedNode::new(figure, root));
        for target in targets.iter(context.game) {
            self.track_target(context.game, &mut skeleton, target?)?;
        }
        let (fallback, range) = (skeleton.fallback, skeleton.node_range.clone());
        self.poses.skeletons.push(skeleton);
        self.poses.send_pose(context, range)?;
        Ok(fallback)
    }

    fn track_target(
        &mut self,
        game: GameMemory<'_>,
        skeleton: &mut Skeleton,
        target: Target,
    ) -> Result<(), MemoryError> {
        let game_node = target.node(game)?;
        if game_node.is_null() {
            return Ok(());
        }
        let node = self.tree.find_complete(game_node);
        let is_inside = node.is_some_and(|node| self.tree.is_of_figure(node, skeleton.figure));
        if !is_inside {
            self.poses.add_outside_target(skeleton, game_node);
        }
        if let Some(index) = node {
            if !is_inside || matches!(target, Target::Controller(_)) {
                self.moving_nodes.add_permanently(&mut self.tree, index);
            } else if self.tree.nodes[index].needs_transform {
                self.add_bone(skeleton, index);
            }
        }
        Ok(())
    }

    pub(super) fn track_if_outside_target(&mut self, index: Index) {
        if self.poses.is_outside_target(&self.tree, index) {
            self.moving_nodes.add_permanently(&mut self.tree, index);
        }
    }

    fn add_bone(&mut self, skeleton: &mut Skeleton, bone: Index) {
        let (tree, nodes) = (&mut self.tree, &mut self.poses.nodes);
        let skeleton_position = tree.nodes[skeleton.figure].skeleton_position;
        let is_new = |index: &Index| tree.nodes[*index].skeleton_position.is_none();
        let new = || tree.with_ancestors(bone).take_while(is_new);
        let first = nodes.len();
        if first + new().count() > skeleton.node_range.start + Skeleton::MAX_NODES {
            skeleton.fallback = Some(FigureFallback::TooManyBones);
            return;
        }
        nodes.extend(new().map(|index| PosedNode::new(index, &tree.nodes[index])));
        nodes[first..].reverse();
        for node in &nodes[first..] {
            tree.nodes[node.index].skeleton_position = skeleton_position;
        }
        skeleton.node_range.end = nodes.len();
    }

    pub(super) fn remove_skeleton(&mut self, skeleton_position: u16) {
        let (skeletons, nodes) = (&mut self.poses.skeletons, &mut self.poses.nodes);
        let position = usize::from(skeleton_position);
        let Skeleton {
            figure,
            node_range: removed,
            has_outside_targets,
            ..
        } = skeletons.remove(position);
        if has_outside_targets {
            (self.poses.outside_targets).retain(|target| target.figure != figure);
        }
        for posed in nodes.drain(removed.clone()) {
            if let Some(node) = self.tree.nodes.get_mut(posed.index) {
                node.skeleton_position = None;
                node.values.local = posed.local;
                self.moving_nodes.compare_anew(node);
            }
        }
        for skeleton in skeletons.iter_mut() {
            if skeleton.node_range.start > removed.start {
                skeleton.node_range.start -= removed.len();
                skeleton.node_range.end -= removed.len();
            }
        }
        if let Some(moved) = skeletons.get(position) {
            for posed in &nodes[moved.node_range.clone()] {
                self.tree.nodes[posed.index].skeleton_position = Some(skeleton_position);
            }
        }
    }
}

impl SceneTree {
    fn is_of_figure(&self, node: Index, figure: Index) -> bool {
        let mut path = self.with_ancestors(node).map(|index| &self.nodes[index]);
        let nearest = path.find(|it| it.skeleton_position.is_some() || it.figure.is_some());
        nearest.is_some_and(|it| it.skeleton_position == self.nodes[figure].skeleton_position)
    }
}
