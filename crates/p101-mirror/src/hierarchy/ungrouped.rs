use super::{
    group::NodeGroup,
    members::subtree_ends,
    nodes::{NodeLocation, NodeTree},
};
use p101_scene::stream::NodeId;
use std::ops::Range;

pub(super) struct UngroupedNode {
    pub id: NodeId,
    /// Its work in a frame: one for the node and one for each bone matrix.
    cost: usize,
}

/// All nodes that are in no group, in traversal order.
#[derive(Default)]
pub(super) struct UngroupedNodes {
    pub nodes: Vec<UngroupedNode>,
    subtree_ends: Vec<usize>,
    /// The ranges of `nodes` between the groups, one more than there are groups. Gap `i` lies before
    /// group `i`.
    pub gaps: Vec<Range<usize>>,
}

impl UngroupedNodes {
    /// Gaps and groups that cost less are small. A small gap merges with the small groups beside it.
    pub const SMALL_GROUP_COST: usize = 448;
    /// A gap is cut where a part has reached this cost.
    const TARGET_GROUP_COST: usize = 512;
    /// Subtrees of up to this many nodes are never cut.
    const MAX_WHOLE_SUBTREE: usize = 192;

    /// Lists all ungrouped nodes with the gaps they lie in, and notes in each node its index here.
    pub fn new(tree: &mut NodeTree, groups: &[NodeGroup]) -> Self {
        let mut ungrouped = Self::default();
        let mut start = 0;
        let mut parents = vec![];
        let mut remaining_groups = groups.iter().peekable();
        let mut next = tree.first();
        while let Some(id) = next {
            if let Some(group) = remaining_groups.next_if(|group| group.members.key == id) {
                ungrouped.gaps.push(start..ungrouped.nodes.len());
                start = ungrouped.nodes.len();
                next = tree.next(group.members.last().unwrap().id);
                continue;
            }
            let NodeLocation::Ungrouped { index } = &mut tree[id].location else {
                panic!("a group is no longer one run in traversal order");
            };
            *index = ungrouped.nodes.len();
            let node = &tree[id];
            let parent = node.parent().map(|parent| tree[parent].location);
            parents.push(parent.and_then(NodeLocation::ungrouped_index));
            ungrouped.nodes.push(UngroupedNode {
                id,
                cost: 1 + node.binding().map_or(0, |binding| binding.palettes.len()),
            });
            next = tree.next(id);
        }
        ungrouped.gaps.push(start..ungrouped.nodes.len());
        ungrouped.subtree_ends = subtree_ends(parents.into_iter());
        ungrouped
    }

    pub fn cost(&self, part: Range<usize>) -> usize {
        self.nodes[part].iter().map(|node| node.cost).sum()
    }

    /// Returns the index of the gap that holds this ungrouped node.
    pub fn gap_of(&self, index: usize) -> usize {
        self.gaps.partition_point(|gap| gap.end <= index)
    }

    /// Cuts a gap into parts for new groups, but not between nodes that have to share one.
    pub fn split_gap(&self, gap: &Range<usize>, tree: &NodeTree) -> Vec<Range<usize>> {
        let mut parts = vec![];
        let (mut start, mut cost, mut earliest_cut) = (gap.start, 0, gap.start);
        for (index, uncut_end) in gap.clone().zip(self.uncut_ends(gap, tree)) {
            if index >= earliest_cut && cost >= Self::TARGET_GROUP_COST {
                parts.push(start..index);
                (start, cost) = (index, 0);
            }
            cost += self.nodes[index].cost;
            earliest_cut = earliest_cut.max(uncut_end);
        }
        if start < gap.end {
            parts.push(start..gap.end);
        }
        parts
    }

    /// Returns for each node of a gap the end of the longest run that begins with it and must not be
    /// cut, or the start of the gap if none does.
    fn uncut_ends(&self, gap: &Range<usize>, tree: &NodeTree) -> Vec<usize> {
        let mut ends = vec![gap.start; gap.len()];
        for index in gap.clone() {
            let shared = self.nodes_sharing_a_group(index, gap, tree);
            let end = &mut ends[shared.start - gap.start];
            *end = shared.end.max(*end);
        }
        ends
    }

    /// Returns the nodes that have to share a group with this one: its subtree if that is small or
    /// a unit, and all up to its bones in this gap, which may lie before it.
    fn nodes_sharing_a_group(
        &self,
        index: usize,
        gap: &Range<usize>,
        tree: &NodeTree,
    ) -> Range<usize> {
        let (node, subtree) = (&tree[self.nodes[index].id], self.subtree(index));
        let is_whole = subtree.len() <= Self::MAX_WHOLE_SUBTREE || node.is_subtree_unit();
        let mut shared = if is_whole { subtree } else { index..index + 1 };
        let bones = node.bones_and_root();
        for bone in bones.filter_map(|bone| tree.get(bone)?.location.ungrouped_index()) {
            if gap.contains(&bone) && !self.subtree(bone).contains(&index) {
                shared = shared.start.min(bone)..shared.end.max(bone + 1);
            }
        }
        shared
    }

    fn subtree(&self, index: usize) -> Range<usize> {
        index..self.subtree_ends[index]
    }
}
