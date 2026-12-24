use super::*;
use crate::{
    tests::*,
    walk::parallel_walk::{
        figure_queue::tests::open_queue,
        tests::{TEST_MXCSR, test_walk},
    },
};
use p101_engine::abi::UpdateProcess;
use std::{
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    thread::{self, sleep},
};

static WALK_COUNT: AtomicU32 = AtomicU32::new(0);
static START_COUNT: AtomicU32 = AtomicU32::new(0);
static MXCSR: AtomicU32 = AtomicU32::new(0);

extern "system-unwind" fn start_jobs(_: *mut UpdateProcess, _: *mut Node) {
    START_COUNT.fetch_add(1, Relaxed);
}

/// Panics in the second walk.
#[expect(deprecated, reason = "the only other way is assembly")]
extern "system-unwind" fn update_node(_: *mut Node, _: *mut UpdateProcess) {
    MXCSR.store(unsafe { x86_64::_mm_getcsr() }, Relaxed);
    assert!(WALK_COUNT.fetch_add(1, Relaxed) != 1, "meant to fail");
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn walks_like_game_and_starts_all_jobs() {
    in_own_process(|engine| {
        TestGame::replace(&mut engine.update_process.start_jobs, start_jobs);
        TestGame::replace(&mut engine.node.update, update_node);
        let engine = start(engine);
        let start_walker = move || {
            let walk_figures = move || FigureWalker::walk_figures(test_walk(engine), null_mut());
            thread::spawn(move || unsafe { Walker::run_as_walker(walk_figures) })
        };
        open_queue(test_walk(engine), vec![null_mut()]);
        let other_walker = JOBS_LOCK.lock();
        let walker = start_walker();
        while WALK_COUNT.load(Relaxed) < 2 {
            sleep(Duration::from_millis(1));
        }
        sleep(Duration::from_millis(20));
        assert!(!walker.is_finished() && START_COUNT.load(Relaxed) == 0);
        drop(other_walker);
        assert!(walker.join().is_err());
        assert_eq!(START_COUNT.load(Relaxed), 1, "after a panic");

        start_walker().join().unwrap();
        assert_eq!(
            START_COUNT.load(Relaxed),
            3,
            "after a figure and at the end"
        );
        assert_eq!(MXCSR.load(Relaxed), TEST_MXCSR);
    });
}
