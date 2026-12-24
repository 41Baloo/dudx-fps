use super::*;
use crate::{
    tests::*,
    waiting_figures::{
        CallbackType, CollectOptions, LoadParts, gear_change::GearChange, queue::Queue, tests::*,
    },
};
use corosensei::stack::Stack;
use p101_engine::{
    Engine,
    abi::{Client, ClientObject, FileRequest, LoadCallback, SharedPtr},
};
use p101_hooks::Shutdown;
use std::{
    cell::RefCell,
    ptr::{null_mut, without_provenance_mut},
};

const LOADED: u32 = 3;
const WHOLE_BUILD: [&str; 6] = ["rebuild", "load", "bind", "bind", "enter", "end"];

thread_local! {
    static CALLS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    /// How the requests for files end.
    static FILE_STATE: Cell<u32> = const { Cell::new(LOADED) };
}

fn log(call: &'static str) {
    CALLS.with_borrow_mut(|calls| calls.push(call));
}

/// Loads the animations at once and calls back, like the game.
extern "system-unwind" fn load_animations(body: *mut Body) {
    log("load");
    let layout = &engine().figure_building;
    let (behavior, callback) = (behavior_of(body), fake_object(0));
    set_manager(body, null_mut());
    let pointer = layout.animation_behavior.get(body);
    let control = pointer.control;
    layout.callback_behavior.set(callback, pointer);
    layout.request_state.set(behavior, FileRequest::DOWNLOADING);
    unsafe { CallbackType::entry(callback) };
    assert_eq!(layout.callback_behavior.get(callback).object, behavior);
    let state = FILE_STATE.get();
    layout.request_state.set(behavior, state);
    let [requested, default] = &layout.loaded_animations;
    requested.set(behavior, usize::from(state == LOADED));
    default.set(behavior, 1);
    unsafe { CallbackType::entry(callback) };
    let pointer = layout.callback_behavior.get(callback);
    assert_eq!(pointer.control, control);
    let behavior_left = on_game_thread(|game| unsafe { WeakPtr::new(game, &pointer) }).unwrap();
    assert_eq!(behavior_left.is_none(), pointer.object.is_null());
    if !pointer.object.is_null() {
        initialize_animations(behavior);
    }
}

/// Makes a manager and binds two sequences that take a slice each, like the game.
extern "system-unwind" fn initialize_animations(behavior: *mut RenderBehavior) -> u8 {
    let layout = &engine().render_behavior;
    let (body, manager) = (layout.body.get(behavior), fake_object(0));
    let model = engine().body.model.get(body);
    for _ in 0..2 {
        let flags = engine().node.flags.get(model);
        assert!(flags & Node::HIDDEN == 0 || CURRENT_SLICE.get().is_none());
        let start = Instant::now();
        while start.elapsed() < Initialization::SLICE_TIME {}
        unsafe { AddSequenceName::entry(null_mut()) };
        log("bind");
        layout.actor_manager.set(behavior, manager);
    }
    unsafe { EnterScene::entry(body) };
    assert_eq!(layout.actor_manager.get(behavior), manager);
    log("end");
    1
}

extern "system-unwind" fn add_sequence_name(_: *mut SequenceNames) -> *mut c_void {
    null_mut()
}

extern "system-unwind" fn enter_scene(_: *mut Body) {
    log("enter");
}

extern "system-unwind" fn callback_type(_: *mut LoadCallback) -> *const c_void {
    null_mut()
}

/// Ends a pending part like the game, for a figure whose parts are loaded at once.
extern "system-unwind" fn complete_part(body: *mut Body) {
    add_pending_parts(body, -1);
    let layout = &engine().figure_building;
    if layout.needs_rebuild.get(body) == 0 {
        return load_animations(body);
    }
    layout.needs_rebuild.set(body, 0);
    unsafe { CollectOptions::entry(body) };
    if layout.pending_parts.get(body) == 0 {
        load_animations(body);
    }
}

extern "system-unwind" fn collect_options(_: *mut Body) {
    log("rebuild");
}

extern "system-unwind" fn load_parts(body: *mut Body) {
    let layout = &engine().figure_building;
    layout.needs_rebuild.set(body, 1);
    if layout.pending_parts.get(body) == 0 {
        add_pending_parts(body, 1);
        complete_part(body);
    }
}

