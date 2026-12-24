use super::*;
use crate::tests::*;
use std::cell::Cell;

thread_local! {
    /// Whether the last update of a static object looked up its lights.
    static HAS_LOOKED_UP: Cell<bool> = const { Cell::new(false) };
}

extern "system-unwind" fn fake_update<const LOOKS_UP: bool>(_: *mut Body, delta: f64, forced: u8) {
    assert_eq!((delta, forced), (0.5, 1));
    HAS_LOOKED_UP.set(LOOKS_UP);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn looks_up_static_lights_every_fourth_frame() {
    in_own_process(|engine| {
        engine.body.update.target = fake_function(fake_update::<false>);
        start(engine);
        install_fake(UpdateStatic::site(), fake_update::<true>, &CUT);
        let body = fake_object(0);
        let update = || {
            unsafe { UpdateStatic::entry(body, 0.5, 1) };
            FrameCounter::advance();
            HAS_LOOKED_UP.get()
        };
        assert!((0..4).any(|_| update()));
        assert_eq!([(); 4].map(|()| update()), [false, false, false, true]);
    });
}
