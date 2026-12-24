//! The counters that tell meshes with a skin of changes to their bones.

use super::SceneTree;
use std::sync::atomic::{AtomicU64, Ordering::Release};
use thunderdome::Index;

/// One for each slot of the tree. A static, because the change detectors of meshes keep references.
static BONE_CHANGE_COUNTERS: [AtomicU64; SceneTree::MAX_NODES] =
    [const { AtomicU64::new(0) }; SceneTree::MAX_NODES];

impl SceneTree {
    /// Returns the counter that advances when the node, or a bone whose skin root it is, is removed, or
    /// starts or stops counting for the bounds of its skin.
    pub fn bone_change_counter(index: Index) -> &'static AtomicU64 {
        &BONE_CHANGE_COUNTERS[index.slot() as usize]
    }

    pub fn count_bone_change(bone: Index, skin_root: Option<Index>) {
        for changed in std::iter::once(bone).chain(skin_root) {
            Self::bone_change_counter(changed).fetch_add(1, Release);
        }
    }
}