/// Loads other animations, like the game for a player who mounts.
extern "system-unwind" fn update_avatar(_: *mut Client, object: *mut SharedPtr<ClientObject>) {
    let object = unsafe { StrongPtr::from_game(object.read()) };
    log("gear");
    let behavior = engine().object.render_behavior.get(object.object());
    load_animations(engine().render_behavior.body.get(behavior));
}

fn install_fakes(engine: &'static mut Engine) -> &'static Engine {
    engine.client.update_avatar.target = fake_function(update_avatar);
    engine.figure_building.complete_part = fake_function(complete_part);
    engine.figure_building.initialize_animations = fake_function(initialize_animations);
    let engine = start(engine).get();
    fake_client(PLAYER);
    install_fake(LoadParts::site(), load_parts, &CUT);
    install_fake(CollectOptions::site(), collect_options, &CUT);
    install_fake(CallbackType::site(), callback_type, &CUT);
    install_fake(AddSequenceName::site(), add_sequence_name, &CUT);
    install_fake(EnterScene::site(), enter_scene, &CUT);
    engine
}

/// Makes a hidden figure whose files are loaded, and lets the game load its parts.
fn load_figure(id: u64) -> *mut Body {
    let (engine, body) = (engine(), fake_body(&EMPTY_CONTROL));
    let vtable = engine.figure_building.enter_scene.vtable().addr();
    unsafe { body.cast::<usize>().write(vtable) };
    let model = fake_node(null_mut());
    engine.node.flags.set(model, Node::HIDDEN);
    engine.body.model.set(body, model);
    engine.render_behavior.body.set(behavior_of(body), body);
    set_owner(body, id);
    unsafe { LoadParts::entry(body) };
    body
}

fn end_frame() -> Vec<&'static str> {
    on_game_thread(Queue::run_steps);
    CALLS.take()
}

/// Returns whether the game sees a hidden figure without animations that has a part to come.
fn is_unfinished(body: *mut Body) -> bool {
    let engine = engine();
    let is_hidden = engine.node.flags.get(engine.body.model.get(body)) == Node::HIDDEN;
    is_hidden && manager_of(body).is_null() && engine.figure_building.pending_parts.get(body) == 1
}

