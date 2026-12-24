use super::*;
use crate::{frame_counter::FrameCounter, tests::*};
use std::ptr::{dangling_mut, null_mut};

/// Ends a frame whose scene walk had these figures in its queue.
pub(in crate::walk) fn end_frame(queue: &[*mut Node]) {
    FrameFigures::with(|frame| {
        frame.queued = queue.to_vec();
        frame.end_frame();
    });
    FrameCounter::advance();
}

pub(in crate::walk) fn requires_own_walks() -> bool {
    FrameFigures::with(|frame| frame.requires_own_walks)
}

/// Tracks the figure of a new body with this owner.
pub(in crate::walk) fn track_body(frame: &mut FrameFigures, owner: u64, figure: *mut Node) {
    let body = fake_object(0);
    set_owner(body, owner);
    on_game_thread(|game| frame.track_player(game, body, figure)).unwrap();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn figure_that_camera_follows_walks_itself() {
    in_own_process(|engine| {
        let engine = start(engine);
        fake_client(PLAYER);
        let (parent, root) = (&engine.node.parent, fake_node(null_mut()));
        let [other, carrier] = [(); 2].map(|()| fake_node(root));
        let player = fake_node(carrier);
        let mut frame = FrameFigures::default();
        frame.queued.extend([other, carrier, player]);
        frame.end_frame();
        let skippable = |frame: &FrameFigures| {
            let mut figures = vec![other, carrier, player];
            on_game_thread(|game| figures.retain(|&figure| frame.can_skip_own_walk(game, figure)));
            figures
        };

        track_body(&mut frame, OTHER, other);
        assert_eq!(skippable(&frame), [], "the player is unknown");
        track_body(&mut frame, PLAYER, player);
        assert_eq!(skippable(&frame), [other]);
        parent.set(player, root);
        assert_eq!(skippable(&frame), [other, carrier]);
        for broken in [player, dangling_mut()] {
            parent.set(root, broken);
            let followed = on_game_thread(|game| frame.player_or_carrier(game));
            assert_eq!(followed, None);
            assert_eq!(skippable(&frame), [other, carrier]);
        }
    });
}
