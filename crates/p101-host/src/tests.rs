//! Tests of the hooks with a test engine in place of the game's. `GameHarness` compares each frame with the one
//! that the engine draws without us.

mod client_changes;
mod engine;
mod harness;
mod world;

use engine::{Moment, TestEngine};
use harness::GameHarness;
use std::{mem::replace, time::Instant};
use world::{Action, World};

/// Interrupts the split, then changes the world. Once hidden, the world is gone within a few frames and does not come
/// back.
#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn split_world_matches_engine_rendering() {
    const FRAMES_AFTER_HIDING: usize = 50;
    GameHarness::run(|mut harness| {
        harness.interrupt_split(|harness| harness.world = World::new(harness.engine));
        harness.interrupt_split(|harness| {
            harness.engine.test_device.reset();
            harness.engine.set_shared_state().unwrap();
        });
        for moment in [Moment::BeforeCull, Moment::BetweenBlended] {
            harness.interrupt_split(|harness| {
                harness.engine.run_at(moment, TestEngine::end_draw_loop);
            });
        }
        for action in Action::ALL {
            harness.apply(action);
        }
        assert!(harness.late_frames < FRAMES_AFTER_HIDING);
        harness.draw_until(|harness| harness.split_frames >= FRAMES_AFTER_HIDING);
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn objects_see_corrected_clock() {
    GameHarness::run(|mut harness| {
        let mut last_update = Instant::now();
        let (mut last_total, mut in_a_row) = (0., 0);
        harness.draw_until(|harness| {
            let frame_time = replace(&mut last_update, Instant::now()).elapsed();
            let game_length = frame_time.as_millis() as f32 * 0.001;
            let [length, total, global] = harness.engine.update_objects(game_length);
            let grown_by = total - replace(&mut last_total, total);
            let is_measured = |time: f32| (time - frame_time.as_secs_f32()).abs() < 1e-4;
            let is_corrected = length != game_length
                && is_measured(length)
                && is_measured(grown_by)
                && global == total;
            in_a_row = if is_corrected { in_a_row + 1 } else { 0 };
            in_a_row == 10
        });
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn nested_view_does_not_end_split() {
    GameHarness::run(|mut harness| {
        let engine = harness.engine;
        engine.run_at(Moment::BeforeFinish, TestEngine::draw_nested_view);
        harness.draw_split_frames();
    });
}

/// Shuts down at this moment of the world's view and draws until all our parts have ended. The frame after that is
/// presented by the engine alone.
fn check_shutdown(moment: Moment, shut_down: fn(&TestEngine)) {
    GameHarness::run(|mut harness| {
        harness.draw_split_frames();
        harness.engine.run_at(moment, shut_down);
        harness.draw_until(|_| GameHarness::has_shut_down());
        assert_eq!(harness.draw_frame(), 1);
    });
}

/// Here the draw loop ends right after the shutdown, and not only with the frame.
#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn shutdown_before_cull_keeps_frames_complete() {
    check_shutdown(Moment::BeforeCull, |engine| {
        GameHarness::request_shutdown();
        engine.end_draw_loop();
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn shutdown_before_finish_keeps_frames_complete() {
    check_shutdown(Moment::BeforeFinish, |_| GameHarness::request_shutdown());
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn shutdown_between_blended_keeps_frames_complete() {
    check_shutdown(Moment::BetweenBlended, |_| GameHarness::request_shutdown());
}
