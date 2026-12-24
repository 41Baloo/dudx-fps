use super::{HookError, Patch, PointerSlot};
use crate::{Address, FunctionAddress, GameMemory, LoadedModule};
use std::{ffi::c_void, process::abort, sync::OnceLock};

/// A hook on a method of a COM interface, in the vtable that all objects of a class share.
///
/// Each class may have a function of its own for the method, so there is a replacement for each of up
/// to `N` originals. A replacement knows its index, not the vtable that it was called through, because
/// another program may have copied that.
pub struct ComMethodHook<F, const N: usize> {
    offset: usize,
    replacements: [F; N],
    originals: [OnceLock<Address>; N],
}

impl<F: Copy, const N: usize> ComMethodHook<F, N> {
    /// Takes the offset of the method in the vtable.
    ///
    /// # Safety
    /// `F` must be the type of that method, as a `system-unwind` function. The replacement at each index
    /// must work for every caller of the [`original`](Self::original) with the same index.
    pub const unsafe fn new(offset: usize, replacements: [F; N]) -> Self {
        Self {
            offset,
            replacements,
            originals: [const { OnceLock::new() }; N],
        }
    }

    /// Hooks the class of this object, unless it is hooked already.
    ///
    /// Fails if the vtable lies in no library, because another program's copy may go away at any time,
    /// and if the method lies in another library than the vtable, because another program has hooked it.
    ///
    /// # Safety
    /// The object must be live, and its vtable must have the method at the offset of this hook. The
    /// library that the vtable lies in must stay loaded.
    pub unsafe fn install(&self, object: *mut c_void) -> Result<(), HookError> {
        let memory = unsafe { GameMemory::assume_unchanged() };
        let vtable = Address::new(memory.read(object.cast())?);
        let library = LoadedModule::containing(vtable).ok_or(HookError::ForeignVtable(vtable))?;
        let slot = Address::new(vtable.raw() + self.offset);
        let slot = unsafe { PointerSlot::<*const ()>::new(slot) }?;
        let found = Address::from_ptr(slot.load());
        let replacements = self.replacements.map(Address::from_function);
        if replacements.contains(&found) {
            return Ok(());
        }
        if !library.contains(found) {
            return Err(HookError::ForeignFunction {
                index: self.offset / size_of::<usize>(),
                found: FunctionAddress(found),
            });
        }
        let mut originals = self.originals.iter();
        let index = originals.position(|original| *original.get_or_init(|| found) == found);
        let index = index.ok_or(HookError::TooManyOriginals(slot.address()))?;
        unsafe { Patch::new(slot, found.as_ptr(), replacements[index].as_ptr()) }.install()
    }

    /// Returns the method that the replacement at this index stands in for. Aborts the process if there
    /// is none.
    pub fn original<const INDEX: usize>(&self) -> F {
        const { assert!(INDEX < N) }
        let original = self.originals[INDEX].get().unwrap_or_else(|| abort());
        unsafe { original.to_function() }
    }
}

#[cfg(test)]
mod tests;
