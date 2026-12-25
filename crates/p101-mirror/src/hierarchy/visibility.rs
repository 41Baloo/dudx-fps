use super::{cull::CullContext, members::GroupMembers, nodes::NodeTree};
use crate::plan::FallbackReasons;
use p101_scene::stream::{FigureVisibility, NodeId, NodeKind};

#[derive(Default)]
pub(super) struct Visibility {
    world_root: Option<NodeId>,
    pub shown: Vec<ShownNode>,
}

pub(super) struct ShownNode {
    pub entry: usize,
    pub reasons: FallbackReasons,
}

impl Visibility {
    pub fn invalidate(&mut self) {
        self.world_root = None;
    }

    pub fn update(&mut self, members: &GroupMembers, context: &CullContext<'_>) {
        let (tree, world_root) = (context.tree, context.frame.world_root);
        if self.world_root.replace(world_root) == Some(world_root) {
            return;
        }
        self.shown.clear();
        let reasons = Self::find_fallbacks(members, tree);
        let mut shows_children = vec![false; members.len()];
        for (entry, (member, reasons)) in members.iter().zip(reasons).enumerate() {
            let is_in_shown_parent = member
                .parent_entry
                .is_some_and(|parent| shows_children[parent]);
            if !is_in_shown_parent && member.id != world_root {
                continue;
            }
            let node = &tree[member.id];
            let can_draw = reasons.is_empty();
            if node.is_hidden_or_faded() && (can_draw || member.unit_entry != entry) {
                continue;
            }
            shows_children[entry] = can_draw && node.kind != NodeKind::ParticleSystem;
            let has_draws = node.mesh.is_some() || node.kind == NodeKind::ParticleSystem;
            if (has_draws || !can_draw) && members.own_range().contains(&entry) {
                self.shown.push(ShownNode { entry, reasons });
            }
        }
    }

    fn find_fallbacks(members: &GroupMembers, tree: &NodeTree) -> Vec<FallbackReasons> {
        let reasons = members.iter().enumerate().map(|(entry, member)| {
            let is_inside_unit = member.unit_entry != entry;
            tree[member.id].fallback_reasons(is_inside_unit)
        });
        let mut reasons: Vec<_> = reasons.collect();
        for (figure_root, member) in members.iter().enumerate() {
            if tree[member.id].figure_visibility != FigureVisibility::DrawnByGame {
                continue;
            }
            let figure = members.subtrees.range(figure_root);
            let has_bone_in_figure = |&entry: &usize| {
                let bones = tree[members[entry].id].bones_and_root();
                let mut entries = bones.filter_map(|bone| members.find(tree, bone));
                entries.any(|bone| figure.contains(&bone))
            };
            let outside = members.own_range().filter(|entry| !figure.contains(entry));
            for entry in outside.filter(has_bone_in_figure) {
                reasons[entry] |= FallbackReasons::MISSING_FIGURE_VISIBILITY;
            }
        }
        reasons
    }
}
