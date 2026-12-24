use super::*;
use crate::tests::*;
use p101_engine::abi::{Body, ClientObject, TickBehavior};
use std::{cell::Cell, ptr::null_mut};

const HEIGHT_WORD: usize = 2;
const PITCH_WORD: usize = 3;
const ROLL_WORD: usize = 4;
const YAW_WORD: usize = 5;

/// The words of a [`MovementState`] in which a 1 means that something moves the object: both flags,
/// the queued messages, the callback and the mode.
const BUSY_WORDS: [usize; 7] = [0, 1, 6, 7, 10, 11, 25];
const QUIET_WORD: usize = 2;

thread_local! {
    static HAS_RUN: Cell<bool> = const { Cell::new(false) };
    /// The height at which each tick of the game places this body.
    static GROUND: Cell<Option<(*mut Body, f32)>> = const { Cell::new(None) };
}

extern "system-unwind" fn game_tick(_: *mut Behavior, _: f64) {
    HAS_RUN.set(true);
    if let Some((body, height)) = GROUND.get() {
        let mut placement = engine().body.placement.get(body);
        placement.position[2] = height;
        engine().body.placement.set(body, placement);
    }
}

struct IdleObject {
    tick: TickBehavior,
    behavior: *mut Behavior,
    owner: *mut ClientObject,
    body: *mut Body,
}

impl IdleObject {
    fn new(site: &'static p101_hooks::HookSite<TickBehavior>) -> Self {
        install_fake(site, game_tick, &CUT);
        let object = Self {
            tick: site.replacement,
            behavior: fake_object(0),
            owner: fake_object(0),
            body: fake_object(0),
        };
        let engine = engine();
        engine.behavior.owner.set(object.behavior, object.owner);
        engine
            .object
            .render_behavior
            .set(object.owner, fake_object(0));
        object.set_body(object.body);
        object
    }

    fn set_body(&self, body: *mut Body) {
        let render_behavior = engine().object.render_behavior.get(self.owner);
        engine().render_behavior.body.set(render_behavior, body);
    }

    fn tick_runs(&self) -> bool {
        unsafe { (self.tick)(self.behavior, 0.007) };
        HAS_RUN.take()
    }

    /// Ticks until all but the checks are skipped, and ends with a check.
    fn settle(&self) {
        for _ in 0..16 {
            self.tick_runs();
        }
        assert!((0..8).any(|_| self.tick_runs()));
    }

    fn assert_only_checks_run(&self) {
        self.settle();
        for tick in 1..=24 {
            assert_eq!(self.tick_runs(), tick % 8 == 0);
        }
    }

    fn assert_two_ticks_run_after(&self, change: impl Fn()) {
        self.settle();
        change();
        assert_eq!([(); 3].map(|()| self.tick_runs()), [true, true, false]);
    }

    fn assert_all_ticks_run_between(&self, change: impl Fn(), revert: impl Fn()) {
        self.settle();
        change();
        assert!((0..20).all(|_| self.tick_runs()));
        revert();
        self.assert_only_checks_run();
    }

    /// The ground rises in each tick, then only in every tenth.
    fn assert_body_stays_on_moving_ground(&self) {
        self.settle();
        for tick in 0..300 {
            let height = if tick < 150 { tick } else { tick / 10 * 10 } as f32;
            GROUND.set(Some((self.body, height)));
            self.tick_runs();
            let placement = engine().body.placement.get(self.body);
            assert!(tick < 7 || placement.position[2] == height, "{tick}");
        }
        GROUND.take();
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn skips_only_ticks_without_any_change() {
    in_own_process(|engine| {
        let engine = start(engine);
        fake_client(1);
        let placement = &engine.body.placement;
        let objects = [TickMovement::site(), TickSlope::site()].map(IdleObject::new);
        for object in &objects {
            object.assert_only_checks_run();
            for word in [0, 1, HEIGHT_WORD, YAW_WORD] {
                object.assert_two_ticks_run_after(|| flip(placement, object.body, word));
            }
            object.assert_body_stays_on_moving_ground();
            object.settle();
            object.set_body(null_mut());
            assert!(object.tick_runs());
            object.set_body(object.body);
            assert!(object.tick_runs() && object.tick_runs());
        }

        let [moving, tilting] = objects;
        let flip_word = |word| flip(&engine.behavior.movement_state, moving.behavior, word);
        for word in BUSY_WORDS {
            moving.assert_all_ticks_run_between(|| flip_word(word), || flip_word(word));
        }
        moving.assert_two_ticks_run_after(|| flip_word(QUIET_WORD));
        let set_id = |id| engine.object.id.set(moving.owner, id);
        moving.assert_all_ticks_run_between(|| set_id(1), || set_id(0));

        for word in [PITCH_WORD, ROLL_WORD] {
            tilting.assert_two_ticks_run_after(|| flip(placement, tilting.body, word));
        }
        let set_speeds = |speeds| engine.behavior.slope_speeds.set(tilting.behavior, speeds);
        tilting.assert_all_ticks_run_between(
            || set_speeds([0.0, 0.0, -2e-4]),
            || set_speeds([5e-5; 3]),
        );
    });
}
