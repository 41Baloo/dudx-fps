use super::*;
use crate::tests::*;
use std::{cell::Cell, ptr::null_mut};

thread_local! {
    static DELETED: Cell<*mut Node> = const { Cell::new(null_mut()) };
}

extern "system-unwind" fn delete(figure: *mut Node) {
    DELETED.set(figure);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn holds_a_reference_to_the_figure() {
    in_own_process(|engine| {
        let engine = start(engine);
        let layout = &engine.node;
        layout.delete.set(layout.vtable.address(), Some(delete));
        SkipGuard::create_vtable(engine).unwrap();
        let figure = fake_node(null_mut());

        let guard = unsafe { SkipGuard::new(figure) };
        let update = read_method(figure, &layout.update) as *const ();
        let update_bound = read_method(figure, &layout.update_model_bound) as *const ();
        assert_eq!(update, SkipGuard::skip_update as *const ());
        assert_eq!(
            update_bound,
            SkipGuard::skip_update_model_bound as *const ()
        );
        drop(guard);
        assert_eq!(DELETED.get(), null_mut());

        let last = unsafe { SkipGuard::new(figure) };
        layout.reference_count.set(figure, 1);
        drop(last);
        assert_eq!(DELETED.get(), figure);

        let figure = fake_node(null_mut());
        let guard = unsafe { SkipGuard::new(figure) }.unwrap();
        let vtable: *mut usize = figure.cast();
        unsafe { vtable.write(7) };
        drop(guard);
        assert_eq!(unsafe { vtable.read() }, 7);
        let count = layout.reference_count.get(figure);
        assert_eq!(count, 2, "kept below a foreign vtable");
    });
}
