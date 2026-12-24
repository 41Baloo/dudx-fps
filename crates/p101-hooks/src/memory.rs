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
    /// The place in our code that asked for the access.
    pub caller: &'static panic::Location<'static>,
    address: Address,
    exception_code: u32,
}

/// Reads and writes the game's memory. A bad address gives an error instead of a crash, and so does
/// a field of a null object. A value may lie unaligned.
#[derive(Clone, Copy)]
pub struct GameMemory<'a> {
    /// The access that the running [`Self::batch`] is making, or `None` outside of one, where each
    /// access has a fault handler of its own. Its `Cell`s keep the reader on its thread, which
    /// [`Game`](crate::Game) and [`Walker`](crate::Walker) rely on.
    batch: Option<&'a BatchAccess>,
}

/// The access that a batch is making, for the error if it faults. Fences keep the compiler from moving
/// the access away from its entry here.
struct BatchAccess {
    caller: Cell<&'static panic::Location<'static>>,
    address: Cell<Address>,
}

impl<'a> GameMemory<'a> {
    /// Returns a reader for code that has no [`Game`](crate::Game) or [`Walker`](crate::Walker) at
    /// hand, on any thread.
    ///
    /// # Safety
    /// Nobody may write what is read through the result while it is read.
    pub unsafe fn assume_unchanged() -> Self {
        Self { batch: None }
    }

    /// Runs the closure once, with one fault handler for all its accesses, which is faster than one
    /// for each. A fault ends the closure and leaks what it holds, so it may hold no lock and start no
    /// thread scope. The error names the last access, even if the fault came from elsewhere.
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

    /// Reads a field as another type of the same size.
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

    /// Returns the object of a `shared_ptr` or `weak_ptr` of the game without adding to its counts, or
    /// `None` if the pointer is empty or the object is gone.
    #[track_caller]
    pub fn read_shared<T, V: 'static>(
        self,
        field: &FieldOffset<T, SharedPtr<V>>,
        owner: *mut T,
    ) -> Result<Option<*mut V>, MemoryError> {
        let pointer = self.read_field(field, owner)?;
        Ok(self.is_alive(&pointer)?.then_some(pointer.object))
    }

    /// Returns whether a strong owner of the object remains.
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

    /// Returns the child, or null if the slot is empty or past the end of the list.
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

    /// Has the processor load the pointer to the vtable, with which the object begins.
    pub fn prefetch_vtable<T>(self, object: *mut T) {
        self.prefetch(object.cast::<*mut Vtable<T>>());
    }

    /// Has the processor load all cache lines of the value, also if it begins in the middle of one.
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

    /// Fills the slice, or only a part of it if a read faults.
    #[track_caller]
    pub fn read_slice<T: Plain>(self, first: *const T, into: &mut [T]) -> Result<(), MemoryError> {
        self.copy(first, into.as_mut_ptr(), into.len())
    }

    /// Appends the values, or none if a read faults.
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

    /// Runs the code that touches this address, and no other memory of the game, and returns its
    /// result.
    ///
    /// # Safety
    /// The code may not panic. A fault leaks what it holds, so it may hold no lock and start no thread
    /// scope.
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

/// Runs code that touches the game's memory and returns the exception code if it faults. A fault on
/// a guard page also requests shutdown, because the page is then no longer guarded.
///
/// # Safety
/// Nobody may write what the code reads while it does. It may not panic. A fault leaks what it holds,
/// so it may hold no lock and start no thread scope.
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
    use crate::testing::{TestPages, TestProcess};
    use windows::Win32::System::Memory::{
        PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
    };

    #[track_caller]
    fn read(at: Address) -> Result<u64, MemoryError> {
        unsafe { GameMemory::assume_unchanged() }.read(at.as_ptr())
    }

    #[test]
    fn read_takes_unaligned_and_names_caller() {
        let pages = TestPages::allocate(2);
        let edge = pages.at(TestPages::SIZE - 4);
        let value = 0x1122_3344_5566_7788u64;
        pages.write(TestPages::SIZE - 4, &value.to_ne_bytes());
        pages.protect(1, PAGE_READONLY);
        assert_eq!(read(edge), Ok(value));
        pages.protect(1, PAGE_NOACCESS);
        for at in [edge, Address::default()] {
            let (read, line) = (read(at), line!());
            let error = read.unwrap_err();
            assert_eq!((error.address, error.exception_code), (at, 0xc000_0005));
            assert_eq!((error.caller.file(), error.caller.line()), (file!(), line));
        }
    }

    #[test]
    fn batch_stops_at_first_fault() {
        let pages = TestPages::allocate(2);
        pages.write(0, &7u64.to_ne_bytes());
        pages.protect(1, PAGE_NOACCESS);
        let game = unsafe { GameMemory::assume_unchanged() };
        let mut values = vec![];
        let mut line = 0;
        let read = game.batch(|game| {
            for at in [0, TestPages::SIZE, 0] {
                line = line!() + 1;
                values.push(game.read::<u64>(pages.at(at).as_ptr())?);
            }
            Ok(())
        });
        let error: MemoryError = read.unwrap_err();
        assert_eq!(error.address, pages.at(TestPages::SIZE));
        assert_eq!((error.caller.line(), values), (line, vec![7]));
    }

    #[test]
    #[should_panic(expected = "not ours to hide")]
    fn batch_propagates_panics() {
        let game = unsafe { GameMemory::assume_unchanged() };
        let _ = game.batch(|_| -> Result<(), MemoryError> { panic!("not ours to hide") });
    }

    #[test]
    fn guard_page_fault_requests_shutdown() {
        TestProcess::run(|| {
            let pages = TestPages::allocate(1);
            pages.protect(0, PAGE_READWRITE | PAGE_GUARD);
            assert_eq!(read(pages.at(0)).unwrap_err().exception_code, 0x8000_0001);
            assert!(crate::Shutdown::is_requested());
        });
    }
}
