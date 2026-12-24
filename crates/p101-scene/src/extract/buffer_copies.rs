//! Our copies of the game's static buffers. The engine frees its own once a buffer is in video memory.

use crate::stream::Blob;
use hashbrown::HashMap;
use p101_engine::{Engine, abi::mesh::DataStream};
use p101_hooks::{
    Address, Decision, Feature, GameMemory, HookError, HookSet, Live, MemoryError, hook_site,
};
use std::{
    mem::take,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering::Release},
    },
};

static BUFFER_COPIES_FEATURE: Feature = Feature::new("buffer copies");
static COPIES: LazyLock<Mutex<HashMap<Address, CopyResult>>> =
    LazyLock::new(|| Mutex::new(HashMap::with_capacity(2 * BufferCopies::MAX_COPIES)));
/// Counts the writes and deletions of static buffers.
static STATIC_CHANGES: ChangeCounters = ChangeCounters::new();
/// Counts the writes of dynamic buffers that are not volatile.
static DYNAMIC_CHANGES: ChangeCounters = ChangeCounters::new();

type CopyResult = Result<Arc<Blob>, MissingCopy>;

/// Why we have no copy of a buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum MissingCopy {
    #[error("not written since the start or since a hook was replaced, or no room for its copy")]
    NotFound,
    #[error("no bytes in memory")]
    NotInMemory,
    #[error("copy of another size")]
    WrongSize,
    #[error("too many bytes in all blobs")]
    TooManyBytes,
    #[error("out of memory")]
    OutOfMemory,
    #[error(transparent)]
    ReadFailed(#[from] MemoryError),
}

hook_site!(UnlockMutable(stream: *mut DataStream, lock_flags: u8), any before BufferCopies::on_unlock);
hook_site!(UnlockStatic(stream: *mut DataStream, lock_flags: u8), any before BufferCopies::on_unlock);
hook_site!(UnlockCounted(stream: *mut DataStream, lock_flags: u8), any before BufferCopies::on_unlock);
hook_site!(Deletion(stream: *mut DataStream), any before BufferCopies::on_delete);

/// The newest copy of each static buffer that the game wrote since the start, on whatever thread.
pub(crate) struct BufferCopies;

impl BufferCopies {
    const MAX_COPIES: usize = 1 << 16;
    /// No new copy is made while all blobs together have more bytes than this, those of the mirror and the
    /// plans included.
    pub const MAX_USED_BYTES: usize = 512 << 20;

    /// Adds the hooks on the deletion and the writes of buffers. Deletion comes first, so that no copy of a
    /// deleted buffer stays.
    pub fn add_hooks(engine: Live<Engine>, hooks: &mut HookSet) -> Result<(), HookError> {
        LazyLock::force(&COPIES);
        let mut hooks = hooks.for_feature(engine, &BUFFER_COPIES_FEATURE);
        hooks.add(|e| &e.data_stream.delete, Deletion::site())?;
        hooks.add(|e| &e.data_stream.unlock_mutable, UnlockMutable::site())?;
        hooks.add(|e| &e.data_stream.unlock_static, UnlockStatic::site())?;
        hooks.add(|e| &e.data_stream.unlock_counted, UnlockCounted::site())
    }

    pub fn get(stream: *mut DataStream) -> CopyResult {
        let copy = Self::lock().get(&Address::from_ptr(stream)).cloned();
        copy.unwrap_or(Err(MissingCopy::NotFound))
    }

    /// Drops all copies made so far, since a write may have been missed. No other thread waits while they
    /// are freed.
    pub fn forget_all() {
        let copies = take(&mut *Self::lock());
        drop(copies);
    }

    /// Returns the counter that advances when the game writes the buffer, or deletes a static one. It does
    /// not count the writes of a volatile buffer. Read it before the bytes.
    pub fn change_counter(stream: *mut DataStream, is_static: bool) -> &'static AtomicU64 {
        let counters = if is_static {
            &STATIC_CHANGES
        } else {
            &DYNAMIC_CHANGES
        };
        counters.of(stream)
    }

    fn lock() -> MutexGuard<'static, HashMap<Address, CopyResult>> {
        COPIES.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Copies a static buffer after a write, while the engine surely still has the bytes. The write of a
    /// dynamic one is only counted.
    fn on_unlock(stream: *mut DataStream, lock_flags: u8) -> Decision<(), ()> {
        let game = unsafe { GameMemory::assume_unchanged() };
        if lock_flags & DataStream::WRITE_LOCKS != 0
            && let Ok(header) = game.read(stream)
        {
            if header.is_static() {
                Self::insert(stream, Self::copy(game, &header));
            } else if !header.is_volatile() {
                DYNAMIC_CHANGES.count(stream);
            }
        }
        Decision::Forward(())
    }

    fn on_delete(stream: *mut DataStream) -> Decision<(), ()> {
        let old_copy = Self::lock().remove(&Address::from_ptr(stream));
        STATIC_CHANGES.count(stream);
        drop(old_copy);
        Decision::Forward(())
    }

    fn copy(game: GameMemory<'_>, stream: &DataStream) -> CopyResult {
        if stream.system_copy.is_null() {
            return Err(MissingCopy::NotInMemory);
        }
        let size = stream.size as usize;
        if Blob::used_bytes() + size > Self::MAX_USED_BYTES {
            return Err(MissingCopy::TooManyBytes);
        }
        let mut bytes = Vec::new();
        let allocated = bytes.try_reserve_exact(size);
        allocated.map_err(|_| MissingCopy::OutOfMemory)?;
        game.read_to_vec(stream.system_copy, size, &mut bytes)?;
        Ok(Blob::new(bytes))
    }

    /// Keeps the new copy, unless the map is full and has none of this buffer yet. Counts after the map has
    /// changed, so that whoever reads the counter before the copy never misses a change.
    fn insert(stream: *mut DataStream, copy: CopyResult) {
        let address = Address::from_ptr(stream);
        let mut copies = Self::lock();
        let has_room = copies.len() < Self::MAX_COPIES || copies.contains_key(&address);
        let unused_copy = if has_room {
            copies.insert(address, copy)
        } else {
            Some(copy)
        };
        drop(copies);
        STATIC_CHANGES.count(stream);
        drop(unused_copy);
    }
}

/// Counters by the address of a buffer. Many buffers share one, so it may also advance for another buffer.
struct ChangeCounters([AtomicU64; Self::COUNT]);

impl ChangeCounters {
    const COUNT: usize = 1 << 16;
    const HASH_MULTIPLIER: u64 = 0x9e37_79b9_7f4a_7c15;

    const fn new() -> Self {
        Self([const { AtomicU64::new(0) }; Self::COUNT])
    }

    fn of(&self, stream: *mut DataStream) -> &AtomicU64 {
        let hash = (stream.addr() as u64 >> 4).wrapping_mul(Self::HASH_MULTIPLIER);
        let index = hash >> (u64::BITS - Self::COUNT.ilog2());
        &self.0[index as usize]
    }

    fn count(&self, stream: *mut DataStream) {
        self.of(stream).fetch_add(1, Release);
    }
}
