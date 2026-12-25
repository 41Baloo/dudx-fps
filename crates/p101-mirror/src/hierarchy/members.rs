use super::{
    nodes::{NodeLocation, NodeTree},
    ungrouped::UngroupedNode,
};
use p101_scene::stream::NodeId;
use std::{
    iter::successors,
    ops::{Deref, Range},
};

pub(super) struct GroupMember {
    pub id: NodeId,
    pub parent_entry: Option<usize>,
    pub unit_entry: usize,
}

pub(super) struct GroupMembers {
    pub key: NodeId,
    members: Vec<GroupMember>,
    pub subtrees: Subtrees,
    ancestor_count: usize,
}

impl Deref for GroupMembers {
    type Target = [GroupMember];

    fn deref(&self) -> &[GroupMember] {
        &self.members
    }
}

impl GroupMembers {
    pub fn new(own_nodes: &[UngroupedNode], tree: &NodeTree) -> Self {
        let key = own_nodes[0].id;
        let mut ids: Vec<_> = tree.ancestors(key).collect();
        ids.reverse();
        let ancestor_count = ids.len();
        ids.extend(own_nodes.iter().map(|node| node.id));
        let mut members: Vec<GroupMember> = Vec::with_capacity(ids.len());
        for (entry, id) in ids.into_iter().enumerate() {
            let parent_entry = tree[id].parent().and_then(|parent| {
                let mut path =
                    successors(entry.checked_sub(1), |&entry| members[entry].parent_entry);
                path.find(|&entry| members[entry].id == parent)
            });
            let is_unit_or_below = |entry: usize| {
                let member = &members[entry];
                member.unit_entry != entry || tree[member.id].is_subtree_unit()
            };
            let unit_entry = match parent_entry {
                Some(parent) if is_unit_or_below(parent) => members[parent].unit_entry,
                _ => entry,
            };
            members.push(GroupMember {
                id,
                parent_entry,
                unit_entry,
            });
        }
        Self {
            key,
            subtrees: Subtrees::new(members.iter().map(|member| member.parent_entry)),
            members,
            ancestor_count,
        }
    }

    pub fn own_range(&self) -> Range<usize> {
        self.ancestor_count..self.members.len()
    }

    pub fn find(&self, tree: &NodeTree, id: NodeId) -> Option<usize> {
        match tree.get(id)?.location {
            NodeLocation::Group { key, entry } if key == self.key => Some(entry),
            _ => {
                let mut ancestors = self.members[..self.ancestor_count].iter();
                ancestors.position(|ancestor| ancestor.id == id)
            }
        }
    }
}

/// The end of each node's subtree in a list that is in traversal order.
#[derive(Default)]
pub(super) struct Subtrees(Vec<usize>);

impl Subtrees {
    pub fn new(
        parents: impl DoubleEndedIterator<Item = Option<usize>> + ExactSizeIterator,
    ) -> Self {
        let mut ends: Vec<_> = (1..=parents.len()).collect();
        for (index, parent) in parents.enumerate().rev() {
            if let Some(parent) = parent {
                ends[parent] = ends[parent].max(ends[index]);
            }
        }
        Self(ends)
    }

    pub fn range(&self, root: usize) -> Range<usize> {
        root..self.0[root]
    }
}
