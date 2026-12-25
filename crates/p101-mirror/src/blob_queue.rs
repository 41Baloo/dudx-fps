use p101_scene::stream::{Blob, BlobId};
use std::{collections::VecDeque, iter::from_fn, sync::Arc};

#[derive(Default)]
pub(crate) struct BlobQueue(VecDeque<Arc<Blob>>);

impl BlobQueue {
    pub fn extend(&mut self, blobs: impl IntoIterator<Item = Arc<Blob>>) {
        self.0.extend(blobs);
    }

    /// Drops the blobs before it. Panics if it has not come.
    pub fn take(&mut self, id: BlobId) -> Arc<Blob> {
        let mut blobs = from_fn(|| self.0.pop_front());
        let blob = blobs.find(|blob| blob.id == id);
        blob.expect("a blob comes before the record that names it")
    }
}
