use super::*;
use crate::tests::with_saved_client;
use p101_hooks::testing::{FieldAccess, new_object};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

static DELETED_COUNT: AtomicU32 = AtomicU32::new(0);

extern "system-unwind" fn delete(_: *mut Node) {
    DELETED_COUNT.fetch_add(1, Relaxed);
}

#[test]
#[ignore = "run by `cargo xtask check-client FOLDER`"]
fn guard_keeps_its_figure_alive() {
    with_saved_client(
        |_| (),
        |engine| {
            let node = &engine.node;
            node.delete.set(node.vtable.address(), Some(delete));
            SkipGuard::create_vtable(engine).unwrap();
            let figure = new_object(node.vtable.address().addr(), 0x300);
            for is_last_holder in [false, true] {
                node.reference_count.set(figure, 1);
                let guard = unsafe { SkipGuard::new(figure) }.unwrap();
                if is_last_holder {
                    node.reference_count.set(figure, 1);
                }
                drop(guard);
                assert_eq!(DELETED_COUNT.load(Relaxed), u32::from(is_last_holder));
            }
        },
    );
}
