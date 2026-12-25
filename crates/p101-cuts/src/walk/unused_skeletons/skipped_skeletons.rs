use super::skeleton_scan::UnusedSkeleton;
use crate::{cut::CutError, frame_counter::FrameCounter};
use hashbrown::HashMap;
use p101_engine::abi::Node;
use p101_hooks::{Address, Walker};
use std::sync::{LazyLock, PoisonError, RwLock, RwLockWriteGuard};

static SKIPPED: LazyLock<RwLock<SkippedSkeletons>> = LazyLock::new(RwLock::default);

#[derive(Default)]
pub(super) struct SkippedSkeletons {
    /// By root.
    skeletons: HashMap<Address, SkippedSkeleton>,
    /// By figure: the frame from which its skeletons are walked again.
    expiry: HashMap<Address, u64>,
}

struct SkippedSkeleton {
    figure: Address,
    hidden_by: Address,
}

impl SkippedSkeletons {
    /// At most one figure is scanned per frame. Allow time to revisit the whole crowd.
    const MAX_SCAN_AGE: u64 = 2000;

    pub fn is_skipped(walker: Walker<'_>, root: *mut Node) -> Result<bool, CutError> {
        let skipped = SKIPPED.read().unwrap_or_else(PoisonError::into_inner);
        let Some(skeleton) = skipped.skeletons.get(&Address::from_ptr(root)) else {
            return Ok(false);
        };
        let expiry = skipped.expiry.get(&skeleton.figure);
        if expiry.is_none_or(|&expiry| expiry <= FrameCounter::current()) {
            return Ok(false);
        }
        let hidden_by = skeleton.hidden_by.as_mut_ptr();
        let flags = walker.read_field(&walker.engine().node.flags, hidden_by)?;
        Ok(flags & Node::HIDDEN != 0)
    }

    pub fn lock() -> RwLockWriteGuard<'static, Self> {
        SKIPPED.write().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn resume(&mut self, root: *mut Node) {
        self.skeletons.remove(&Address::from_ptr(root));
    }

    pub fn resume_skeletons_of(&mut self, figure: *mut Node) {
        self.expiry.remove(&Address::from_ptr(figure));
    }

    /// Resume the figure's earlier skeletons first, or they stay skipped too.
    pub fn skip(&mut self, figure: *mut Node, skeletons: impl Iterator<Item = UnusedSkeleton>) {
        let (figure, frame) = (Address::from_ptr(figure), FrameCounter::current());
        self.expiry.retain(|_, expiry| *expiry > frame);
        self.skeletons
            .retain(|_, skeleton| self.expiry.contains_key(&skeleton.figure));
        self.expiry.insert(figure, frame + Self::MAX_SCAN_AGE);
        self.skeletons.extend(skeletons.map(|skeleton| {
            let hidden_by = Address::from_ptr(skeleton.hidden_by);
            let skipped = SkippedSkeleton { figure, hidden_by };
            (Address::from_ptr(skeleton.root), skipped)
        }));
    }
}
