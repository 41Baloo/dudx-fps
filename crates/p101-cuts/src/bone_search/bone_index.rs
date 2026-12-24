use super::BindingKey;
use crate::{cut::CutError, engine_tree::EngineTree, walk::UnusedSkeletons};
use hashbrown::{HashMap, hash_map::Entry};
use p101_engine::abi::{Name, Node, Vtable};
use p101_hooks::{Address, Game, MemoryError};
use std::{ffi::c_char, ptr::null_mut};

/// The bone that the game would find for each name that an animation requests, null if there is
/// none. Names are compared by address, because the engine keeps equal ones only once.
#[derive(Default)]
pub(super) struct BoneIndex(HashMap<*const c_char, *mut Node>);

impl BoneIndex {
    const MAX_NODES: usize = 1 << 16;

    /// Searches a figure once, in the game's order, for all names that the animation requests.
    pub fn build(game: Game<'_>, key: &BindingKey) -> Result<Self, CutError> {
        let layout = &game.engine().controller_manager;
        let count = game.read_field(&layout.target_id_count, key.pose_binding)?;
        let first = game.read_field(&layout.target_ids, key.pose_binding)?;
        let mut target_ids = Vec::new();
        game.read_to_vec(first, count.into(), &mut target_ids)?;
        let names = target_ids.iter().map(|id| id.names[0]);
        let names = names.filter(|name| !name.is_null());
        let mut index = Self(names.map(|name| (name, null_mut())).collect());
        index.collect_bones(game, key.search_root)?;
        Ok(index)
    }

    /// Returns the bone, null if the figure has none of this name, or `None` if the game has to
    /// search itself: for a name that the animation does not request, and for a bone at or below a
    /// node with a hooked search, because only that hook can mark it.
    pub fn find(&self, name: *const c_char) -> Option<*mut Node> {
        self.0.get(&name).copied()
    }

    /// Finds the first bone of each name, and removes a name whose first bone is one with a hooked
    /// search or lies below one.
    fn collect_bones(&mut self, game: Game<'_>, search_root: *mut Node) -> Result<(), CutError> {
        let layout = &game.engine().node;
        let unsearchable_name = game.read_global(&layout.unsearchable_name)?;
        let mut pending = vec![(search_root, false)];
        let mut children = Vec::new();
        let mut node_count = 1;
        while let Some((object, is_below_hook)) = pending.pop() {
            let vtable = game.read_vtable(object)?;
            let is_hooked = UnusedSkeletons::is_search_hooked(vtable);
            let searches_children = is_hooked || Self::searches_children(game, vtable)?;
            if searches_children && Self::is_unsearchable(game, object, unsearchable_name)? {
                continue;
            }
            let runs_hook = is_below_hook || is_hooked;
            let name = game.read_field(&layout.name, object)?;
            if let Entry::Occupied(mut bone) = self.0.entry(name.cast_const().cast())
                && bone.get().is_null()
            {
                if runs_hook {
                    bone.remove();
                } else {
                    bone.insert(object);
                }
            }
            if searches_children {
                EngineTree::read_children(game, object, &mut children)?;
                node_count += children.len();
                if node_count > Self::MAX_NODES {
                    return Err(CutError::TooManyNodes);
                }
                pending.extend(children.iter().rev().map(|&child| (child, runs_hook)));
            }
        }
        Ok(())
    }

    /// Returns whether the game's search goes on to the children of an object with this vtable.
    /// Fails for one whose search we do not know, such as our hook.
    fn searches_children(game: Game<'_>, vtable: *mut Vtable<Node>) -> Result<bool, CutError> {
        let layout = &game.engine().node;
        let find = game.read_method(&layout.find_by_name.slot, vtable)?;
        if find == Address::from_ptr(layout.find_by_name.target.address()) {
            Ok(true)
        } else if find == Address::from_ptr(layout.find_self.address()) {
            Ok(false)
        } else {
            Err(CutError::UnknownVtable(Address::from_ptr(vtable)))
        }
    }

    /// Returns whether the game's search skips a node and all below it.
    fn is_unsearchable(
        game: Game<'_>,
        node: *mut Node,
        unsearchable_name: *mut Name,
    ) -> Result<bool, MemoryError> {
        if unsearchable_name.is_null() {
            return Ok(false);
        }
        let layout = &game.engine().node;
        let first = game.read_field(&layout.extra_data, node)?;
        for index in 0..game.read_field(&layout.extra_count, node)?.into() {
            let extra = game.read(first.wrapping_add(index))?;
            if game.read_field(&game.engine().extra_data.name, extra)? == unsearchable_name {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
