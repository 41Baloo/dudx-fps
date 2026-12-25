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

values! {
    #[derive(Eq, Hash)]
    pub struct BlobId {
        pub hash: u64,
    }
}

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

    pub fn with_id(id: BlobId, bytes: Vec<u8>) -> Arc<Self> {
        USED_BYTES.fetch_add(bytes.len(), Relaxed);
        Arc::new(Self { id, bytes })
    }

    pub(crate) fn used_bytes() -> usize {
        USED_BYTES.load(Relaxed)
    }
}

impl Drop for Blob {
    fn drop(&mut self) {
        USED_BYTES.fetch_sub(self.bytes.len(), Relaxed);
    }
}
