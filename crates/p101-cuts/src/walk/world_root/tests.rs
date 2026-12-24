use super::*;
use crate::{
    tests::*,
    walk::frame_figures::tests::{end_frame, requires_own_walks},
};
use std::cell::Cell;

/// Which of the walks for the controllers, the flags and the bounds do nothing.
type Skipped = [bool; 3];

const NOTHING: Skipped = [false; 3];
const ONLY_BOUNDS: Skipped = [false, false, true];
const ALL: Skipped = [true; 3];

thread_local! {
    static HAS_RUN: Cell<bool> = const { Cell::new(false) };
    static SKIPPED: Cell<Skipped> = const { Cell::new(NOTHING) };
}

extern "system-unwind" fn update_controllers(_: *mut Node, _: f32) {
    HAS_RUN.set(true);
}

extern "system-unwind" fn update_flags(_: *mut Node, _: *mut u8, _: u8, _: *mut u8) {
    HAS_RUN.set(true);
}

extern "system-unwind" fn update_bounds(_: *mut Node) {
    HAS_RUN.set(true);
}

extern "system-unwind" fn update_presenter(presenter: *mut Presenter, _: *mut Timer) -> u8 {
    if !presenter.is_null() {
        SKIPPED.set(skipped(engine().presenter.world_root.get(presenter)));
    }
    0
}

fn skipped(root: *mut Node) -> Skipped {
    let (node, null) = (&engine().node, null_mut());
    unsafe {
        read_method(root, &node.update_controllers)(root, 0.0);
        let controllers = !HAS_RUN.take();
        read_method(root, &node.update_flags)(root, null, 0, null);
        let flags = !HAS_RUN.take();
        read_method(root, &node.update_ancestor_bounds)(root);
        [controllers, flags, !HAS_RUN.take()]
    }
}

/// Returns what is skipped while the game updates a scene.
fn update(presenter: *mut Presenter, timer: *mut Timer) -> Skipped {
    unsafe { UpdatePresenter::entry(presenter, timer) };
    SKIPPED.take()
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn world_root_skips_walks_during_update() {
    in_own_process(|engine| {
        let node = &mut engine.node;
        TestGame::replace(&mut node.update_controllers, update_controllers);
        TestGame::replace(&mut node.update_flags, update_flags);
        TestGame::replace(&mut node.update_ancestor_bounds, update_bounds);
        let engine = start(engine);
        let (client, presenter) = (fake_client(0), fake_object(0));
        engine.client.presenter.set(client, presenter);
        let timer = engine.client.timer.address_in(client).unwrap();
        WorldRoot::create_vtable(engine).unwrap();
        let site = UpdatePresenter::site();
        install_fake(site, update_presenter, &CUT);
        let world_root = &engine.presenter.world_root;

        let [first, second] = [(); 2].map(|()| fake_node(null_mut()));
        world_root.set(presenter, first);
        update(presenter, timer);
        world_root.set(presenter, second);
        assert_eq!(update(presenter, timer), ALL);
        assert_eq!(skipped(first), NOTHING);
        assert_eq!(skipped(second), ONLY_BOUNDS);

        end_frame(&[]);
        let other = fake_object(0);
        world_root.set(other, second);
        assert_eq!(update(other, timer), NOTHING);
        let other_timer = timer.wrapping_byte_add(8);
        assert_eq!(update(presenter, other_timer), NOTHING);
        assert!(!requires_own_walks());
        let unreadable = null_mut();
        engine.client.presenter.set(client, unreadable);
        assert_eq!(update(unreadable, timer), NOTHING);
        assert!(requires_own_walks());
        engine.client.presenter.set(client, presenter);
        engine.node.parent.set(second, first);
        assert_eq!(update(presenter, timer), NOTHING);
        engine.node.parent.set(second, null_mut());
        assert_eq!(update(presenter, timer), ALL);

        p101_hooks::Shutdown::request("the test");
        assert_eq!(update(presenter, timer), NOTHING);
    });
}
