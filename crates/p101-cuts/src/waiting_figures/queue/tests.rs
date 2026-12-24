use super::*;
use crate::{
    tests::*,
    uploads::UNFINISHED_SINCE,
    waiting_figures::{shared_ptr::StrongPtr, tests::*},
};
use p101_engine::abi::{Client, SharedPtr};
use p101_hooks::Shutdown;
use std::ptr::null_mut;

thread_local! {
    static FINISHED: RefCell<Vec<*mut Body>> = const { RefCell::new(Vec::new()) };
    static CHANGED: RefCell<Vec<*mut ClientObject>> = const { RefCell::new(Vec::new()) };
}

extern "system-unwind" fn complete_part(body: *mut Body) {
    add_pending_parts(body, -1);
    FINISHED.with_borrow_mut(|finished| finished.push(body));
}

extern "system-unwind" fn update_avatar(_: *mut Client, object: *mut SharedPtr<ClientObject>) {
    let object = unsafe { StrongPtr::from_game(object.read()) };
    CHANGED.with_borrow_mut(|changed| changed.push(object.object()));
}

fn add_figure(has_manager: bool) -> *mut Body {
    let body = fake_body(&EMPTY_CONTROL);
    if has_manager {
        set_manager(body, fake_object(0));
    }
    set_owner(body, OTHER);
    on_game_thread(|game| NewFigure::delay_if_new(game, body)).unwrap();
    body
}

fn end_frame() -> Vec<*mut Body> {
    on_game_thread(Queue::run_steps);
    FINISHED.take()
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn finishes_one_new_figure_per_frame() {
    in_own_process(|engine| {
        engine.figure_building.complete_part = fake_function(complete_part);
        let engine = start(engine).get();
        fake_client(PLAYER);
        assert_eq!(body_counts(add_figure(true)), RELEASED);
        let figures = [(); 5].map(|()| add_figure(false));
        let [loading, first, deleted, ownerless, last] = figures;
        add_pending_parts(loading, 1);
        mark_dropped(&engine.figure_building.weak_self.get(deleted));
        mark_dropped(&engine.body.owner.get(ownerless));
        assert_eq!(end_frame(), [first]);
        assert_eq!(body_counts(first), RELEASED);
        assert_eq!(body_counts(deleted), [1, 0, 1]);
        assert!(end_frame().is_empty());
        assert_eq!(body_counts(ownerless), RELEASED);
        assert_eq!(end_frame(), [last]);
        assert!(end_frame().is_empty());

        Shutdown::request("the test ends");
        assert_eq!(end_frame(), [loading]);
        assert_eq!(body_counts(loading), [1, 1, 1]);
    });
}

/// Makes an object with a figure that is built.
fn new_object() -> SharedPtr<ClientObject> {
    let (engine, object, behavior) = (engine(), fake_object(0), fake_object(0));
    engine.object.render_behavior.set(object, behavior);
    let manager = &engine.render_behavior.actor_manager;
    manager.set(behavior, fake_object(0));
    shared_ptr(object, &EMPTY_CONTROL)
}

fn delay_gear_change(object: &SharedPtr<ClientObject>) -> bool {
    on_game_thread(|game| GearChange::delay(game, object)).unwrap()
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn one_gear_change_runs_per_frame() {
    in_own_process(|engine| {
        engine.client.update_avatar.target = fake_function(update_avatar);
        let engine = start(engine).get();
        fake_client(PLAYER);
        let change = || {
            on_game_thread(Queue::run_steps);
            CHANGED.take()
        };
        let objects = [(); 8].map(|()| new_object());
        assert!(objects.iter().chain(&objects).all(delay_gear_change));
        let [first, deleted, others @ ..] = &objects;
        let others = others.each_ref().map(|other| other.object);
        mark_dropped(deleted);
        let reused = shared_ptr(deleted.object, &EMPTY_CONTROL);
        assert!(delay_gear_change(&reused));
        let without_figure = shared_ptr(fake_object(0), &EMPTY_CONTROL);
        assert!(!delay_gear_change(&without_figure));
        assert_eq!(change(), [first.object]);
        Queue::with(|queue| {
            for ready_since in queue.0.iter_mut().filter_map(|it| it.ready_since.as_mut()) {
                *ready_since -= 2 * Queue::WAIT_PER_STEP;
            }
        });
        assert_eq!(change(), others[..3]);

        Shutdown::request("the test ends");
        assert_eq!(change(), [&others[3..], &[reused.object]].concat());
        assert!(delay_gear_change(first));
        TestGame::write_global(&engine.client.instance, null_mut());
        assert!(change().is_empty());
        assert_eq!(reference_counts(first), [1, 1]);
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn limits_wait_for_loader_and_uploads() {
    in_own_process(|engine| {
        let engine = start(engine).get();
        let layout = &engine.figure_building;
        fake_client(PLAYER);
        let body = add_figure(false);
        let mut figure = Queue::with(|queue| queue.0.pop_front()).unwrap();
        let is_ready_after = |figure: &mut WaitingFigure, wait: Duration| {
            let now = figure.loaded_since + wait;
            on_game_thread(|game| figure.update_ready_since(game, now));
            figure.ready_since.is_some()
        };
        let check_limit = |figure: &mut WaitingFigure, limit: Duration| {
            assert!(!is_ready_after(figure, limit - Duration::from_millis(1)));
            assert!(is_ready_after(figure, limit));
        };

        let manager = fake_object(0);
        TestGame::write_global(&layout.resource_manager, manager);
        assert!(is_ready_after(&mut figure, Duration::ZERO));
        layout.load_lock.set(manager, [0, 0, 0, 1]);
        check_limit(&mut figure, WaitingFigure::MAX_LOADER_WAIT);
        let start = figure.loaded_since;
        add_pending_parts(body, 1);
        assert!(!is_ready_after(&mut figure, WaitingFigure::MAX_LOADER_WAIT));
        assert_eq!(figure.loaded_since, start + WaitingFigure::MAX_LOADER_WAIT);
        add_pending_parts(body, -1);

        let Step::CompletePart(part) = figure.step else {
            panic!("a new figure waits for another step");
        };
        let behavior = layout.animation_behavior.get(body);
        let behavior = on_game_thread(|game| unsafe { WeakPtr::new(game, &behavior) });
        let behavior = behavior.unwrap().unwrap();
        figure.step = Step::BeginInitialization { part, behavior };
        UNFINISHED_SINCE.set(Some(Instant::now()));
        assert!(is_ready_after(&mut figure, Duration::ZERO));
        engine.body.placeholder.set(body, fake_object(0));
        check_limit(&mut figure, WaitingFigure::MAX_UPLOAD_WAIT);
        UNFINISHED_SINCE.set(None);
        assert!(is_ready_after(&mut figure, Duration::ZERO));
    });
}
