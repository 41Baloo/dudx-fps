use super::{SimpleMethod, structs::dense_structs};

dense_structs! {
    /// Strong or weak, laid out like Boost's.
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

    CppString<C> {
        /// When `is_inline()` is true, the characters start here in place of the pointer.
        pub characters: *mut C,
        pub inline_rest: u64,
        pub length: usize,
        pub capacity: usize,
    }

    Vector<T> {
        pub begin: *mut T,
        pub end: *mut T,
        pub capacity_end: *mut T,
    }
}

#[derive(Debug)]
#[repr(C)]
pub struct ControlVtable {
    pub destructor: SimpleMethod<ControlBlock>,
    pub drop_object: SimpleMethod<ControlBlock>,
    pub drop_block: SimpleMethod<ControlBlock>,
}

impl<C> CppString<C> {
    pub fn is_inline(&self) -> bool {
        self.capacity < 16 / size_of::<C>()
    }
}
