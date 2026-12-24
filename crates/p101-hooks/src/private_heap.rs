use crate::Address;
use std::{
    alloc::{GlobalAlloc, Layout},
    ptr,
    sync::OnceLock,
};
use windows::Win32::{
    Foundation::HANDLE,
    System::Memory::{
        GetProcessHeap, HEAP_FLAGS, HEAP_ZERO_MEMORY, HeapAlloc, HeapCreate, HeapFree, HeapReAlloc,
    },
};

/// An allocator with a Windows heap of its own, so that our allocations never wait for the lock of
/// the game's heap. If Windows cannot create it, the allocator uses the game's.
pub struct PrivateHeap;

impl PrivateHeap {
    /// What `HeapAlloc` aligns to. A block with a larger alignment begins with padding, whose last word
    /// points to the start that `HeapFree` needs.
    const HEAP_ALIGN: usize = 16;

    fn handle() -> HANDLE {
        static HEAP: OnceLock<Address> = OnceLock::new();
        let heap = HEAP.get_or_init(|| {
            let heap = unsafe { HeapCreate(HEAP_FLAGS(0), 0, 0) };
            let heap = heap.or_else(|_| unsafe { GetProcessHeap() });
            Address::from_ptr(heap.unwrap_or_default().0)
        });
        HANDLE(heap.as_mut_ptr())
    }

    fn allocate(layout: Layout, flags: HEAP_FLAGS) -> *mut u8 {
        let handle = Self::handle();
        if layout.align() <= Self::HEAP_ALIGN {
            return unsafe { HeapAlloc(handle, flags, layout.size()) }.cast();
        }
        let Some(size) = layout.size().checked_add(layout.align()) else {
            return ptr::null_mut();
        };
        let start: *mut u8 = unsafe { HeapAlloc(handle, flags, size) }.cast();
        if start.is_null() {
            return start;
        }
        let padding = layout.align() - (start.addr() & (layout.align() - 1));
        unsafe {
            let pointer = start.add(padding);
            pointer.cast::<*mut u8>().sub(1).write(start);
            pointer
        }
    }
}

unsafe impl GlobalAlloc for PrivateHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::allocate(layout, HEAP_FLAGS(0))
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        Self::allocate(layout, HEAP_ZERO_MEMORY)
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        let start = if layout.align() <= Self::HEAP_ALIGN {
            pointer
        } else {
            unsafe { pointer.cast::<*mut u8>().sub(1).read() }
        };
        let _ = unsafe { HeapFree(Self::handle(), HEAP_FLAGS(0), Some(start.cast())) };
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if layout.align() <= Self::HEAP_ALIGN {
            let pointer = Some(pointer.cast_const().cast());
            return unsafe { HeapReAlloc(Self::handle(), HEAP_FLAGS(0), pointer, size) }.cast();
        }
        unsafe {
            let moved = self.alloc(Layout::from_size_align_unchecked(size, layout.align()));
            if !moved.is_null() {
                ptr::copy_nonoverlapping(pointer, moved, size.min(layout.size()));
                self.dealloc(pointer, layout);
            }
            moved
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::slice;

    #[test]
    fn realloc_keeps_alignment_and_contents() {
        let heap = PrivateHeap;
        for (align, size) in [(1, 24), (16, 700_000), (64, 24), (4096, 700_000)] {
            let layout = |size| Layout::from_size_align(size, align).unwrap();
            unsafe {
                let mut pointer = heap.alloc_zeroed(layout(size));
                assert_eq!(slice::from_raw_parts(pointer, size), vec![0; size]);
                pointer.write_bytes(7, size);
                for (old, new) in [(size, 3 * size), (3 * size, size / 2)] {
                    pointer = heap.realloc(pointer, layout(old), new);
                    assert_eq!(pointer.addr() % align, 0);
                    assert_eq!(slice::from_raw_parts(pointer, size / 2), vec![7; size / 2]);
                }
                heap.dealloc(pointer, layout(size / 2));
            }
        }
    }
}
