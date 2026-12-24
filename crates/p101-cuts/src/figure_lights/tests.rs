use super::*;
use crate::tests::*;
use std::{
    cell::RefCell,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::null_mut,
};

/// What the game does while it adds a figure.
type GameAction = fn(*mut Node);

const DEFERRED: u8 = 3;
const RESULT: u8 = 7;

thread_local! {
    static WALKED: RefCell<Vec<*mut Node>> = const { RefCell::new(Vec::new()) };
    static CURRENT_ADD: Cell<Option<(*mut Node, GameAction)>> = const { Cell::new(None) };
}

extern "system-unwind" fn walk(node: *mut Node, _: *mut EffectState) {
    WALKED.with_borrow_mut(|walked| walked.push(node));
}

extern "system-unwind" fn update_effects(node: *mut Node) {
    unsafe { UpdateEffectsDown::entry(node, null_mut()) }
}

extern "system-unwind" fn add_to_scene(
    _: *mut Presenter,
    _: *mut SharedPtr<Body>,
    _: *mut *mut Node,
    is_deferred: u8,
) -> u8 {
    assert_eq!(is_deferred, DEFERRED);
    let (root, action) = CURRENT_ADD.get().unwrap();
    action(root);
    RESULT
}

fn add(root: *mut Node, action: GameAction) -> (Option<u8>, Vec<*mut Node>) {
    CURRENT_ADD.set(Some((root, action)));
    let mut body = shared_ptr(fake_object(0), &EMPTY_CONTROL);
    engine().body.model.set(body.object, root);
    let add = || unsafe { AddToScene::entry(null_mut(), &raw mut body, null_mut(), DEFERRED) };
    let result = catch_unwind(AssertUnwindSafe(add)).ok();
    assert!(ENTERING_FIGURE.take().is_none());
    (result, WALKED.take())
}

/// Updates the entering figure twice, then its parent.
fn update_all(root: *mut Node) {
    for node in [root, root, engine().node.parent.get(root)] {
        update_effects(node);
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn walks_entering_figure_once_for_lights() {
    in_own_process(|engine| {
        engine.node.update_effects = fake_function(update_effects);
        let engine = start(engine);
        install_fake(AddToScene::site(), add_to_scene, &CUT);
        install_fake(UpdateEffectsDown::site(), walk, &CUT);
        let parent = fake_node(fake_node(null_mut()));
        let root = fake_node(parent);
        assert_eq!(add(root, update_all), (Some(RESULT), vec![parent, root]));
        assert_eq!(add(root, |_| {}), (Some(RESULT), vec![]));
        let throwing: GameAction = |root| {
            update_effects(root);
            panic!("the game throws");
        };
        assert_eq!(add(root, throwing), (None, vec![]));
        engine.node.parent.set(root, null_mut());
        let walked = vec![root, root, null_mut()];
        assert_eq!(add(root, update_all), (Some(RESULT), walked));
    });
}
