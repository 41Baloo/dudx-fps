use crate::test_scene::TestScene;
use p101_mirror::live::LiveMirror;
use p101_scene::stream::{MirrorFailed, NodeDestroyed, NodeId};

/// Hands over records that name no blobs, in two parts, as a full round of the queue does.
fn process(mirror: &mut LiveMirror, records: &[u8]) -> Result<(), MirrorFailed> {
    mirror.process(records.split_at(records.len() / 2).into(), [])
}

#[test]
fn waits_for_new_snapshot_after_errors() {
    let plans = LiveMirror::plan_queue();
    let mut mirror = LiveMirror::new(plans.clone(), 2);
    for epoch in 1..=3 {
        let mut scene = TestScene::in_epoch(epoch);
        scene.frame_count = 7;
        assert_eq!(process(&mut mirror, &scene.finish_frame()), Ok(()));
        let plan = plans.pop().unwrap();
        assert_eq!((plan.epoch.number, plan.number), (epoch, 8));

        assert_eq!(process(&mut mirror, &scene.finish_frame()), Ok(()));
        assert_eq!(plans.len(), 1);
        let records = if epoch == 1 {
            let node = NodeId::new(7, 1);
            scene.send(NodeDestroyed { node });
            scene.finish_frame()
        } else {
            [scene.finish_frame(), vec![0xff; 32]].concat()
        };
        assert_eq!(process(&mut mirror, &records), Err(MirrorFailed));
        assert!(plans.is_empty());

        assert_eq!(process(&mut mirror, &scene.finish_frame()), Ok(()));
        assert!(plans.is_empty());
    }
}

#[test]
fn keeps_the_newest_plans_until_the_end() {
    let plans = LiveMirror::plan_queue();
    let mut mirror = LiveMirror::new(plans.clone(), 2);
    let mut scene = TestScene::new();
    for _ in 0..9 {
        assert_eq!(process(&mut mirror, &scene.finish_frame()), Ok(()));
    }
    assert_eq!(plans.pop().unwrap().number, 2);
    drop(mirror);
    assert!(plans.is_empty());
}
