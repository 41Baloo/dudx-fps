use p101_scene::stream::{Blob, BlobId};
use std::{collections::VecDeque, iter::from_fn, sync::Arc};

/// The blobs that have come, in the order in which the records name them.
#[derive(Default)]
pub(crate) struct BlobQueue(VecDeque<Arc<Blob>>);

impl BlobQueue {
    pub fn extend(&mut self, blobs: impl IntoIterator<Item = Arc<Blob>>) {
        self.0.extend(blobs);
    }

    /// Takes the blob that a record names. Drops those before it, whose records were skipped.
    ///
    /// # Panics
    ///
    /// If it has not come.
    pub fn take(&mut self, id: BlobId) -> Arc<Blob> {
        let mut blobs = from_fn(|| self.0.pop_front());
        let blob = blobs.find(|blob| blob.id == id);
        blob.expect("a blob comes before the record that names it")
    }
}
