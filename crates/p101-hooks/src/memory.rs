use crate::Address;
use p101_engine::{
    FieldOffset, Global, MethodSlot,
    abi::{ChildArray, Node, Plain, SharedPtr, Vtable},
};
use std::{
    arch::x86_64::{_MM_HINT_T0, _mm_prefetch},
    cell::Cell,
    mem::MaybeUninit,
    panic::{self, AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::atomic::{Ordering::SeqCst, compiler_fence},
};
use windows::Win32::Foundation::STATUS_ACCESS_VIOLATION;

#[derive(Clone, Copy, PartialEq, Eq, Debug, thiserror::Error)]
#[error("cannot access memory at {address}, exception {exception_code:#010x} (at {caller})")]
pub struct MemoryError {
    pub caller: &'static panic::Location<'static>,
    address: Address,
    exception_code: u32,
}

/// A bad address or a field of a null object gives an error, not a crash. Values may lie unaligned.
#[derive(Clone, Copy)]
pub struct GameMemory<'a> {
    /// Its `Cell`s keep the reader on its thread, which `Game` and `Walker` rely on.
    batch: Option<&'a BatchAccess>,
}

struct BatchAccess {
    caller: Cell<&'static panic::Location<'static>>,
    address: Cell<Address>,
}

impl<'a> GameMemory<'a> {
    /// # Safety
    /// Nobody may write what is read through the result while it is read.
    pub unsafe fn assume_unchanged() -> Self {
        Self { batch: None }
    }

    /// A fault ends `work` and leaks what it holds, so it may hold no lock and no thread scope.
    #[track_caller]
    pub fn batch<T, E: From<MemoryError>>(
        self,
        mut work: impl FnMut(GameMemory<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        let access = BatchAccess {
            caller: Cell::new(panic::Location::caller()),
            address: Cell::default(),
        };
        let batch = Some(&access);
        let guarded = || catch_unwind(AssertUnwindSafe(|| work(GameMemory { batch })));
        match unsafe { catch_fault(guarded) } {
            Ok(Ok(result)) => result,
            Ok(Err(panic)) => resume_unwind(panic),
            Err(exception_code) => Err(E::from(MemoryError {
                caller: access.caller.get(),
                address: access.address.get(),
                exception_code,
            })),
        }
    }

    #[track_caller]
    pub fn read_field<T, V: Plain>(
        self,
        field: &FieldOffset<T, V>,
        owner: *mut T,
    ) -> Result<V, MemoryError> {
        self.read_field_as(field, owner)
    }

    #[track_caller]
    pub fn read_field_as<T, V, U: Plain>(
        self,
        field: &FieldOffset<T, V>,
        owner: *mut T,
    ) -> Result<U, MemoryError> {
        const { assert!(size_of::<V>() == size_of::<U>()) }
        let address = field.address_in(owner).unwrap_or_default();
        self.read(address.cast())
    }

    /// Returns `None` if the pointer is empty or the object is gone. Does not add to the counts.
    #[track_caller]
    pub fn read_shared<T, V: 'static>(
        self,
        field: &FieldOffset<T, SharedPtr<V>>,
        owner: *mut T,
    ) -> Result<Option<*mut V>, MemoryError> {
        let pointer = self.read_field(field, owner)?;
        Ok(self.is_alive(&pointer)?.then_some(pointer.object))
    }

    #[track_caller]
    pub fn is_alive<T>(self, pointer: &SharedPtr<T>) -> Result<bool, MemoryError> {
        let control = pointer.control;
        Ok(!control.is_null() && self.read(control)?.strong > 0)
    }

    #[track_caller]
    pub fn read_global<V: Plain>(self, global: &Global<V>) -> Result<V, MemoryError> {
        self.read(global.address())
    }

