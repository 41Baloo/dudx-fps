use super::HookError;
use crate::{Address, FunctionAddress, GameMemory, Live};
use p101_engine::Method;
use std::{
    marker::PhantomData,
    mem::transmute_copy,
    sync::{
        Mutex, PoisonError,
        atomic::{
            AtomicPtr,
            Ordering::{Acquire, Relaxed, SeqCst},
            fence,
        },
    },
};
use windows::Win32::System::Memory::{
    PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_READWRITE,
};

/// A place that holds a pointer of type `P`: a method in a vtable, or the vtable of an object.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PointerSlot<P> {
    address: Address,
    holds: PhantomData<fn() -> P>,
}

impl<P: Copy> PointerSlot<P> {
    /// Returns the slot at this address, or an error if that is null or not aligned.
    ///
    /// # Safety
    /// Any other address must hold a `P`, stay mapped and permit atomic accesses for as long as the
    /// slot or a copy of it is used.
    pub unsafe fn new(address: Address) -> Result<Self, HookError> {
        const { assert!(size_of::<P>() == size_of::<usize>()) }
        if address.is_null() || !address.raw().is_multiple_of(align_of::<usize>()) {
            return Err(HookError::InvalidSlot(address));
        }
        Ok(Self {
            address,
            holds: PhantomData,
        })
    }

    pub fn address(self) -> Address {
        self.address
    }

    /// Returns the pointer, and sees what was written before it was put there. That takes a fence,
    /// because a read-only page permits only a relaxed load.
    pub fn load(self) -> P {
        let slot = unsafe { &*self.address.as_ptr::<AtomicPtr<()>>() };
        let pointer = slot.load(Relaxed);
        fence(Acquire);
        unsafe { transmute_copy(&pointer) }
    }

    /// Replaces the pointer. Fails if it is not the expected one, or if the page is write-protected.
    ///
    /// # Safety
    /// The replacement must work for everybody who uses the slot.
    pub unsafe fn compare_exchange(
        self,
        expected: Address,
        replacement: Address,
    ) -> Result<(), HookError> {
        let (old, new) = (expected.as_mut_ptr(), replacement.as_mut_ptr());
        let slot = unsafe { AtomicPtr::<()>::from_ptr(self.address.as_mut_ptr()) };
        let exchange = || slot.compare_exchange(old, new, SeqCst, SeqCst);
        let memory = unsafe { GameMemory::assume_unchanged() };
        let exchanged = unsafe { memory.access(self.address.as_ptr::<()>(), exchange) }?;
        let unexpected = |found: *mut ()| HookError::UnexpectedPointer {
            slot: self.address,
            expected,
            found: FunctionAddress(Address::from_ptr(found)),
        };
        exchanged.map(drop).map_err(unexpected)
    }
}

impl<O, F: Copy, const N: usize> Live<Method<O, F, N>> {
    /// Returns the slot of the method in each of its vtables.
    pub(super) fn slots(self) -> Result<Vec<PointerSlot<F>>, HookError> {
        let slots = self.vtables.iter().map(|vtable| {
            let slot = self.slot.address_in(vtable.address()).unwrap_or_default();
            unsafe { PointerSlot::new(Address::from_ptr(slot)) }
        });
        slots.collect()
    }

    pub(super) fn original(self) -> F {
        self.map(|method| &method.target).function()
    }
}

/// The change of one slot from the original function to ours.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Patch {
    pub slot: PointerSlot<*const ()>,
    pub original: Address,
    pub replacement: Address,
}

impl Patch {
    /// # Safety
    /// The replacement must work for every caller of the original.
    pub unsafe fn new<F: Copy>(slot: PointerSlot<F>, original: F, replacement: F) -> Self {
        Self {
            slot: PointerSlot {
                address: slot.address,
                holds: PhantomData,
            },
            original: Address::from_function(original),
            replacement: Address::from_function(replacement),
        }
    }

    /// Returns what the slot holds now.
    fn current(self) -> Address {
        Address::from_ptr(self.slot.load())
    }

    /// Checks that the slot holds the original or, if the hook is in already, the replacement.
    pub fn check(self) -> Result<(), HookError> {
        let found = self.current();
        if [self.original, self.replacement].contains(&found) {
            return Ok(());
        }
        Err(HookError::UnexpectedPointer {
            slot: self.slot.address,
            expected: self.original,
            found: FunctionAddress(found),
        })
    }

    /// Changes the slot, also on a write-protected page. If the page holds code too, it stays
    /// executable meanwhile. Does nothing if the replacement is there already.
    pub fn install(self) -> Result<(), HookError> {
        /// Keeps two hooks on one page from taking the write access from each other. Those on Direct3D
        /// come here without the lock of the installed ones.
        static PROTECTION_LOCK: Mutex<()> = Mutex::new(());
        const EXECUTABLE: u32 = PAGE_EXECUTE.0
            | PAGE_EXECUTE_READ.0
            | PAGE_EXECUTE_READWRITE.0
            | PAGE_EXECUTE_WRITECOPY.0;
        let _guard = PROTECTION_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.current() == self.replacement {
            return Ok(());
        }
        let slot = self.slot.address;
        let protect_failed = |cause| HookError::ProtectFailed { slot, cause };
        let region = slot.query_region().map_err(protect_failed)?;
        let writable = if region.Protect.0 & EXECUTABLE == 0 {
            PAGE_READWRITE
        } else {
            PAGE_EXECUTE_READWRITE
        };
        let protect = |protection| unsafe { slot.protect(size_of::<usize>(), protection) };
        let old_protection = protect(writable).map_err(protect_failed)?;
        let exchanged = unsafe { (self.slot).compare_exchange(self.original, self.replacement) };
        let warn = |error: &_| tracing::warn!("the vtable slot at {slot} stays writable: {error}");
        let _ = protect(old_protection).inspect_err(warn);
        exchanged
    }

    /// Returns what the slot holds instead of the replacement, or `None` if that is in place.
    pub fn foreign_function(self) -> Option<FunctionAddress> {
        let found = self.current();
        (found != self.replacement).then_some(FunctionAddress(found))
    }
}
