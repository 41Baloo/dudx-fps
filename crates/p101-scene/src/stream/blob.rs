use super::record::values;
use hashbrown::DefaultHashBuilder;
use std::{
    hash::BuildHasher,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

static HASHER: LazyLock<DefaultHashBuilder> = LazyLock::new(DefaultHashBuilder::default);
static USED_BYTES: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
thread_local! {
    pub static MADE_ON_THREAD: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

values! {
    /// The id of a blob: the hash of its bytes, so that equal blobs have the same.
    #[derive(Eq, Hash)]
    pub struct BlobId {
        pub hash: u64,
    }
}

/// Buffer data or shader bytecode. It travels beside the records, which name it by its id.
#[derive(Debug, PartialEq)]
#[non_exhaustive]
pub struct Blob {
    pub id: BlobId,
    pub bytes: Vec<u8>,
}

impl Blob {
    pub fn new(bytes: Vec<u8>) -> Arc<Self> {
        let hash = HASHER.hash_one(bytes.as_slice());
        Self::with_id(BlobId { hash }, bytes)
    }

    /// Makes a blob whose id is known already.
    pub fn with_id(id: BlobId, bytes: Vec<u8>) -> Arc<Self> {
        #[cfg(test)]
        MADE_ON_THREAD.set(MADE_ON_THREAD.get() + 1);
        USED_BYTES.fetch_add(bytes.len(), Relaxed);
        Arc::new(Self { id, bytes })
    }

    /// Returns how many bytes all blobs have together.
    pub(crate) fn used_bytes() -> usize {
        USED_BYTES.load(Relaxed)
    }
}

impl Drop for Blob {
    fn drop(&mut self) {
        USED_BYTES.fetch_sub(self.bytes.len(), Relaxed);
    }
}
