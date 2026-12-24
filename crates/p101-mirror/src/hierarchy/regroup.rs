use super::{
    Hierarchy, group::NodeGroup, members::GroupMembers, nodes::NodeLocation,
    ungrouped::UngroupedNodes,
};
use p101_scene::stream::NodeId;
use std::{mem::take, ops::Range};

impl Hierarchy {
    /// Puts new nodes and those of dissolved groups into groups again.
    ///
    /// Before that it dissolves more: each group in whose run a new node lies, and then, until nothing
    /// is left to dissolve, small groups beside a small gap and all groups from an ungrouped skin to
    /// the ones with its bones.
    pub(super) fn regroup(&mut self) {
        let added = take(&mut self.tree.added);
        if added.is_empty() && !self.has_dissolved_groups() {
            return;
        }
        for id in added {
            self.dissolve_group_around(id);
        }
        let ungrouped = loop {
            self.remove_dissolved_groups();
            let ungrouped = UngroupedNodes::new(&mut self.tree, &self.groups);
            self.dissolve_beside_small_gaps(&ungrouped);
            self.dissolve_between_skins_and_bones(&ungrouped);
            if !self.has_dissolved_groups() {
                break ungrouped;
            }
        };
        let mut groups = take(&mut self.groups).into_iter();
        for gap in &ungrouped.gaps {
            for part in ungrouped.split_gap(gap, &self.tree) {
                self.add_group(part, &ungrouped);
            }
            if let Some(group) = groups.next() {
                self.push_group(group);
            }
        }
    }

    fn has_dissolved_groups(&self) -> bool {
        self.groups.iter().any(|group| group.is_dissolved)
    }

    fn remove_dissolved_groups(&mut self) {
        for group in self.groups.extract_if(.., |group| group.is_dissolved) {
            for member in &group.members[group.members.own_range()] {
                if let Some(node) = self.tree.get_mut(member.id) {
                    node.location = NodeLocation::Ungrouped { index: 0 };
                }
            }
        }
        for (index, group) in self.groups.iter().enumerate() {
            self.index_by_key[group.members.key.index()] = index;
        }
    }

    /// Dissolves the group that would have this added subtree in the middle of its run.
    fn dissolve_group_around(&mut self, subtree_root: NodeId) {
        if !self.groups.is_empty()
            && self.tree.get(subtree_root).is_some()
            && let Some(next) = self.tree.next_after_subtree(subtree_root)
            && let NodeLocation::Group { key, entry } = self.tree[next].location
        {
            let group = &mut self.groups[self.index_by_key[key.index()]];
            group.is_dissolved |= entry != group.members.own_range().start;
        }
    }

    /// Lets a small gap merge with small groups beside it.
    fn dissolve_beside_small_gaps(&mut self, ungrouped: &UngroupedNodes) {
        for (gap_index, gap) in ungrouped.gaps.iter().enumerate() {
            if gap.is_empty() || ungrouped.cost(gap.clone()) >= UngroupedNodes::SMALL_GROUP_COST {
                continue;
            }
            let neighbors = gap_index.saturating_sub(1)..self.groups.len().min(gap_index + 1);
            for group in &mut self.groups[neighbors] {
                group.is_dissolved |= group.cost < UngroupedNodes::SMALL_GROUP_COST;
            }
        }
    }

    /// Lets one group take each ungrouped skin, its bones and all that lies between them. A bone
    /// above its skin needs nothing, because each group has copies of its ancestors.
    fn dissolve_between_skins_and_bones(&mut self, ungrouped: &UngroupedNodes) {
        for (gap_index, gap) in ungrouped.gaps.iter().enumerate() {
            for node in &ungrouped.nodes[gap.clone()] {
                let bones = self.tree[node.id].bones_and_root();
                for bone in bones.filter_map(|id| self.tree.get(id)) {
                    let between = self.groups_between(gap_index, bone.location, ungrouped);
                    if !between.is_empty() && !self.tree.ancestors(node.id).any(|id| id == bone.id)
                    {
                        for group in &mut self.groups[between] {
                            group.is_dissolved = true;
                        }
                    }
                }
            }
        }
    }

    /// Returns the groups from a gap up to the group or the gap of this location.
    fn groups_between(
        &self,
        gap_index: usize,
        location: NodeLocation,
        ungrouped: &UngroupedNodes,
    ) -> Range<usize> {
        match location {
            NodeLocation::Group { key, .. } => {
                let group_index = self.index_by_key[key.index()];
                gap_index.min(group_index)..gap_index.max(group_index + 1)
            }
            NodeLocation::Ungrouped { index } => {
                let other_gap_index = ungrouped.gap_of(index);
                gap_index.min(other_gap_index)..gap_index.max(other_gap_index)
            }
        }
    }

    fn add_group(&mut self, part: Range<usize>, ungrouped: &UngroupedNodes) {
        let members = GroupMembers::new(&ungrouped.nodes[part.clone()], &self.tree);
        let key = members.key;
        for entry in members.own_range() {
            self.tree[members[entry].id].location = NodeLocation::Group { key, entry };
        }
        self.push_group(NodeGroup::new(members, ungrouped.cost(part), &self.tree));
    }

    fn push_group(&mut self, group: NodeGroup) {
        let slot = group.members.key.index();
        if slot >= self.index_by_key.len() {
            self.index_by_key.resize(slot + 1, 0);
        }
        self.index_by_key[slot] = self.groups.len();
        self.groups.push(group);
    }
}

#[test]
fn edits_dissolve_only_groups_around_them() {
    use crate::transform::Transform;
    use p101_scene::stream::NodeKind;
    let id = |slot| NodeId::new(slot, 1);
    let regroup = |hierarchy: &mut Hierarchy| {
        let dissolved = hierarchy.groups.iter().filter(|group| group.is_dissolved);
        let dissolved_count = dissolved.count();
        hierarchy.regroup();
        let members = hierarchy.groups.iter().map(|group| &group.members);
        let runs = members.map(|it| (it.key.index(), it.own_range().len()));
        (dissolved_count, runs.collect())
    };
    let mut hierarchy = Hierarchy::default();
    hierarchy.create(id(0), NodeKind::Node);
    for slot in 1..1500 {
        hierarchy.create(id(slot), NodeKind::Node);
        hierarchy.attach(id(slot), id(0), slot as u16);
    }
    let runs = vec![(0, 512), (512, 512), (1024, 476)];
    assert_eq!(regroup(&mut hierarchy), (0, runs));
    for slot in 512..800 {
        hierarchy.destroy(id(slot));
    }
    let runs = vec![(0, 512), (800, 224), (1024, 476)];
    assert_eq!(regroup(&mut hierarchy), (1, runs));
    hierarchy.create(id(1500), NodeKind::Node);
    hierarchy.attach(id(1500), id(900), 0);
    hierarchy.set_local_transform(id(0), Transform::IDENTITY);
    hierarchy.edit_node(id(0)).is_hidden = true;
    let runs = vec![(0, 512), (800, 225), (1024, 476)];
    assert_eq!(regroup(&mut hierarchy), (0, runs));
    for slot in 1024..1300 {
        hierarchy.destroy(id(slot));
    }
    let runs = vec![(0, 512), (800, 425)];
    assert_eq!(regroup(&mut hierarchy), (1, runs));
}