    #[track_caller]
    pub fn read_vtable<T: 'static>(self, object: *mut T) -> Result<*mut Vtable<T>, MemoryError> {
        self.read(object.cast())
    }

    #[track_caller]
    pub fn read_method<T, F>(
        self,
        slot: &MethodSlot<T, F>,
        vtable: *mut Vtable<T>,
    ) -> Result<Address, MemoryError> {
        self.read_field_as(slot, vtable).map(Address::new)
    }

    /// Returns null if the slot is empty or past the end of the list.
    #[track_caller]
    pub fn read_child(self, children: &ChildArray, slot: u16) -> Result<*mut Node, MemoryError> {
        if slot < children.len {
            self.read(children.items.wrapping_add(slot.into()))
        } else {
            Ok(std::ptr::null_mut())
        }
    }

    pub fn prefetch_field<T, V>(self, field: &FieldOffset<T, V>, owner: *mut T) {
        self.prefetch(field.address_in(owner).unwrap_or_default());
    }

    pub fn prefetch_vtable<T>(self, object: *mut T) {
        self.prefetch(object.cast::<*mut Vtable<T>>());
    }

    pub fn prefetch<T>(self, at: *const T) {
        const CACHE_LINE: usize = 64;
        let prefetch_byte =
            |byte| unsafe { _mm_prefetch::<_MM_HINT_T0>(at.cast::<i8>().wrapping_add(byte)) };
        for line in 0..size_of::<T>().div_ceil(CACHE_LINE) {
            prefetch_byte(line * CACHE_LINE);
        }
        prefetch_byte(size_of::<T>().saturating_sub(1));
    }

    #[track_caller]
    pub fn read<T: Plain>(self, at: *const T) -> Result<T, MemoryError> {
        let mut value = MaybeUninit::<T>::uninit();
        self.copy(at, value.as_mut_ptr(), 1)?;
        Ok(unsafe { value.assume_init() })
    }

    /// A read that faults leaves the slice partly filled.
    #[track_caller]
    pub fn read_slice<T: Plain>(self, first: *const T, into: &mut [T]) -> Result<(), MemoryError> {
        self.copy(first, into.as_mut_ptr(), into.len())
    }

    /// Appends nothing if a read faults.
    #[track_caller]
    pub fn read_to_vec<T: Plain>(
        self,
        first: *const T,
        count: usize,
        into: &mut Vec<T>,
    ) -> Result<(), MemoryError> {
        into.reserve(count);
        let spare = into.spare_capacity_mut().as_mut_ptr().cast();
        self.copy(first, spare, count)?;
        unsafe { into.set_len(into.len() + count) };
        Ok(())
    }

    /// # Safety
    /// As for [`Self::write`].
    #[track_caller]
    pub unsafe fn write_field<T, V: Plain>(
        self,
        field: &FieldOffset<T, V>,
        owner: *mut T,
        value: V,
    ) -> Result<(), MemoryError> {
        let address = field.address_in(owner).unwrap_or_default();
        unsafe { self.write(address, &[value]) }
    }

    /// # Safety
    /// Nobody else may use this memory meanwhile. The game must be able to go on with the new
    /// values, even if a fault leaves only some of them written.
    #[track_caller]
    pub unsafe fn write<T: Plain>(self, first: *mut T, values: &[T]) -> Result<(), MemoryError> {
        let from = values.as_ptr().cast::<u8>();
        unsafe {
            let write = || from.copy_to_nonoverlapping(first.cast(), size_of_val(values));
            self.access(first, write)
        }
    }

    #[track_caller]
    fn copy<T: Plain>(self, from: *const T, into: *mut T, count: usize) -> Result<(), MemoryError> {
        if count == 0 {
            return Ok(());
        }
        let bytes = count * size_of::<T>();
        let from = from.cast::<u8>();
        unsafe { self.access(from, || from.copy_to_nonoverlapping(into.cast(), bytes)) }
    }

    /// # Safety
    /// `touch` may touch no other memory of the game and may not panic. A fault leaks what it
    /// holds, so it may hold no lock and start no thread scope.
    #[track_caller]
    pub(crate) unsafe fn access<T, R>(
        self,
        at: *const T,
        mut touch: impl FnMut() -> R,
    ) -> Result<R, MemoryError> {
        let caller = panic::Location::caller();
        let address = Address::from_ptr(at);
        let touched = match self.batch {
            _ if at.is_null() => Err(STATUS_ACCESS_VIOLATION.0.cast_unsigned()),
            Some(access) => {
                access.caller.set(caller);
                access.address.set(address);
                compiler_fence(SeqCst);
                let result = touch();
                compiler_fence(SeqCst);
                Ok(result)
            }
            None => unsafe { catch_fault(touch) },
        };
        touched.map_err(|exception_code| MemoryError {
            caller,
            address,
            exception_code,
        })
    }
}

/// The error is the exception code of the fault.
///
/// # Safety
/// As for [`GameMemory::access`], and nobody may write what the code reads meanwhile.
unsafe fn catch_fault<T>(touch: impl FnMut() -> T) -> Result<T, u32> {
    microseh::try_seh(touch).map_err(|fault| {
        if fault.code() == microseh::ExceptionCode::GuardPage {
            let instruction = fault.address();
            crate::Shutdown::request(format_args!(
                "the code at {instruction:p} touched a guard page"
            ));
        }
        fault.raw_code()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_memory_gives_an_error() {
        let game = unsafe { GameMemory::assume_unchanged() };
        let (readable, unmapped) = (
            std::ptr::from_ref(&7_u64),
            std::ptr::without_provenance(0x1000),
        );
        let mut values = vec![];
        let batch: Result<(), MemoryError> = game.batch(|game| {
            for at in [readable, unmapped, readable] {
                values.push(game.read(at)?);
            }
            Ok(())
        });
        for error in [batch.unwrap_err(), game.read(unmapped).unwrap_err()] {
            assert_eq!(
                (error.address.raw(), error.exception_code),
                (0x1000, 0xc000_0005)
            );
        }
        assert_eq!(values, [7]);
    }
}
