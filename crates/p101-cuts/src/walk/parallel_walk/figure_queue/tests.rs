use super::*;
use crate::{
    frame_counter::FrameCounter,
    tests::*,
    walk::{
        frame_figures::tests::{end_frame, track_body},
        parallel_walk::{out_of_view::tests::World, tests::test_walk},
    },
};
use p101_hooks::testing::TestProcess;
use std::{
    ptr::null_mut,
    thread::{self, sleep, yield_now},
    time::Duration,
};

/// Opens the queue with figures that have no [`SkipGuard`].
pub(in crate::walk::parallel_walk) fn open_queue(walk: ParallelWalk, figures: Vec<*mut Node>) {
    *FigureQueue::lock() = FigureQueue {
        walk: Some(walk),
        figures,
    };
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn closing_waits_for_walker() {
    in_own_process(|engine| {
        let walk = test_walk(start(engine));
        open_queue(walk, vec![null_mut(); 2]);
        let walker = FigureQueue::add_walker().unwrap();
        let second = on_game_thread(|game| QueueGuard::open(game, null_mut(), walk));
        assert!(second.unwrap().is_none());
        let game = thread::spawn(|| {
            drop(QueueGuard {
                skip_guards: Vec::new(),
            })
        });
        while FigureQueue::lock().walk.is_some() {
            yield_now();
        }
        assert!(FigureQueue::take_figure().is_none());
        sleep(Duration::from_millis(20));
        assert!(!game.is_finished());
        drop(walker);
        game.join().unwrap();
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn hands_out_figures_in_scene_order() {
    TestProcess::run(|| {
        let world = World::new();
        let (engine, root) = (world.engine, world.root);
        let [first, out_of_view, last] = [(); 3].map(|()| world.new_figure_out_of_view());
        SkipGuard::create_vtable(engine).unwrap();
        FrameFigures::with(|frame| track_body(frame, PLAYER, fake_node(root)));
        end_frame(&[out_of_view]);
        while FrameCounter::is_due(out_of_view) {
            FrameCounter::advance();
        }
        let figures = [first, out_of_view, last];
        for figure in figures {
            FrameFigures::with(|frame| frame.add_update(figure, false));
        }
        set_children(root, &figures);
        let guard = on_game_thread(|game| QueueGuard::open(game, root, test_walk(engine)));
        let _guard = guard.unwrap().unwrap();
        let queued = FrameFigures::with(|frame| frame.queued.clone());
        assert_eq!(queued, figures);
        let taken = [(); 3].map(|()| FigureQueue::take_figure());
        assert_eq!(taken, [Some(first), Some(last), None]);
    });
}
