use super::{
    cull::{CullContext, Culler},
    members::GroupMembers,
    nodes::NodeTree,
    skins::Skins,
    transforms::GroupTransforms,
    visibility::{ShownNode, Visibility},
};
use crate::plan::DrawLists;

pub(super) struct NodeGroup {
    pub members: GroupMembers,
    pub visibility: Visibility,
    pub transforms: GroupTransforms,
    pub skins: Skins,
    pub draw_lists: DrawLists,
    pub cost: usize,
    pub is_dissolved: bool,
}

impl NodeGroup {
    /// Each own node's location must name this group already, because skins find their bones by it.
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
