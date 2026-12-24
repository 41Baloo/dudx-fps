//! The types of the C++ libraries that the game uses.

use super::{SimpleMethod, structs::dense_structs};

dense_structs! {
    /// A strong or weak pointer of the game, laid out like those of Boost. Reading one does not add to
    /// its counts.
    SharedPtr<T> {
        pub object: *mut T,
        pub control: *mut ControlBlock,
    }

    ControlBlock {
        pub vtable: *const ControlVtable,
        pub strong: u32,
        /// All strong pointers together count as one weak pointer.
        pub weak: u32,
    }

    /// A `std::string` with characters of one byte, or a `std::wstring` with UTF-16 units.
    CppString<C> {
        /// The address of the characters. If they fit into 16 bytes with a zero behind them, they
        /// themselves begin here.
        pub characters: *mut C,
        pub inline_rest: u64,
        pub length: usize,
        pub capacity: usize,
    }

    /// A `std::vector`.
    Vector<T> {
        pub begin: *mut T,
        pub end: *mut T,
        pub capacity_end: *mut T,
    }
}

#[derive(Debug)]
#[repr(C)]
pub struct ControlVtable {
    /// The destructor of the block, which [`Self::drop_block`] calls.
    pub destructor: SimpleMethod<ControlBlock>,
    /// Destroys the object, once the last strong pointer is gone.
    pub drop_object: SimpleMethod<ControlBlock>,
    /// Frees the block, once the last weak pointer is gone too.
    pub drop_block: SimpleMethod<ControlBlock>,
}

impl<C> CppString<C> {
    /// Returns whether the string itself holds the characters.
    pub fn is_inline(&self) -> bool {
        self.capacity < 16 / size_of::<C>()
    }
}
