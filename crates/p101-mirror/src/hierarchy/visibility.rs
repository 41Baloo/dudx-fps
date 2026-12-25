use super::{cull::CullContext, members::GroupMembers, nodes::NodeTree};
use crate::plan::FallbackReasons;
use p101_scene::stream::{FigureVisibility, NodeId, NodeKind};

/// What a group shows to a camera that sees everything.
#[derive(Default)]
pub(super) struct Visibility {
    /// The root for which this was computed, or `None` if something has changed since.
    world_root: Option<NodeId>,
    pub shown: Vec<ShownNode>,
}

/// A mesh or particle system for us to draw, or any node that the game has to draw.
pub(super) struct ShownNode {
    pub entry: usize,
    /// Why the game has to draw it, or empty.
    pub reasons: FallbackReasons,
}

impl Visibility {
    pub fn invalidate(&mut self) {
        self.world_root = None;
    }

    /// Lists what is shown below the world's root, if anything has changed.
    ///
    /// What we cannot draw is listed even if it is hidden itself, so that the game has it before it is
    /// shown. Only a hidden part of a unit is left out, and is no reason to leave the unit to the game.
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

    /// Returns for each member why the game has to draw it. A figure of unknown visibility goes to the
    /// game together with the skins outside of it that use its bones.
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