/// Builds the parts of a figure and runs the first slices of its initialization. A slice pauses
/// before its binding is logged, so the first one logs nothing.
fn pause(slices: usize) -> *mut Body {
    let body = load_figure(OTHER);
    assert!(is_unfinished(body) && CALLS.take().is_empty());
    let frames: [&[_]; 4] = [&["rebuild"], &["load"], &[], &["bind"]];
    for calls in &frames[..slices + 2] {
        assert_eq!(end_frame(), *calls);
        assert!(is_unfinished(body));
    }
    body
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn initializes_other_figures_in_slices() {
    in_own_process(|engine| {
        let engine = install_fakes(engine);
        let body = load_figure(PLAYER);
        assert_eq!(CALLS.take(), WHOLE_BUILD);
        assert_eq!(body_counts(body), RELEASED);

        let body = pause(2);
        assert_eq!(end_frame(), ["bind"]);
        assert!(is_unfinished(body));
        assert_eq!(end_frame(), ["enter", "end"]);
        assert!(!manager_of(body).is_null());
        let flags = engine.node.flags.get(engine.body.model.get(body));
        assert_eq!(flags, Node::HIDDEN);
        assert_eq!(body_counts(body), RELEASED);
        assert!(end_frame().is_empty());
        load_animations(body);
        assert_eq!(CALLS.take(), WHOLE_BUILD[1..]);

        let (body, waiting) = (pause(1), load_figure(OTHER));
        Shutdown::request("the test ends");
        assert_eq!(end_frame(), [&WHOLE_BUILD[2..], &WHOLE_BUILD].concat());
        for body in [body, waiting] {
            assert_eq!(body_counts(body), RELEASED);
        }
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn gear_change_initializes_new_animations_in_slices() {
    in_own_process(|engine| {
        let engine = install_fakes(engine);
        let body = load_figure(OTHER);
        assert!((0..10).any(|_| end_frame().is_empty() && !is_unfinished(body)));
        engine.node.flags.set(engine.body.model.get(body), 0);
        let (object, behavior) = (fake_object(0), behavior_of(body));
        engine.object.render_behavior.set(object, behavior);
        let object = shared_ptr(object, &EMPTY_CONTROL);
        let new = load_figure(OTHER);
        assert!(on_game_thread(|game| GearChange::delay(game, &object)).unwrap());
        assert_eq!(end_frame(), ["rebuild"]);
        assert_eq!(end_frame(), ["gear", "load"]);
        for calls in [&[][..], &["bind"], &["bind"]] {
            assert_eq!(end_frame(), calls);
            assert!(engine.render_behavior.actor_manager.get(behavior).is_null());
            assert_eq!(engine.node.flags.get(engine.body.model.get(body)), 0);
            assert!(is_unfinished(new));
        }
        assert_eq!(end_frame(), ["enter", "end"]);
        assert!(!engine.render_behavior.actor_manager.get(behavior).is_null());
        assert_eq!(body_counts(body), RELEASED);
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn changed_figure_is_rebuilt() {
    in_own_process(|engine| {
        install_fakes(engine);
        let body = pause(0);
        unsafe { LoadParts::entry(body) };
        assert_eq!([(); 6].map(|()| end_frame()).concat(), WHOLE_BUILD);
        let changes: [(_, unsafe extern "system-unwind" fn(*mut Body)); 3] = [
            (LOADED, load_animations),
            (FileRequest::FAILED, load_animations),
            (LOADED, LoadParts::entry),
        ];
        for (state, change) in changes {
            let body = pause(1);
            FILE_STATE.set(state);
            unsafe { change(body) };
            FILE_STATE.set(LOADED);
            assert!(is_unfinished(body));
            let _ = CALLS.take();
            let frames = [(); 7].map(|()| end_frame());
            assert_eq!(frames.concat(), [&WHOLE_BUILD[2..], &WHOLE_BUILD].concat());
            assert_eq!(body_counts(body), RELEASED);
        }
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn figure_without_owner_does_not_enter_scene() {
    in_own_process(|engine| {
        let engine = install_fakes(engine);
        mark_dropped(&engine.body.owner.get(pause(1)));
        Shutdown::request("the test ends");
        assert_eq!(end_frame(), ["bind", "bind", "end"]);
    });
}

/// Changes a figure after its first slices. Then the next step must give it up.
fn check_given_up(slices: usize, change: &dyn Fn(*mut Body)) {
    let body = pause(slices);
    change(body);
    let old = manager_of(body);
    assert!(end_frame().is_empty());
    assert_eq!(manager_of(body), old);
    assert_eq!(body_counts(body), RELEASED);
    assert!(end_frame().is_empty());
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn gives_broken_figures_up() {
    in_own_process(|engine| {
        let engine = install_fakes(engine);
        let drop_behavior =
            |body| mark_dropped(&engine.figure_building.animation_behavior.get(body));
        let add_manager = |body| set_manager(body, fake_object(0));
        let field = &engine.render_behavior.body;
        let set_body = |body| field.set(behavior_of(body), fake_object(0));
        let make_root_unreadable = |body| engine.body.model.set(body, without_provenance_mut(8));
        check_given_up(0, &drop_behavior);
        let size = Initialization::STACK_SIZE;
        let new_stack = || DefaultStack::new(size).unwrap().base();
        let free_stack = new_stack();
        check_given_up(0, &make_root_unreadable);
        assert_eq!(new_stack(), free_stack, "a call that never began is leaked");
        check_given_up(1, &add_manager);
        check_given_up(1, &set_body);
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn default_animations_count_without_requested_file() {
    in_own_process(|engine| {
        let engine = install_fakes(engine);
        let layout = &engine.figure_building;
        let set_files = |body, state, [requested, default]: [usize; 2]| {
            let behavior = behavior_of(body);
            layout.request_state.set(behavior, state);
            layout.loaded_animations[0].set(behavior, requested);
            layout.loaded_animations[1].set(behavior, default);
        };
        let check_initialized = |state, loaded| {
            set_files(pause(0), state, loaded);
            let frames = [(); 4].map(|()| end_frame());
            assert_eq!(frames.concat(), WHOLE_BUILD[2..]);
        };
        check_given_up(0, &|body| set_files(body, LOADED, [0, 0]));
        check_initialized(0, [0, 1]);
        for state in [FileRequest::DOWNLOADING, FileRequest::LOADING] {
            check_given_up(0, &|body| set_files(body, state, [0, 1]));
            check_initialized(state, [1, 1]);
        }

        FILE_STATE.set(FileRequest::FAILED);
        let body = load_figure(OTHER);
        let frames = [(); 2].map(|()| end_frame());
        assert_eq!(frames.concat(), WHOLE_BUILD);
        assert_eq!(body_counts(body), RELEASED);
    });
}
