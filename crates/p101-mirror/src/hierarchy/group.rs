use super::{
    cull::{CullContext, Culler},
    members::GroupMembers,
    nodes::NodeTree,
    skins::Skins,
    transforms::GroupTransforms,
    visibility::{ShownNode, Visibility},
};
use crate::plan::DrawLists;

/// Nodes that one thread updates and culls.
pub(super) struct NodeGroup {
    pub members: GroupMembers,
    pub visibility: Visibility,
    pub transforms: GroupTransforms,
    pub skins: Skins,
    pub draw_lists: DrawLists,
    /// Its work in a frame: one for each own node and one for each bone matrix.
    pub cost: usize,
    /// Whether the next regroup removes it and puts its nodes into new groups.
    pub is_dissolved: bool,
}

impl NodeGroup {
    /// The location of each own node has to name this group already, because skins find their bones by
    /// it.
    pub fn new(members: GroupMembers, cost: usize, tree: &NodeTree) -> Self {
        Self {
            visibility: Visibility::default(),
            transforms: GroupTransforms::new(&members, tree),
            skins: Skins::new(&members, tree),
            draw_lists: DrawLists::default(),
            cost,
            is_dissolved: false,
            members,
        }
    }

    /// Updates what is stale and lists what the group draws in this frame.
    pub fn update_and_cull(&mut self, context: &CullContext<'_>) {
        self.visibility.update(&self.members, context);
        self.transforms.update(&self.members, &self.skins);
        self.draw_lists.clear();
        let mut culler = Culler {
            context,
            members: &self.members,
            transforms: &self.transforms,
            skins: &self.skins,
            lists: &mut self.draw_lists,
        };
        let unit_of = |node: &ShownNode| self.members[node.entry].unit_entry;
        let shown = &self.visibility.shown;
        for unit in shown.chunk_by(|a, b| unit_of(a) == unit_of(b)) {
            culler.cull_unit(unit);
        }
    }
}
