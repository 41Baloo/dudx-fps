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

/// What a [`VtableCopy`] holds in place of one method of the node class. The class's own vtable stays
/// as it is.
pub struct Override(Patch);

impl Override {
    /// Makes one that holds a hook, which forwards to what the class's own vtable holds at each call.
    ///
    /// # Panics
    /// If the site is already bound.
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

    /// Makes one that holds another function.
    ///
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

/// All vtable copies. They lie in one array, so the address of a vtable tells whether it is a copy.
static COPIES: [OnceLock<VtableCopy>; 64] = [const { OnceLock::new() }; 64];

/// A copy of the node class's vtable with some methods overridden, for any number of chosen nodes.
/// What a [`HookSet`] hooks in the class's own vtable is hooked here too, except where a method is
/// overridden. Another add-on has to do that itself, with the list in
/// [`ClientChanges`](super::ClientChanges).
pub struct VtableCopy {
    pub(super) class_vtable: Address,
    /// The word before the vtable, where the compiler puts the class's type information, then the
    /// methods.
    words: [AtomicUsize; 1 + Node::METHOD_COUNT],
}

impl VtableCopy {
    /// Copies the vtable of the node class for the life of the process, and puts the overrides into the
    /// copy. Fails if an overridden method is hooked already, by another add-on or by a [`HookSet`]. The
    /// class may still be hooked later.
    ///
    /// # Panics
    /// If there is no room for another copy, or an override is for a method of another vtable.
    pub fn new<const N: usize>(
        engine: Live<Engine>,
        overrides: [Override; N],
    ) -> Result<&'static Self, HookError> {
        unsafe { Self::copy(Address::from_ptr(engine.node.vtable.address()), overrides) }
    }

    /// # Safety
    /// A vtable with as many methods as that of a node, and the word before it, must lie there and stay
    /// mapped while this runs.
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

    /// Returns this copy's entry for a slot of the class's vtable, or `None` if the slot lies outside of
    /// that vtable.
    fn entry(&self, slot: Address) -> Option<&AtomicUsize> {
        let bytes = slot.raw().wrapping_sub(self.class_vtable.raw());
        self.words[1..].get(bytes / size_of::<usize>())
    }

    /// Applies the patch of a class's vtable to all copies of that vtable too, except where a method is
    /// overridden.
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

    /// Gives the object this copy if it has the class's own vtable, and returns whether it had.
    ///
    /// # Safety
    /// The object must be live.
    pub unsafe fn install_on(&self, object: *mut Node) -> bool {
        unsafe { Self::exchange(object, self.class_vtable, Address::from_ptr(self.vtable())) }
    }

    /// Gives the object the class's own vtable back if it has this copy, and returns whether it had.
    ///
    /// # Safety
    /// The object must be live.
    pub unsafe fn remove_from(&self, object: *mut Node) -> bool {
        unsafe { Self::exchange(object, Address::from_ptr(self.vtable()), self.class_vtable) }
    }

    /// Changes the vtable of the object only if it is `from`, and returns whether it was.
    ///
    /// # Safety
    /// The object must be live, and `to` must fit it if it has `from`.
    unsafe fn exchange(object: *mut Node, from: Address, to: Address) -> bool {
        let slot = unsafe { PointerSlot::<*mut Vtable<Node>>::new(Address::from_ptr(object)) };
        slot.is_ok_and(|slot| unsafe { slot.compare_exchange(from, to) }.is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Decision, Shutdown,
        hook::test_vtable::{FEATURE, TestMethod, TestVtable, add_one},
        testing::TestProcess,
    };

    crate::hook_site!(ReplaceZero(value: u32) -> u32, any before replace_zero);
    crate::hook_site!(ClassHook(value: u32) -> u32, any before add_200);

    fn replace_zero(value: u32) -> Decision<(), u32> {
        match value {
            0 => Decision::Replace(100),
            _ => Decision::Forward(()),
        }
    }

    fn add_200(value: u32) -> Decision<(), u32> {
        Decision::Replace(value + 200)
    }

    /// Copies the vtable that begins at slot 1, because the word before it is copied too, and
    /// overrides its first method.
    fn copy_with(
        vtable: &TestVtable,
        replacement: TestMethod,
    ) -> Result<&'static VtableCopy, HookError> {
        let slot = vtable.slot(1);
        unsafe {
            let first_method = Override(Patch::new(slot, add_one, replacement));
            VtableCopy::copy(slot.address(), [first_method])
        }
    }

    fn call(object: *mut Node) -> [u32; 3] {
        [(0, 0), (0, 5), (1, 0)].map(|(method, value)| {
            let method = unsafe { (*object.cast::<*const TestMethod>()).add(method).read() };
            unsafe { method(value) }
        })
    }

    #[test]
    fn copy_has_overrides_and_class_hooks() {
        TestProcess::run(|| {
            let methods = TestVtable::new(&[add_one, add_one, add_one]);
            let in_vtable = Original::InVtable(methods.slot(1));
            ReplaceZero::site().set_binding(in_vtable, &FEATURE);
            let class_hooks = methods.bind(ClassHook::site(), &[1, 2]);
            let class_vtable: *mut Vtable<Node> = methods.slot(1).address().as_mut_ptr();
            let copy = copy_with(&methods, ReplaceZero::site().replacement).unwrap();

            let mut object = class_vtable;
            let object: *mut Node = (&raw mut object).cast();
            let vtable_of = |object: *mut Node| unsafe { *object.cast::<*mut Vtable<Node>>() };
            assert!(unsafe { copy.install_on(object) });
            assert!(!unsafe { copy.install_on(object) });
            assert_eq!(vtable_of(object), copy.vtable());
            for vtable in [copy.vtable(), class_vtable] {
                assert_eq!(VtableCopy::class_vtable(vtable), class_vtable);
            }
            assert_eq!(call(object), [100, 6, 1]);
            class_hooks.install().unwrap();
            assert_eq!(call(object), [100, 205, 200]);
            let copy_of_hooked_class = copy_with(&methods, add_one);
            assert!(matches!(
                copy_of_hooked_class,
                Err(HookError::UnexpectedPointer { .. })
            ));
            Shutdown::request("the test");
            assert_eq!(call(object), [1, 6, 1]);

            assert!(unsafe { copy.remove_from(object) });
            assert!(!unsafe { copy.remove_from(object) });
            assert_eq!(vtable_of(object), class_vtable);
        });
    }
}
