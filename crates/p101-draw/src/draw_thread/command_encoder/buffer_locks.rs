use super::EncodeError;
use crate::{buffer::Buffer, commands::ObjectAddress};
use std::{
    fmt::{Display, Formatter, Result as FmtResult},
    mem::forget,
};
use windows::{
    Win32::Graphics::Direct3D9::{
        D3DLOCK_DISCARD, D3DLOCK_NOOVERWRITE, D3DLOCK_READONLY, D3DUSAGE_WRITEONLY,
        IDirect3DIndexBuffer9, IDirect3DVertexBuffer9,
    },
    core::{IUnknown, Interface},
};
use zerocopy::IntoBytes;

/// The part of a buffer that a lock asks for, in bytes, and its `D3DLOCK_…` flags.
#[derive(Clone, Copy, Debug)]
pub struct LockRange {
    pub offset: u32,
    pub size: u32,
    pub flags: u32,
}

impl LockRange {
    fn has_flag(self, flag: i32) -> bool {
        self.flags & flag as u32 != 0
    }
}

impl Display for LockRange {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> FmtResult {
        let (start, end) = (self.offset, u64::from(self.offset) + u64::from(self.size));
        write!(formatter, "bytes {start}..{end}, flags {:#x}", self.flags)
    }
}

/// What the loop knows of a buffer.
pub struct BufferInfo {
    pub is_index_buffer: bool,
    length: u32,
    is_readable: bool,
    /// Where the bytes that were written since the last discard end.
    written_end: u32,
}

impl BufferInfo {
    /// Returns `None` if the object is no buffer.
    pub fn from_object(object: &IUnknown) -> windows::core::Result<Option<Self>> {
        let (is_index_buffer, desc) = if let Ok(buffer) = object.cast::<IDirect3DVertexBuffer9>() {
            (false, buffer.desc()?)
        } else if let Ok(buffer) = object.cast::<IDirect3DIndexBuffer9>() {
            (true, buffer.desc()?)
        } else {
            return Ok(None);
        };
        Ok(Some(Self {
            is_index_buffer,
            length: desc.length,
            is_readable: desc.usage & D3DUSAGE_WRITEONLY as u32 == 0,
            written_end: 0,
        }))
    }

    /// Records a lock and returns it as the draw thread will play it, or `None` if it lies outside the
    /// buffer. Fails if the game may read what the range held before, or rely on it.
    pub fn record_lock(&mut self, range: LockRange) -> Result<Option<LockRange>, EncodeError> {
        const PLAYED_FLAGS: u32 = (D3DLOCK_DISCARD | D3DLOCK_NOOVERWRITE) as u32;
        let length = self.length;
        let remaining = length.saturating_sub(range.offset);
        let size = match range.size {
            0 => remaining,
            size => size,
        };
        let range = LockRange { size, ..range };
        if self.is_readable || range.has_flag(D3DLOCK_READONLY) {
            return Err(EncodeError::LockReads { range, length });
        }
        if size > remaining {
            return Ok(None);
        }
        let is_discard = range.has_flag(D3DLOCK_DISCARD);
        let replaces_contents = if range.has_flag(D3DLOCK_NOOVERWRITE) {
            range.offset >= self.written_end
        } else {
            size == length
        };
        if !is_discard && !replaces_contents {
            return Err(EncodeError::LockKeepsContents { range, length });
        }
        let kept_end = if is_discard { 0 } else { self.written_end };
        self.written_end = kept_end.max(range.offset + size);
        let flags = range.flags & PLAYED_FLAGS;
        Ok(Some(LockRange { flags, ..range }))
    }
}

/// The memory of the game's open locks. Each stays where it is while the game can write to it.
#[derive(Default)]
pub struct BufferLocks {
    locks: Vec<BufferLock>,
    free_memory: Vec<AlignedMemory>,
}

/// Aligned to 16 bytes, because the game writes with SSE.
type AlignedMemory = Vec<u128>;

pub struct BufferLock {
    buffer: ObjectAddress,
    pub range: LockRange,
    memory: AlignedMemory,
    is_open: bool,
}

impl BufferLocks {
    /// Returns the memory for the bytes of this range.
    pub fn lock(&mut self, buffer: ObjectAddress, range: LockRange) -> *mut u8 {
        let mut memory = self.free_memory.pop().unwrap_or_default();
        let block_count = (range.size as usize).div_ceil(size_of::<u128>());
        memory.resize(block_count.max(memory.len()), 0);
        let start = memory.as_mut_ptr().cast();
        self.locks.push(BufferLock {
            buffer,
            range,
            memory,
            is_open: true,
        });
        start
    }

    /// Closes the newest open lock of the buffer and returns whether there was one. When none is left
    /// open, `finish` gets the buffer's locks in the order in which they were taken.
    pub fn unlock(&mut self, buffer: ObjectAddress, mut finish: impl FnMut(&BufferLock)) -> bool {
        let Self { locks, free_memory } = self;
        let of_buffer = |lock: &&mut BufferLock| lock.buffer == buffer && lock.is_open;
        let mut open_locks = locks.iter_mut().filter(of_buffer);
        let Some(last) = open_locks.next_back() else {
            return false;
        };
        last.is_open = false;
        if open_locks.next().is_none() {
            for lock in locks.extract_if(.., |lock| lock.buffer == buffer) {
                finish(&lock);
                free_memory.push(lock.memory);
            }
        }
        true
    }

    pub fn is_empty(&self) -> bool {
        self.locks.is_empty()
    }
}

impl Drop for BufferLocks {
    /// Never frees memory that the game may still write to.
    fn drop(&mut self) {
        if !self.locks.is_empty() {
            let count = self.locks.len();
            self.locks.drain(..).for_each(forget);
            tracing::warn!(
                "draw thread: stopped while the game had {count} buffers locked; their memory stays allocated"
            );
        }
    }
}

impl BufferLock {
    pub fn bytes(&self) -> &[u8] {
        &self.memory.as_bytes()[..self.range.size as usize]
    }
}
