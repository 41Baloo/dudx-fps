use crate::{blob_queue::BlobQueue, plan::FramePlan, scene::Scene};
use p101_hooks::WorkerPool;
use p101_scene::stream::{Blob, ParseError, Record, RecordReader};
use std::sync::Arc;

/// Our copy of the game's scene, which computes frame plans on several threads.
pub struct Mirror {
    unread: Vec<u8>,
    blobs: BlobQueue,
    /// `None` until a snapshot begins.
    scene: Option<Scene>,
    pool: WorkerPool,
}

impl Mirror {
    /// Makes a mirror that plans on at most this many threads, the one that calls [`Self::advance`]
    /// included.
    pub fn new(thread_count: usize) -> Self {
        Self {
            unread: vec![],
            blobs: BlobQueue::default(),
            scene: None,
            pool: WorkerPool::new("mirror helper", thread_count.saturating_sub(1)),
        }
    }

    /// Keeps records for the next call of [`Self::advance`].
    pub fn receive(&mut self, records: &[u8]) {
        self.unread.extend_from_slice(records);
    }

    /// Keeps blobs for the records that name them, in the same order.
    pub fn receive_blobs(&mut self, blobs: impl IntoIterator<Item = Arc<Blob>>) {
        self.blobs.extend(blobs);
    }

    /// Reads the records and plans the newest complete frame. Returns `None` if there is no new one.
    /// After an error or a panic the mirror needs a [`reset`](Self::reset).
    ///
    /// # Panics
    ///
    /// If a record does not fit the scene, for example if it changes a node that does not exist.
    pub fn advance(&mut self) -> Result<Option<FramePlan>, ParseError> {
        self.read_records()?;
        let scene = self.scene.as_mut();
        Ok(scene.and_then(|scene| scene.plan(&self.pool)))
    }

    /// Forgets the scene and waits for a new snapshot.
    pub fn reset(&mut self) {
        self.unread.clear();
        self.scene = None;
    }

    /// Applies the records up to the last frame, or all if they hold none. Skips what comes before a
    /// snapshot.
    fn read_records(&mut self) -> Result<(), ParseError> {
        let mut records = RecordReader::new(&self.unread).up_to_last_frame();
        for record in records.by_ref() {
            let record = record?;
            if let Record::SnapshotBegin(_) = record {
                self.scene = Some(Scene::default());
            }
            if let Some(scene) = &mut self.scene {
                scene.apply(record, &mut self.blobs);
            }
        }
        let consumed = records.offset();
        self.unread.drain(..consumed);
        Ok(())
    }
}
