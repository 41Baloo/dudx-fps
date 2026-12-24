#[cfg(test)]
mod tests;

use crate::cut::{Cut, CutError};
use p101_engine::{
    Engine,
    abi::{Node, UpdateProcess},
};
use p101_hooks::{HookError, Live, Override, VtableCopy};
use std::sync::{
    OnceLock,
    atomic::{AtomicU32, Ordering::AcqRel},
};

static CUT: Cut = Cut::new("skipped walks");

static VTABLE: OnceLock<SkipVtable> = OnceLock::new();

/// The vtable of a figure that the engine's walk skips. The update of its model bounds, which
/// follows the own walk, does nothing either.
struct SkipVtable {
    engine: Live<Engine>,
    copy: &'static VtableCopy,
}

/// Makes the engine's walk skip a figure until dropped, and keeps the figure alive. Stays on the
/// game's thread, because only that one may delete a figure.
pub(super) struct SkipGuard {
    vtable: &'static SkipVtable,
    figure: *mut Node,
    reference_count: *mut u32,
}

impl SkipGuard {
    extern "system-unwind" fn skip_update(_: *mut Node, _: *mut UpdateProcess) {}

    extern "system-unwind" fn skip_update_model_bound(_: *mut Node) {}

    pub fn create_vtable(engine: Live<Engine>) -> Result<(), HookError> {
        let node = engine.map(|e| &e.node);
        let overrides = unsafe {
            [
                Override::new(node.map(|n| &n.update), Self::skip_update)?,
                Override::new(
                    node.map(|n| &n.update_model_bound),
                    Self::skip_update_model_bound,
                )?,
            ]
        };
        let copy = VtableCopy::new(engine, overrides)?;
        let _ = VTABLE.set(SkipVtable { engine, copy });
        Ok(())
    }

    /// Returns the guard, or `None` if the figure does not have the vtable of a plain node, for
    /// example because another guard holds it.
    ///
    /// # Safety
    /// The figure must be alive.
    pub unsafe fn new(figure: *mut Node) -> Option<Self> {
        let vtable = VTABLE.get()?;
        let reference_count = vtable.engine.node.reference_count.address_in(figure)?;
        unsafe { vtable.copy.install_on(figure) }.then(|| {
            unsafe { AtomicU32::from_ptr(reference_count) }.fetch_add(1, AcqRel);
            Self {
                vtable,
                figure,
                reference_count,
            }
        })
    }
}

impl Drop for SkipGuard {
    /// Gives the figure its own vtable back, and deletes the figure if nobody else holds it any
    /// more. Does neither and keeps the reference if another vtable has replaced ours, because the
    /// object may no longer be a figure.
    fn drop(&mut self) {
        let SkipVtable { engine, copy } = self.vtable;
        if !unsafe { copy.remove_from(self.figure) } {
            return CUT.log_failure(CutError::VtableReplaced);
        }
        if unsafe { AtomicU32::from_ptr(self.reference_count) }.fetch_sub(1, AcqRel) == 1 {
            let layout = &engine.node;
            let delete = layout.delete.address_in(layout.vtable.address());
            if let Some(delete) = delete.and_then(|delete| unsafe { delete.read() }) {
                unsafe { delete(self.figure) };
            }
        }
    }
}
