use super::SceneTree;
use std::sync::atomic::{AtomicU64, Ordering::Release};
use thunderdome::Index;

static BONE_CHANGE_COUNTERS: [AtomicU64; SceneTree::MAX_NODES] =
    [const { AtomicU64::new(0) }; SceneTree::MAX_NODES];

impl SceneTree {
    /// Advances when the node or a bone of its skin is removed or changes `is_in_skin_bounds`.
    pub fn bone_change_counter(index: Index) -> &'static AtomicU64 {
        &BONE_CHANGE_COUNTERS[index.slot() as usize]
    }

    pub fn count_bone_change(bone: Index, skin_root: Option<Index>) {
        for changed in std::iter::once(bone).chain(skin_root) {
            Self::bone_change_counter(changed).fetch_add(1, Release);
        }
    }
}
