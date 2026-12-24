use super::*;
use std::{iter::once, sync::Arc};
use zerocopy::TryFromBytes;

fn read_records(bytes: &[u8]) -> Result<Vec<Record<'_>>, ParseError> {
    RecordReader::new(bytes).collect()
}

fn receive(receiver: &mut StreamReceiver) -> (Vec<u8>, Vec<Arc<Blob>>) {
    let mut received = Default::default();
    receiver.drain_into(|records, blobs| {
        received = (records.concat(), blobs.collect());
        Ok(())
    });
    received
}

fn snapshot(number: u32) -> SnapshotBegin {
    SnapshotBegin {
        epoch: Epoch { number },
    }
}

#[test]
fn reports_offset_of_invalid_record() {
    let (mut first, mut second) = (vec![], vec![]);
    snapshot(1).write(&mut first);
    snapshot(2).write(&mut second);
    let expected = Err(ParseError {
        offset: first.len(),
    });
    for end in 1..second.len() {
        let records = [&first, &second[..end]].concat();
        assert_eq!(read_records(&records), expected, "{end} bytes");
    }
}

#[test]
fn stops_after_the_newest_complete_frame() {
    let (mut frames, mut other_records) = (vec![], vec![]);
    for number in [1, 2] {
        let frame = Frame {
            number,
            timestamp: 10 * number,
            time: 0.,
            camera: Camera::default(),
            world_root: NodeId::new(0, 1),
        };
        frame.write(&mut frames);
    }
    let (transforms, _) = <[NodeTransform]>::try_ref_from_prefix(&frames).unwrap();
    for _ in 0..2 {
        TransformsChanged { transforms }.write(&mut other_records);
    }
    let cut_off = &frames[..frames.len() / 2 - 1];
    for end in [&[], cut_off] {
        let records = [&frames[..], &other_records, end].concat();
        let mut reader = RecordReader::new(&records).up_to_last_frame();
        assert_eq!(reader.by_ref().map(Result::unwrap).count(), 2);
        assert_eq!(reader.offset(), frames.len());
    }
    let without_frame = RecordReader::new(&other_records).up_to_last_frame();
    assert_eq!(without_frame.map(Result::unwrap).count(), 2);
}

#[test]
fn receiver_gets_all_records_that_fit() {
    const ROUNDS: usize = 20;
    const RECORDS_THAT_FIT: usize = 3;
    let (mut stream, mut receiver) = StreamSender::with_capacity(1000);
    let blobs: Vec<_> = (0..100).map(|byte| Blob::new(vec![byte])).collect();
    let transforms = |index: usize| {
        [NodeTransform {
            node: NodeId::new(index as u32, 1),
            local: Transform::default(),
        }; 5]
    };
    let payloads: Vec<_> = (0..100).map(transforms).collect();
    let record = |index: usize| TransformsChanged {
        transforms: &payloads[index],
    };
    let first_records = |count| {
        let records = (0..count).map(|index| Record::TransformsChanged(record(index)));
        let records = once(Record::SnapshotBegin(snapshot(1))).chain(records);
        Ok(records.collect::<Vec<_>>())
    };
    let mut sent = 0..;
    let mut send = |stream: &mut StreamSender| {
        let index = sent.next().unwrap();
        stream.push_with_blobs(&record(index), &blobs[index..=index]);
        stream.flush().is_ok()
    };
    let (mut received, mut received_blobs) = (vec![], vec![]);
    assert!(!stream.is_open() && stream.try_start_snapshot());
    for _ in 0..ROUNDS {
        assert!(send(&mut stream) && send(&mut stream));
        let (records, blobs) = receive(&mut receiver);
        received.extend(records);
        received_blobs.extend(blobs);
    }
    assert_eq!(read_records(&received), first_records(2 * ROUNDS));
    assert_eq!(received_blobs, blobs[..2 * ROUNDS]);

    while send(&mut stream) {}
    stream.discard_snapshot();
    receiver.drain_into(|records, _| {
        assert!(!stream.is_open() && !stream.try_start_snapshot());
        received.extend(records.concat());
        Err(MirrorFailed)
    });
    let expected = first_records(2 * ROUNDS + RECORDS_THAT_FIT);
    assert_eq!(read_records(&received), expected);

    assert!(!stream.is_open() && stream.try_start_snapshot());
    assert!(!stream.take_receiver_failure());
    stream.flush().unwrap();
    let second_snapshot = Record::SnapshotBegin(snapshot(2));
    let (records, _) = receive(&mut receiver);
    assert_eq!(read_records(&records), Ok(vec![second_snapshot]));
}
