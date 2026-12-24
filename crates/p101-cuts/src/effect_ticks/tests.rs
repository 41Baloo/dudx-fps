use super::*;
use crate::tests::*;

const FRAME: f64 = 1.0 / 128.0;

thread_local! {
    static COUNTED: RefCell<Vec<f64>> = const { RefCell::new(Vec::new()) };
}

extern "system-unwind" fn count(_: *mut Behavior, delta: f64) {
    COUNTED.with_borrow_mut(|counted| counted.push(delta));
}

/// Returns the seconds that the game counted in each of its ticks.
fn tick(id: u64, delta: f64, frames: usize) -> Vec<f64> {
    let (behavior, owner) = (fake_object(0), fake_object(0));
    engine().behavior.owner.set(behavior, owner);
    engine().object.id.set(owner, id);
    for _ in 0..frames {
        unsafe { TickEffects::entry(behavior, delta) };
        FrameCounter::advance();
    }
    COUNTED.take()
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn others_count_same_time_in_fewer_ticks() {
    in_own_process(|engine| {
        start(engine);
        fake_client(PLAYER);
        install_fake(TickEffects::site(), count, &CUT);
        assert_eq!(tick(PLAYER, FRAME, 9), [FRAME; 9]);

        let counted = tick(OTHER, FRAME, 401);
        assert_eq!(counted[0], FRAME);
        assert!((100..=102).contains(&counted.len()));
        assert!(counted[2..].iter().all(|&seconds| seconds == 4.0 * FRAME));

        let slow = tick(OTHER, 1.0 / 20.0, 9);
        assert_eq!(slow, [1.0 / 20.0; 9]);
    });
}
