use super::{StructAccess, TestGame};
use p101_engine::{Global, abi::Plain};

impl TestGame {
    /// Makes zeroed memory that is never freed and begins with this vtable.
    pub fn allocate<T>(vtable: usize, bytes: usize) -> *mut T {
        let words = vec![0usize; bytes.div_ceil(size_of::<usize>())].leak();
        words[0] = vtable;
        words.as_mut_ptr().cast()
    }

    /// Makes a record of zeros and sets its fields.
    pub fn zeroed<T: Plain>(set_fields: impl FnOnce(&mut T)) -> *mut T {
        Self::object(0, set_fields)
    }

    /// Makes a record of zeros with this vtable and sets its other fields.
    pub fn object<T: Plain>(vtable: usize, set_fields: impl FnOnce(&mut T)) -> *mut T {
        let object: *mut T = Self::allocate(vtable, size_of::<T>());
        object.edit(set_fields);
        object
    }

    pub fn copy<T: Plain>(original: *mut T) -> *mut T {
        Self::zeroed(|copy| *copy = original.get())
    }

    /// Overwrites a value as if other objects had got its memory.
    pub fn overwrite<T>(value: *mut T) {
        unsafe { value.cast::<u8>().write_bytes(0xdd, size_of::<T>()) };
    }

    /// Copies the values into memory that is never freed, at an address that is no multiple of 8, because
    /// those of the engine's arrays need not be one either.
    pub fn leak_array<T: Copy>(values: &[T]) -> *mut T {
        let bytes = size_of_val(values);
        let words = vec![0u64; bytes.div_ceil(size_of::<u64>()) + 1].leak();
        let address = words.as_mut_ptr().cast::<u8>().wrapping_add(4);
        unsafe { address.copy_from(values.as_ptr().cast(), bytes) };
        address.cast()
    }

    pub fn write_global<V>(global: &Global<V>, value: V) {
        unsafe { global.address().write(value) }
    }
}
