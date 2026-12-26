//! Scene order is that of the engine's cull: depth first, the children of a node by their slots.

use super::{Place, Role, SceneTracker, SceneTree, SceneView, Units};
use crate::{
    extract::{ExtractError, error::FrameError},
    world_split::WorldFallback,
};
use p101_engine::abi::Node;
use thunderdome::Index;

#[derive(Clone, Copy)]
struct GameSubtree {
    unit: Option<Index>,
    place: Place,
    game_node: *mut Node,
}

pub(crate) struct GameUnits {
    /// May hold stale entries, like `unsorted`: units that are gone or ours by now.
    sorted: Vec<GameSubtree>,
    unsorted: Vec<GameSubtree>,
    stale_count: usize,
    in_view: Vec<GameSubtree>,
    unread_children: Vec<GameSubtree>,
    pub subtrees: Vec<*mut Node>,
}

impl GameUnits {
    const MAX_UNREAD_CHILDREN: usize = 1 << 11;
    const MAX_SUBTREES: usize = Units::MAX_UNITS + Self::MAX_UNREAD_CHILDREN;
    const PREFETCH_DISTANCE: usize = 16;

    pub(super) fn new() -> Self {
        Self {
            sorted: Vec::with_capacity(Units::MAX_UNITS),
            unsorted: Vec::with_capacity(Units::MAX_UNITS),
            stale_count: 0,
            in_view: Vec::with_capacity(Self::MAX_SUBTREES),
            unread_children: Vec::with_capacity(Self::MAX_UNREAD_CHILDREN),
            subtrees: Vec::with_capacity(Self::MAX_SUBTREES),
        }
    }

    pub(super) fn clear(&mut self) {
        self.sorted.clear();
        self.unsorted.clear();
        self.stale_count = 0;
    }

    pub fn len(&self) -> usize {
        self.sorted.len() + self.unsorted.len() - self.stale_count
    }

    pub(super) fn add(&mut self, tree: &SceneTree, unit: Index, place: Place) {
        self.drop_stale_entries(tree);
        self.unsorted.push(GameSubtree {
            unit: Some(unit),
            place,
            game_node: tree.nodes[unit].game_node,
        });
    }

    pub(super) fn count_stale_entry(&mut self) {
        self.stale_count += 1;
    }

    pub(super) fn drop_stale_entries(&mut self, tree: &SceneTree) {
        if std::mem::take(&mut self.stale_count) == 0 {
            return;
        }
        let is_with_game = |entry: &GameSubtree| {
            let node = entry.unit.and_then(|unit| tree.nodes.get(unit));
            node.is_some_and(|node| !node.is_our_unit())
        };
        self.sorted.retain(is_with_game);
        self.unsorted.retain(is_with_game);
    }

    fn insert_in_order(tree: &SceneTree, list: &mut Vec<GameSubtree>, new: &mut [GameSubtree]) {
        let order = |a: &GameSubtree, b: &GameSubtree| tree.scene_order(a.place, b.place);
        new.sort_unstable_by(order);
        let mut end = list.len();
        list.extend_from_slice(new);
        for (new_before, subtree) in new.iter().enumerate().rev() {
            let place = list[..end].partition_point(|other| order(other, subtree).is_lt());
            list.copy_within(place..end, place + new_before + 1);
            list[place + new_before] = *subtree;
            end = place;
        }
    }
}

impl SceneTracker {
    /// The update must have removed the detached units, which have no place.
    pub fn sort_new_units(&mut self) -> Result<(), WorldFallback> {
        let units = &mut self.units.game_units;
        units.drop_stale_entries(&self.tree);
        let waiting = (units.unsorted.len()).saturating_sub(Units::MAX_SORTED_PER_FRAME);
        let new = &mut units.unsorted[waiting..];
        GameUnits::insert_in_order(&self.tree, &mut units.sorted, new);
        units.unsorted.truncate(waiting);
        if waiting > 0 {
            return Err(WorldFallback::TooManyNewUnits);
        }
        Ok(())
    }

    /// Call it after the game has updated the scene.
    pub fn collect_game_subtrees(&mut self, view: SceneView<'_>) -> Result<(), FrameError> {
        self.tree.begin_check_round(view.game)?;
        self.collect_units_in_view(view)?;
        self.collect_unread_children(view)?;
        let units = &mut self.units.game_units;
        GameUnits::insert_in_order(&self.tree, &mut units.in_view, &mut units.unread_children);
        units.subtrees.clear();
        for subtree in &units.in_view {
            if let Some(unit) = subtree.unit {
                if !self.tree.is_reached_by_cull(view, unit)? {
                    continue;
                }
                self.tree.check_place(view.game, unit)?;
                let waiting_meshes = &mut self.waiting_meshes;
                self.tree.queue_waiting_for_shader(unit, waiting_meshes);
            }
            units.subtrees.push(subtree.game_node);
        }
        Ok(())
    }

    fn collect_units_in_view(&mut self, view: SceneView<'_>) -> Result<(), ExtractError> {
        let (game, units) = (view.game, &mut self.units.game_units);
        let layout = &game.engine().node;
        units.in_view.clear();
        for (position, unit) in units.sorted.iter().enumerate() {
            if let Some(ahead) = units.sorted.get(position + GameUnits::PREFETCH_DISTANCE) {
                game.prefetch_field(&layout.flags, ahead.game_node);
                game.prefetch_field(&layout.world_bound, ahead.game_node);
            }
            if view.visible_bound(unit.game_node)?.is_some() {
                units.in_view.push(*unit);
                game.prefetch_vtable(unit.game_node);
                self.tree.prefetch(game, unit.place.parent);
            }
        }
        Ok(())
    }

    fn collect_unread_children(&mut self, view: SceneView<'_>) -> Result<(), FrameError> {
        self.units.game_units.unread_children.clear();
        for index in 0..self.tree.edited_parents.len() {
            self.collect_unread_children_of(view, self.tree.edited_parents[index])?;
        }
        for index in 0..self.tree.new_parents.len() {
            self.collect_unread_children_of(view, self.tree.new_parents[index])?;
        }
        Ok(())
    }

    fn collect_unread_children_of(
        &mut self,
        view: SceneView<'_>,
        parent: Index,
    ) -> Result<(), FrameError> {
        let (game, tree) = (view.game, &mut self.tree);
        let units = &mut self.units.game_units;
        let node = tree.nodes.get(parent);
        let is_outside_unit = node.is_some_and(|node| node.role == Role::OutsideUnit);
        if !is_outside_unit || !tree.is_entered_by_cull(view, parent)? {
            return Ok(());
        }
        let children = tree.read_children(game, parent)?;
        if children.non_null_count == tree.nodes[parent].child_count {
            return Ok(());
        }
        for slot in 0..children.len {
            let game_node = game.read_child(&children, slot)?;
            let place = Place { parent, slot };
            if !game_node.is_null()
                && !tree.is_child_at(game_node, place)
                && view.visible_bound(game_node)?.is_some()
            {
                units.unread_children.push(GameSubtree {
                    unit: None,
                    place,
                    game_node,
                });
                if units.unread_children.len() == GameUnits::MAX_UNREAD_CHILDREN {
                    return Err(WorldFallback::TooManyUnreadNodes.into());
                }
            }
        }
        Ok(())
    }
}
