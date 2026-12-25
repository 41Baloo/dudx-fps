use super::{HookError, HookSet, HookSite, Patch, PointerSlot, site::Original};
use crate::{Address, Feature, Live};
use p101_engine::{
    Engine, Method,
    abi::{Node, Vtable},
};
use std::sync::{
    OnceLock,
    atomic::{
        AtomicUsize,
        Ordering::{Acquire, Relaxed, SeqCst},
        fence,
    },
};

pub struct Override(Patch);

impl Override {
    /// Forwards to what the class's own vtable holds at each call. Panics if the site is bound.
    pub fn hook<F: Copy + 'static>(
        engine: Live<Engine>,
        select: impl FnOnce(&Engine) -> &Method<Node, F>,
        site: &'static HookSite<F>,
        feature: &'static Feature,
    ) -> Result<Self, HookError> {
        let method = engine.map(select);
        site.set_binding(Original::InVtable(method.slots()?[0]), feature);
        unsafe { Self::new(method, site.replacement) }
    }

    /// # Safety
    /// The function must work for every caller of the method.
    pub unsafe fn new<F: Copy>(
        method: Live<Method<Node, F>>,
        replacement: F,
    ) -> Result<Self, HookError> {
        let slot = method.slots()?[0];
        let patch = unsafe { Patch::new(slot, method.original(), replacement) };
        Ok(Self(patch))
    }
}

/// All copies lie in this array, so the address of a vtable tells whether it is a copy.
static COPIES: [OnceLock<VtableCopy>; 64] = [const { OnceLock::new() }; 64];

/// A [`HookSet`] hooks a method of the class's own vtable in the copies too, unless overridden.
pub struct VtableCopy {
    pub(super) class_vtable: Address,
    /// The word before the vtable, which points to the class's type information, then the methods.
    words: [AtomicUsize; 1 + Node::METHOD_COUNT],
}

impl VtableCopy {
    /// Panics if there is no room for a copy or an override is for a method of another vtable.
    pub fn new<const N: usize>(
        engine: Live<Engine>,
        overrides: [Override; N],
    ) -> Result<&'static Self, HookError> {
        unsafe { Self::copy(Address::from_ptr(engine.node.vtable.address()), overrides) }
    }

    /// # Safety
    /// A vtable of a node's size and the word before it must lie there and stay mapped meanwhile.
    unsafe fn copy<const N: usize>(
        class_vtable: Address,
        overrides: [Override; N],
    ) -> Result<&'static Self, HookError> {
        let first_word = class_vtable.as_ptr::<usize>().wrapping_sub(1);
        let class_words = first_word.cast::<[AtomicUsize; 1 + Node::METHOD_COUNT]>();
        let _lock = HookSet::lock_installed();
        let words = unsafe { &*class_words }
            .each_ref()
            .map(|word| AtomicUsize::new(word.load(Relaxed)));
        fence(Acquire);
        let copy = Self {
            class_vtable,
            words,
        };
        for Override(patch) in overrides {
            patch.check()?;
            let entry = copy.entry(patch.slot.address());
            let entry = entry.expect("an override is for a method of the copied vtable");
            entry.store(patch.replacement.raw(), SeqCst);
        }
        let free = COPIES.iter().find(|place| place.get().is_none());
        let free = free.expect("there is room for every vtable copy");
        Ok(free.get_or_init(|| copy))
    }

    fn entry(&self, slot: Address) -> Option<&AtomicUsize> {
        let bytes = slot.raw().wrapping_sub(self.class_vtable.raw());
        self.words[1..].get(bytes / size_of::<usize>())
    }

    pub(super) fn apply_to_all(patch: Patch) {
        let (original, replacement) = (patch.original.raw(), patch.replacement.raw());
        for copy in Self::all() {
            if let Some(entry) = copy.entry(patch.slot.address()) {
                let _ = entry.compare_exchange(original, replacement, SeqCst, SeqCst);
            }
        }
    }

    pub(super) fn all() -> impl Iterator<Item = &'static Self> {
        COPIES.iter().map_while(OnceLock::get)
    }

    /// Returns the class's own vtable for one of our copies, and any other vtable unchanged.
    pub fn class_vtable<T>(vtable: *mut Vtable<T>) -> *mut Vtable<T> {
        let bytes = vtable.addr().wrapping_sub(COPIES.as_ptr().addr());
        let copy = COPIES.get(bytes / size_of::<OnceLock<Self>>());
        let copy = copy.and_then(OnceLock::get);
        copy.map_or(vtable, |copy| copy.class_vtable.as_mut_ptr())
    }

    pub fn vtable(&self) -> *mut Vtable<Node> {
        Address::from_ptr(self.words[1..].as_ptr()).as_mut_ptr()
    }

    /// Only if the object has the class's own vtable. Returns whether it had.
    ///
    /// # Safety
    /// The object must be live.
    pub unsafe fn install_on(&self, object: *mut Node) -> bool {
        unsafe { Self::exchange(object, self.class_vtable, Address::from_ptr(self.vtable())) }
    }

    /// Only if the object has this copy. Returns whether it had.
    ///
    /// # Safety
    /// The object must be live.
    pub unsafe fn remove_from(&self, object: *mut Node) -> bool {
        unsafe { Self::exchange(object, Address::from_ptr(self.vtable()), self.class_vtable) }
    }

    /// # Safety
    /// The object must be live, and `to` must fit it if it has `from`.
    unsafe fn exchange(object: *mut Node, from: Address, to: Address) -> bool {
        let slot = unsafe { PointerSlot::<*mut Vtable<Node>>::new(Address::from_ptr(object)) };
        slot.is_ok_and(|slot| unsafe { slot.compare_exchange(from, to) }.is_ok())
    }
}
