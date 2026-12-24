use super::*;
use crate::{tests::*, waiting_figures::tests::*};
use p101_engine::{
    Engine,
    abi::{ActorManager, ControlBlock, ControlVtable},
};
use std::{
    cell::RefCell,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::null_mut,
};

/// What the game does to a figure during a gear change.
type GameAction = fn(*mut Body);

const NOTHING: GameAction = |_| ();

thread_local! {
    static CALLS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    /// The changing figure and what happens to it before and after the game collects its options.
    static CHANGE: Cell<(*mut Body, [GameAction; 2])> =
        const { Cell::new((null_mut(), [NOTHING; 2])) };
}

macro_rules! calls {
    ($($name:ident: $object:ty = $text:literal;)+) => {$(
        extern "system-unwind" fn $name(_: *mut $object) {
            CALLS.with_borrow_mut(|calls| calls.push($text));
        }
    )+};
}

calls! {
    attach_weapons: Body = "weapons";
    bind_animations: ActorManager = "bind";
    enter_scene: Body = "enter";
    drop_object: ControlBlock = "drop the body";
    drop_block: ControlBlock = "drop the block";
}

static CONTROL: ControlVtable = ControlVtable {
    drop_object,
    drop_block,
    ..EMPTY_CONTROL
};

extern "system-unwind" fn complete_part(body: *mut Body) {
    add_pending_parts(body, -1);
    CALLS.with_borrow_mut(|calls| calls.push("complete a part"));
}

extern "system-unwind" fn collect_options(_: *mut Body) {}

extern "system-unwind" fn update_avatar(_: *mut Client, object: *mut SharedPtr<ClientObject>) {
    let _object = unsafe { StrongPtr::from_game(object.read()) };
    let (figure, [before, after]) = CHANGE.get();
    before(figure);
    unsafe { CollectOptions::entry(figure) };
    after(figure);
}

fn built_figure() -> *mut Body {
    let (engine, body) = (engine(), fake_body(&CONTROL));
    let behavior = behavior_of(body);
    engine.body.model.set(body, fake_object(0));
    engine.render_behavior.body.set(behavior, body);
    set_manager(body, fake_object(0));
    let layout = &engine.figure_building;
    for file in [&layout.animation_file, &layout.resolved_path] {
        file.set(behavior, cpp_string("|Mob|WorldData|Wizard.kfm".bytes()));
    }
    body
}

/// Changes the gear of a character, and runs the step of its figure if the change waits.
fn change_gear(id: u64, figure: *mut Body, actions: [GameAction; 2]) -> Vec<&'static str> {
    let engine = engine();
    let (object, behavior) = (fake_object(0), behavior_of(figure));
    engine.object.id.set(object, id);
    engine.object.render_behavior.set(object, behavior);
    let mut object = shared_ptr(object, &EMPTY_CONTROL);
    unsafe { (*object.control).strong = 2 };
    let previous = CHANGE.replace((figure, actions));
    unsafe { UpdateAvatar::entry(null_mut(), &raw mut object) };
    let waits = id != PLAYER && !manager_of(figure).is_null();
    assert_eq!(reference_counts(&object), [1, 1 + u32::from(waits)]);
    assert!(!waits || CALLS.with_borrow(Vec::is_empty));
    on_game_thread(Queue::run_steps);
    assert_eq!(reference_counts(&object), [1, 1]);
    CHANGE.set(previous);
    CALLS.take()
}

fn install_fakes(engine: &'static mut Engine) -> &'static Engine {
    engine.figure_building.attach_weapons = fake_function(attach_weapons);
    engine.figure_building.bind_animations = fake_function(bind_animations);
    engine.figure_building.enter_scene.target = fake_function(enter_scene);
    engine.figure_building.complete_part = fake_function(complete_part);
    engine.client.update_avatar.target = fake_function(update_avatar);
    let engine = start(engine).get();
    fake_client(PLAYER);
    install_fake(UpdateAvatar::site(), update_avatar, &CUT);
    install_fake(CollectOptions::site(), collect_options, &CUT);
    engine
}

const KEPT: &[&str] = &["weapons", "bind", "enter"];

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn figure_keeps_matching_animations() {
    const NOT_HELD: GameAction = |figure| assert_eq!(body_counts(figure), RELEASED);
    let change_player: GameAction = |_| {
        assert!(change_gear(PLAYER, built_figure(), [NOTHING, NOT_HELD]).is_empty());
    };
    let remove_manager: GameAction = |figure| set_manager(figure, null_mut());
    let release_last_owner: GameAction = |figure| {
        let control = engine().figure_building.weak_self.get(figure).control;
        unsafe { (*control).strong -= 1 };
    };
    let request_other_file: GameAction = |figure| {
        let file = cpp_string("|Mob|WorldData|Horse.kfm".bytes());
        let requested_file = &engine().figure_building.animation_file;
        requested_file.set(behavior_of(figure), file);
    };
    let changes_left_to_game: [(GameAction, u32); 4] = [
        (|figure| add_pending_parts(figure, 1), 1),
        (
            |figure| engine().figure_building.needs_rebuild.set(figure, 1),
            0,
        ),
        (|figure| engine().body.model.set(figure, fake_object(0)), 0),
        (request_other_file, 0),
    ];
    in_own_process(|engine| {
        install_fakes(engine);
        for (before, calls) in [
            (NOTHING, KEPT),
            (change_player, KEPT),
            (remove_manager, &[]),
        ] {
            let figure = built_figure();
            assert_eq!(change_gear(OTHER, figure, [before, NOTHING]), calls);
            assert_eq!(body_counts(figure), RELEASED);
        }
        for (index, (change, pending)) in changes_left_to_game.into_iter().enumerate() {
            let figure = built_figure();
            let calls = change_gear(OTHER, figure, [NOTHING, change]);
            assert_eq!(calls, ["complete a part"], "{index}");
            assert_eq!(body_counts(figure), [pending, 1, 1], "{index}");
        }
        let unbuilt = built_figure();
        set_manager(unbuilt, null_mut());
        set_owner(unbuilt, OTHER);
        assert!(change_gear(OTHER, unbuilt, [NOTHING, NOT_HELD]).is_empty());
        let calls = change_gear(OTHER, built_figure(), [NOTHING, release_last_owner]);
        let drops = &["drop the body", "drop the block"];
        assert_eq!(calls, [KEPT, drops].concat());
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn interrupted_change_releases_figure() {
    in_own_process(|engine| {
        install_fakes(engine);
        let figure = built_figure();
        let throwing = [NOTHING, |_| panic!("the game throws")];
        let change = AssertUnwindSafe(|| change_gear(OTHER, figure, throwing));
        let panic = catch_unwind(change).unwrap_err();
        assert_eq!(panic.downcast_ref(), Some(&"the game throws"));
        assert!(CALLS.take().is_empty());
        assert_eq!(body_counts(figure), RELEASED);
        assert!(matches!(CURRENT_CHANGE.take(), CurrentChange::Idle));

        CURRENT_CHANGE.set(CurrentChange::Started);
        unsafe { CollectOptions::entry(figure) };
        assert_eq!(body_counts(figure), [1, 2, 1]);
        GearChange::on_frame_end();
        assert_eq!(body_counts(figure), RELEASED);
    });
}
