use super::*;
use crate::stream::{Blob, MirrorFailed, QueueFull, Record, RecordReader, StreamSender};
use std::{mem::take, sync::Arc, thread, time::Instant};

/// A fixture with a mesh whose data the game has released and a figure. It keeps what a mirror would
/// receive.
struct MirrorFixture {
    fixture: Fixture,
    received: Vec<u8>,
    received_blobs: Vec<Arc<Blob>>,
    /// Whether the mirror fails with the next records.
    fails_next: bool,
}

impl MirrorFixture {
    /// Enough for a new snapshot and all its meshes.
    const SNAPSHOT_FRAMES: usize = 200;

    fn new() -> Self {
        let stream = StreamSender::with_capacity(256 << 10);
        let (mut fixture, game, root) = Fixture::with_stream(stream);
        let mesh = fixture.add_mesh(root);
        mesh.free_static_copies();
        fixture.add_figure(root, game.mesh());
        Self {
            fixture,
            received: vec![],
            received_blobs: vec![],
            fails_next: false,
        }
    }

    fn run_frame(&mut self) {
        self.fixture.update().unwrap();
        self.fixture.receiver.drain_into(|records, blobs| {
            self.received.extend(records.concat());
            self.received_blobs.extend(blobs);
            if take(&mut self.fails_next) {
                Err(MirrorFailed)
            } else {
                Ok(())
            }
        });
    }

    fn run_frames(&mut self, count: usize) {
        (0..count).for_each(|_| self.run_frame());
    }

    fn run_snapshot(&mut self) {
        self.run_frames(Self::SNAPSHOT_FRAMES);
    }

    /// Checks that a mirror can plan the frame from what was received, which begins this many snapshots.
    #[track_caller]
    fn check_received(&mut self, snapshot_count: usize) {
        let begins = |record: &_| matches!(record, Ok(Record::SnapshotBegin(_)));
        let snapshots = RecordReader::new(&self.received).filter(begins);
        assert_eq!(snapshots.count(), snapshot_count);
        self.fixture.replay(&self.received, &self.received_blobs);
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn sends_new_snapshot_after_error_or_failure() {
    let mut test = MirrorFixture::new();
    test.run_snapshot();
    test.check_received(1);

    test.fails_next = true;
    test.run_snapshot();
    test.check_received(2);

    let error = (0..Fixture::MAX_FRAMES).find_map(|_| test.fixture.update().err());
    assert_eq!(error, Some(ExtractError::QueueFull(QueueFull)));
    test.run_frames(5);
    assert!(!test.fixture.extractor.has_snapshot());
    TestClock::advance(Extractor::SNAPSHOT_PAUSE);
    test.run_snapshot();
    test.check_received(3);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn unfinished_snapshot_wakes_mirror() {
    let (mut fixture, game, root) = Fixture::new();
    game.add_nodes(root, "NiNode", 10_000);
    thread::park_timeout(Duration::ZERO);
    fixture.run_frame();
    assert!(!fixture.extractor.has_snapshot());
    let start = Instant::now();
    thread::park_timeout(Duration::from_secs(20));
    assert!(start.elapsed() < Duration::from_secs(10), "nothing woke it");
}
