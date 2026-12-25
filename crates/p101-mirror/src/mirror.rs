use crate::{blob_queue::BlobQueue, plan::FramePlan, scene::Scene};
use p101_hooks::WorkerPool;
use p101_scene::stream::{Blob, ParseError, Record, RecordReader};
use std::sync::Arc;

pub struct Mirror {
    unread: Vec<u8>,
    blobs: BlobQueue,
    scene: Option<Scene>,
    pool: WorkerPool,
}

impl Mirror {
    pub fn new(thread_count: usize) -> Self {
        Self {
            unread: vec![],
            blobs: BlobQueue::default(),
            scene: None,
            pool: WorkerPool::new("mirror helper", thread_count.saturating_sub(1)),
        }
    }

    pub fn receive(&mut self, records: &[u8]) {
        self.unread.extend_from_slice(records);
    }

    pub fn receive_blobs(&mut self, blobs: impl IntoIterator<Item = Arc<Blob>>) {
        self.blobs.extend(blobs);
    }

    /// `None` if there is no new complete frame. Panics if a record does not fit the scene. After
    /// an error or a panic the mirror needs a [`reset`](Self::reset).
    pub fn advance(&mut self) -> Result<Option<FramePlan>, ParseError> {
        self.read_records()?;
        let scene = self.scene.as_mut();
        Ok(scene.and_then(|scene| scene.plan(&self.pool)))
    }

    pub fn reset(&mut self) {
        self.unread.clear();
        self.scene = None;
    }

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
