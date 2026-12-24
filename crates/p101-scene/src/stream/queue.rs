//! The queue of the stream. A snapshot may be discarded when a part of it is in the queue already. The next begins once
//! the receiver is done with all that was sent, and its first record replaces the old one.
//!
//! The blobs have a queue of their own. Each is there before the record that names it, and once for each such record.

use super::{Blob, Encode, Epoch, SnapshotBegin};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    iter::from_fn,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the queue to the mirror is full")]
pub(crate) struct QueueFull;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the mirror failed")]
pub struct MirrorFailed;

/// The sending half of the stream, on the game's thread. Collects the records of an update in a batch.
pub struct StreamSender {
    queue: Producer<u8>,
    blob_queue: Producer<Arc<Blob>>,
    has_receiver_failed: Arc<AtomicBool>,
    batch: Vec<u8>,
    batch_blobs: Vec<Arc<Blob>>,
    epoch: Epoch,
    is_open: bool,
}

impl StreamSender {
    /// Size of the batch above which new nodes and meshes wait for the next update.
    const LARGE_BATCH_BYTES: usize = 1 << 19;
    const CAPACITY: usize = 8 << 20;
    /// The blob queue has room for one blob per this many bytes of the record queue.
    const BYTES_PER_BLOB: usize = 64;

    /// Creates a stream. It reserves all its memory, so that no frame allocates.
    pub fn channel() -> (Self, StreamReceiver) {
        Self::with_capacity(Self::CAPACITY)
    }

    /// Creates a stream with room for `capacity` unread bytes, and for as many in the batch.
    pub(crate) fn with_capacity(capacity: usize) -> (Self, StreamReceiver) {
        let (producer, consumer) = RingBuffer::new(capacity);
        let blob_capacity = capacity / Self::BYTES_PER_BLOB;
        let (blob_producer, blob_consumer) = RingBuffer::new(blob_capacity);
        let has_receiver_failed = Arc::<AtomicBool>::default();
        let sender = Self {
            queue: producer,
            blob_queue: blob_producer,
            has_receiver_failed: has_receiver_failed.clone(),
            batch: Vec::with_capacity(capacity),
            batch_blobs: Vec::with_capacity(blob_capacity),
            epoch: Epoch { number: 0 },
            is_open: false,
        };
        let receiver = StreamReceiver {
            queue: consumer,
            blob_queue: blob_consumer,
            has_failed: has_receiver_failed,
        };
        (sender, receiver)
    }

    /// Returns whether the receiver has failed since the snapshot was started or since the last call.
    pub(crate) fn take_receiver_failure(&self) -> bool {
        self.has_receiver_failed.swap(false, Relaxed)
    }

    /// Returns whether a snapshot was started and not discarded since.
    pub(crate) fn is_open(&self) -> bool {
        self.is_open
    }

    /// Starts a new snapshot and returns `true`, or `false` while the receiver is not done with all that was sent. A
    /// failure with the last snapshot would end the new one otherwise.
    pub(crate) fn try_start_snapshot(&mut self) -> bool {
        if self.queue.slots() < self.queue.buffer().capacity() {
            return false;
        }
        self.has_receiver_failed.store(false, Relaxed);
        self.epoch.number += 1;
        self.discard_snapshot();
        self.is_open = true;
        self.push(&SnapshotBegin { epoch: self.epoch });
        true
    }

    /// Drops the batch. The stream then needs a new snapshot.
    pub(crate) fn discard_snapshot(&mut self) {
        self.is_open = false;
        self.batch.clear();
        self.batch_blobs.clear();
    }

    pub(crate) fn epoch(&self) -> Epoch {
        self.epoch
    }

    pub(crate) fn is_batch_large(&self) -> bool {
        self.batch.len() > Self::LARGE_BATCH_BYTES
    }

    /// Returns whether meshes may be pushed. They wait while half of the queue is full, so that poses have room.
    pub(crate) fn can_send_meshes(&self) -> bool {
        !self.is_batch_large() && self.queue.slots() > self.queue.buffer().capacity() / 2
    }

    pub(crate) fn has_room_for_poses(&self) -> bool {
        self.queue.slots() > self.queue.buffer().capacity() / 4
    }

    /// Adds a record that names no blob.
    pub(crate) fn push(&mut self, record: &impl Encode) {
        record.write(&mut self.batch);
    }

    /// Adds a record and the blobs that it names, in the same order.
    pub(crate) fn push_with_blobs(&mut self, record: &impl Encode, blobs: &[Arc<Blob>]) {
        self.batch_blobs.extend_from_slice(blobs);
        self.push(record);
    }

    /// Sends the batch. If the queue has no room for it, the snapshot has to be discarded.
    pub(crate) fn flush(&mut self) -> Result<(), QueueFull> {
        let blobs = self.blob_queue.write_chunk_uninit(self.batch_blobs.len());
        let blobs = blobs.map_err(|_| QueueFull)?;
        blobs.fill_from_iter(self.batch_blobs.drain(..));
        let sent = self.queue.push_entire_slice(&self.batch);
        sent.map_err(|_| QueueFull)?;
        self.batch.clear();
        Ok(())
    }
}

/// The receiving half of the stream, on the mirror's thread.
pub struct StreamReceiver {
    queue: Consumer<u8>,
    blob_queue: Consumer<Arc<Blob>>,
    has_failed: Arc<AtomicBool>,
}

impl StreamReceiver {
    /// Passes on the records that have come, in two parts, one after the other, also if there are none. With them come
    /// all their blobs, and maybe the first ones of later records. The records leave the queue once `handle` returns.
    /// After an error the sender starts a new snapshot.
    pub fn drain_into(
        &mut self,
        handle: impl FnOnce([&[u8]; 2], &mut dyn Iterator<Item = Arc<Blob>>) -> Result<(), MirrorFailed>,
    ) {
        if let Ok(chunk) = self.queue.read_chunk(self.queue.slots()) {
            let (first, second) = chunk.as_slices();
            let mut blobs = from_fn(|| self.blob_queue.pop().ok());
            if handle([first, second], &mut blobs).is_err() {
                self.has_failed.store(true, Relaxed);
            }
            chunk.commit_all();
        }
    }
}
