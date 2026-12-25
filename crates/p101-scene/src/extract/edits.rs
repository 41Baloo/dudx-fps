use crate::{
    extract::{ExtractError, edit_lock::EditLock, error::FrameError},
    world_split::WorldFallback,
};
use crossbeam_queue::ArrayQueue;
use p101_engine::{
    Engine,
    abi::{Node, Vtable},
};
use p101_hooks::{
    Address, Decision, Feature, GameMemory, HookError, HookSet, Live, MemoryError, Walker,
    hook_site,
};
use std::{
    ptr::null_mut,
    sync::{LazyLock, OnceLock},
};

pub(super) static SCENE_EDITS_FEATURE: Feature = Feature::new("scene edits");
/// An error means a child could not be read. A full queue means edits may be missing.
static EDITS: LazyLock<ArrayQueue<Result<Edit, MemoryError>>> =
    LazyLock::new(|| ArrayQueue::new(EditQueue::MAX_EDITS + 1));
pub(super) static LISTENER: OnceLock<EditListener> = OnceLock::new();

/// Called with the parent and the child before the game attaches or detaches the child, not told
/// which. Runs on the game's thread or a figure walker.
pub type EditListener = fn(Walker<'_>, *mut Node, *mut Node);

hook_site!(
    Attach(parent: *mut Node, child: *mut Node, fills_hole: u8),
    any before |parent, child, _| EditHooks::before_edit(parent, [Ok(child)]),
    after EditHooks::after_edit, closed EditHooks::wait_for_read,
);
hook_site!(
    SetAt(parent: *mut Node, out: *mut *mut Node, slot: u32, child: *mut Node) -> *mut *mut Node,
    any before |parent, _, slot, child| {
        EditHooks::before_edit(parent, [EditHooks::child_at(parent, slot), Ok(child)])
    },
    after EditHooks::after_edit, closed EditHooks::wait_for_read,
);
hook_site!(
    Detach(parent: *mut Node, out: *mut *mut Node, child: *mut Node) -> *mut *mut Node,
    any before |parent, _, child| EditHooks::before_edit(parent, [Ok(child)]),
    after EditHooks::after_edit, closed EditHooks::wait_for_read,
);
hook_site!(
    DetachAt(parent: *mut Node, out: *mut *mut Node, slot: u32) -> *mut *mut Node,
    any before |parent, _, slot| EditHooks::before_edit(parent, [EditHooks::child_at(parent, slot)]),
    after EditHooks::after_edit, closed EditHooks::wait_for_read,
);
hook_site!(
    SwitchDetach(parent: *mut Node, out: *mut *mut Node, child: *mut Node) -> *mut *mut Node,
    any before |parent, _, child| EditHooks::before_edit(parent, [Ok(child)]),
    after EditHooks::after_edit, closed EditHooks::wait_for_read,
);
hook_site!(
    SwitchDetachAt(parent: *mut Node, out: *mut *mut Node, slot: u32) -> *mut *mut Node,
    any before |parent, _, slot| EditHooks::before_edit(parent, [EditHooks::child_at(parent, slot)]),
    after EditHooks::after_edit, closed EditHooks::wait_for_read,
);
hook_site!(
    Reserve(parent: *mut Node, capacity: u32) -> u8,
    any before |parent, _| EditHooks::before_edit(parent, []),
    after EditHooks::after_edit, closed EditHooks::wait_for_read,
);

/// It does not say whether the game attaches or detaches the child.
#[derive(Clone, Copy)]
pub(crate) struct Edit {
    pub parent: Address,
    pub child: Address,
    pub is_on_other_thread: bool,
}

pub(crate) struct EditHooks;

impl EditHooks {
    pub fn add_hooks(engine: Live<Engine>, hooks: &mut HookSet) -> Result<(), HookError> {
        let mut hooks = hooks.for_feature(engine, &SCENE_EDITS_FEATURE);
        hooks.add(|e| &e.node.attach_child, Attach::site())?;
        hooks.add(|e| &e.node.set_child_at, SetAt::site())?;
        hooks.add(|e| &e.node.detach_child, Detach::site())?;
        hooks.add(|e| &e.node.detach_child_at, DetachAt::site())?;
        hooks.add(|e| &e.node.switch_detach, SwitchDetach::site())?;
        hooks.add(|e| &e.node.switch_detach_at, SwitchDetachAt::site())?;
        hooks.add(|e| &e.node.reserve_children, Reserve::site())
    }

    pub fn are_installed_in(
        game: GameMemory<'_>,
        vtable: *mut Vtable<Node>,
    ) -> Result<bool, MemoryError> {
        let layout = &game.engine().node;
        let detach = [Detach::site().address(), SwitchDetach::site().address()];
        let detach_at = [DetachAt::site().address(), SwitchDetachAt::site().address()];
        Ok(
            game.read_method(&layout.attach_child.slot, vtable)? == Attach::site().address()
                && game.read_method(&layout.set_child_at.slot, vtable)? == SetAt::site().address()
                && game.read_method(&layout.reserve_children.slot, vtable)?
                    == Reserve::site().address()
                && detach.contains(&game.read_method(&layout.detach_child.slot, vtable)?)
                && detach_at.contains(&game.read_method(&layout.detach_child_at.slot, vtable)?),
        )
    }

    fn before_edit<R: Copy, const N: usize>(
        parent: *mut Node,
        children: [Result<*mut Node, MemoryError>; N],
    ) -> Decision<bool, R> {
        let is_on_other_thread = Self::is_on_other_thread();
        if is_on_other_thread {
            EditLock::begin_edit();
        }
        for child in children {
            let _ = EDITS.push(child.map(|child| Edit {
                parent: Address::from_ptr(parent),
                child: Address::from_ptr(child),
                is_on_other_thread,
            }));
            if let (Some(listener), Ok(child)) = (LISTENER.get(), child)
                && !child.is_null()
            {
                Walker::try_with(|walker| listener(walker, parent, child));
            }
        }
        Decision::Forward(is_on_other_thread)
    }

    fn after_edit<R>(is_on_other_thread: bool, _: R) {
        if is_on_other_thread {
            EditLock::end_edit();
        }
    }

    fn wait_for_read() {
        if Self::is_on_other_thread() {
            EditLock::begin_edit();
            EditLock::end_edit();
        }
    }

    fn is_on_other_thread() -> bool {
        Walker::try_with(|_| ()).is_none()
    }

    fn child_at(parent: *mut Node, slot: u32) -> Result<*mut Node, MemoryError> {
        let Ok(slot) = u16::try_from(slot) else {
            return Ok(null_mut());
        };
        let game = unsafe { GameMemory::assume_unchanged() };
        let children = game.read_field(&game.engine().node.children, parent)?;
        game.read_child(&children, slot)
    }
}

pub(crate) struct EditQueue {
    hooks: &'static HookSet,
    pending: Option<Edit>,
}

impl EditQueue {
    const MAX_EDITS: usize = 1 << 16;

    /// Call it before the hooks are installed, so that no edit has to allocate the queue.
    pub fn new(hooks: &'static HookSet) -> Self {
        LazyLock::force(&EDITS);
        Self {
            hooks,
            pending: None,
        }
    }

    pub fn clear(&mut self) {
        self.pending = None;
        while EDITS.pop().is_some() {}
    }

    pub fn check(&self) -> Result<(), ExtractError> {
        if EDITS.is_full() {
            return Err(ExtractError::EditsMissed);
        }
        match self.hooks.foreign_function() {
            Some(found) => Err(ExtractError::HookReplaced(found)),
            None => Ok(()),
        }
    }

    /// Drops unrelated edits until the first tracked edit, which stays queued and fails the check.
    pub fn check_unedited(
        &mut self,
        is_tracked: impl Fn(Address) -> bool,
    ) -> Result<(), FrameError> {
        if EDITS.is_full() {
            return Err(ExtractError::EditsMissed.into());
        }
        while let Some(edit) = self.pop()? {
            if is_tracked(edit.parent) || is_tracked(edit.child) {
                self.pending = Some(edit);
                return Err(WorldFallback::EditPending.into());
            }
        }
        Ok(())
    }

    pub fn pop(&mut self) -> Result<Option<Edit>, MemoryError> {
        match self.pending.take() {
            Some(edit) => Ok(Some(edit)),
            None => EDITS.pop().transpose(),
        }
    }
}
