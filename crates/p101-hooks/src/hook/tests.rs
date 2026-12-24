use super::{
    test_vtable::{FEATURE, TestMethod, TestVtable, add_one},
    *,
};
use crate::{
    Address, Game, Scope, Walker,
    testing::{TestProcess, on_game_thread},
};
use std::{
    cell::Cell,
    panic::catch_unwind,
    sync::atomic::{AtomicU32, Ordering::SeqCst},
    thread,
};
use windows::Win32::System::Memory::PAGE_READONLY;

extern "system-unwind" fn foreign_method(value: u32) -> u32 {
    value
}

fn replace_zero(_: Game<'_>, value: u32) -> Decision<u32, u32> {
    match value {
        0 => Decision::Replace(100),
        _ => Decision::Forward(value),
    }
}

fn check_sum(_: Game<'_>, value: u32, result: u32) {
    assert_eq!(result, value + 1);
}

fn forward(_: u32) -> Decision<(), u32> {
    Decision::Forward(())
}

#[test]
fn runs_in_every_slot_until_shutdown() {
    static CLOSED: AtomicU32 = AtomicU32::new(0);
    fn count() {
        CLOSED.fetch_add(1, SeqCst);
    }
    crate::hook_site!(EverySlot(value: u32) -> u32, game before replace_zero, after check_sum, closed count);
    TestProcess::run(|| {
        let vtable = TestVtable::new(&[add_one, add_one]);
        vtable.pages.protect(0, PAGE_READONLY);
        let hooks = vtable.bind(EverySlot::site(), &[0, 1]);

        hooks.install().unwrap();
        assert_eq!(vtable.pages.protection(0), PAGE_READONLY);
        assert_eq!(hooks.foreign_function(), None);
        assert_eq!([0, 1].map(|index| vtable.call(index, 0)), [1, 1]);
        on_game_thread(|_| ());
        assert_eq!([0, 1].map(|index| vtable.call(index, 0)), [100, 100]);
        let other_thread = thread::spawn(|| unsafe { EverySlot::entry(0) });
        assert_eq!(other_thread.join().unwrap(), 1);
        assert_eq!(vtable.call(1, 7), 8);

        assert_eq!(CLOSED.load(SeqCst), 0);
        assert!(!Shutdown::is_requested());
        Shutdown::request("the test");
        assert_eq!([0, 1].map(|index| vtable.call(index, 0)), [1, 1]);
        assert_eq!(CLOSED.load(SeqCst), 2);
        assert!(matches!(hooks.install(), Err(HookError::ShuttingDown)));
    });
}

#[test]
fn walker_threads_run_only_walker_hooks() {
    fn before_walker(_: Walker<'_>, _: u32) -> Decision<(), u32> {
        Decision::Replace(100)
    }
    crate::hook_site!(GameHook(value: u32) -> u32, game before replace_zero);
    crate::hook_site!(WalkerHook(value: u32) -> u32, walker before before_walker);
    GameHook::site().bind_fake(add_one, &FEATURE);
    WalkerHook::site().bind_fake(add_one, &FEATURE);
    let call = || unsafe { [GameHook::entry(0), WalkerHook::entry(0)] };
    assert_eq!(call(), [1, 1]);
    assert_eq!(unsafe { Walker::run_as_walker(call) }, [1, 100]);
    assert_eq!(call(), [1, 1]);
    assert_eq!(on_game_thread(|_| call()), [100, 100]);
}

#[test]
fn incomplete_set_is_refused_or_shuts_down() {
    crate::hook_site!(First(value: u32) -> u32, game before replace_zero);
    crate::hook_site!(Second(value: u32) -> u32, game before replace_zero);
    TestProcess::run(|| {
        let vtable = TestVtable::new(&[add_one, foreign_method]);
        let mut hooks = vtable.bind(First::site(), &[0]);
        hooks.0.extend(vtable.bind(Second::site(), &[1]).0);
        assert!(matches!(
            hooks.install(),
            Err(HookError::UnexpectedPointer { .. })
        ));
        let found = |method: TestMethod| Some(FunctionAddress(Address::from_function(method)));
        assert_eq!(hooks.foreign_function(), found(add_one));
        assert!(!Shutdown::is_requested());

        hooks.0[1].slot = hooks.0[0].slot;
        assert!(matches!(hooks.install(), Err(HookError::ShuttingDown)));
        assert!(Shutdown::is_requested());
        assert!(*HookSet::lock_installed() == hooks.0[..1]);
        let first = First::site().replacement;
        assert_eq!(hooks.foreign_function(), found(first));
        let [first, foreign] = [first, foreign_method].map(Address::from_function);
        unsafe { vtable.slot(0).compare_exchange(first, foreign) }.unwrap();
        assert_eq!(hooks.foreign_function(), found(foreign_method));
    });
}

/// A panic stands here for a C++ exception of the game: it passes the hook and drops what `through`
/// holds.
#[test]
fn game_exception_unwinds_through_hook() {
    thread_local! {
        static IS_INSIDE: Cell<bool> = const { Cell::new(false) };
    }
    unsafe fn call_in_scope((): (), original: TestMethod, value: u32) -> u32 {
        let _scope = Scope::enter(&IS_INSIDE, true);
        unsafe { original(value) }
    }
    extern "system-unwind" fn throw(_: u32) -> u32 {
        assert!(!IS_INSIDE.get(), "an exception of the game");
        0
    }
    crate::hook_site!(Throw(value: u32) -> u32, any before forward, through call_in_scope);
    Throw::site().bind_fake(throw, &FEATURE);
    let panic = catch_unwind(|| unsafe { Throw::entry(0) }).unwrap_err();
    assert_eq!(panic.downcast_ref(), Some(&"an exception of the game"));
    assert!(!IS_INSIDE.get());
}
