use super::*;
use crate::extract::{edit_lock::EditLock, edits::EditQueue};
use p101_engine::{Engine, abi::Vtable};
use p101_hooks::{
    Address, GameMemory, VtableCopy,
    testing::{TestProcess, on_game_thread},
};
use std::{cell::RefCell, ptr::with_exposed_provenance_mut, sync::Barrier, thread};

thread_local! {
    /// The parent, the child and what the edited slot holds at that moment.
    static EDITS: RefCell<Vec<[*mut Node; 3]>> = const { RefCell::new(Vec::new()) };
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn listener_is_called_before_edits() {
    TestProcess::run(|| {
        let (_fixture, game, ..) = Fixture::with_mesh();
        let root = game.root.get();
        SceneExtraction::set_edit_listener(|_, parent, child| {
            let old = TestGame::child(parent, 1);
            EDITS.with_borrow_mut(|edits| edits.push([parent, child, old]));
        });
        let chair = game.add_node(root, "NiNode");
        let table = game.node("NiNode");
        game.set_at(root, 1, table);
        game.detach_at(root, 1);
        let expected = [
            [root, chair, null_mut()],
            [root, chair, chair],
            [root, table, chair],
            [root, table, table],
        ];
        assert_eq!(EDITS.take(), expected);
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn adds_meshes_while_their_parent_changes_in_every_frame() {
    let (mut fixture, game, root) = Fixture::new();
    let other = game.add_node(root, "NiNode");
    game.add_nodes(root, "NiNode", 1000);
    fixture.run_until_synced();
    let meshes = [root, other].map(|parent| fixture.add_mesh(parent));
    TestClock::set_step(TestClock::LITTLE_BACKGROUND);
    for _ in 0..100 {
        let guest = game.add_node(root, "NiNode");
        fixture.run_frame();
        game.detach(root, guest);
    }
    assert!(meshes.iter().all(|mesh| fixture.is_planned(mesh)));
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn finds_child_that_another_parent_should_drop() {
    let (mut fixture, game, root) = Fixture::new();
    let [parent, other] = [(); 2].map(|()| game.add_node(root, "NiBillboardNode"));
    let mesh = fixture.add_mesh(parent);
    fixture.run_until_synced();
    fixture.give_to_us(parent);
    game.detach(other, mesh.node);
    fixture.run_frame();
    assert!(!fixture.is_ours(parent));
    fixture.run_until_synced();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn nothing_is_read_while_another_thread_edits() {
    let (mut fixture, ..) = Fixture::with_mesh();
    fixture.run_frame();
    EditLock::begin_edit();
    assert_eq!(fixture.split().unwrap_err(), WorldFallback::EditRunning);
    for _ in 0..200 {
        fixture.run_frame();
        assert!(fixture.plan.is_none());
    }
    assert_eq!(fixture.split().unwrap_err(), WorldFallback::EditRunning);
    EditLock::end_edit();
    fixture.run_until_synced();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn split_sees_edits_after_the_update() {
    let (mut fixture, game, mesh) = Fixture::with_mesh();
    let root = game.root.get();
    let [detached, child] = [(); 2].map(|()| game.node("NiNode"));
    fixture.run_frame();
    game.attach_on_other_thread(detached, child);
    assert_eq!(fixture.split().unwrap().game_subtrees, [mesh.node]);

    fixture.run_frame();
    fixture.add_mesh(child);
    game.attach(root, detached);
    assert_eq!(fixture.split().unwrap_err(), WorldFallback::EditPending);
    fixture.run_until_synced();

    fixture.run_frame();
    game.detach_without_hook(root, mesh.node);
    assert_eq!(fixture.split().unwrap_err(), WorldFallback::SnapshotLost);
    assert!(!fixture.extractor.has_snapshot());
    fixture.run_until_synced();

    let edit = |count| (0..count).for_each(|_| game.attach(detached, null_mut()));
    fixture.run_frame();
    edit(EditQueue::MAX_EDITS);
    assert_eq!(fixture.split().unwrap_err(), WorldFallback::EditPending);
    fixture.run_until_synced();

    fixture.run_frame();
    edit(EditQueue::MAX_EDITS + 1);
    assert_eq!(fixture.split().unwrap_err(), WorldFallback::SnapshotLost);
    fixture.run_until_synced();
    edit(EditQueue::MAX_EDITS + 1);
    assert_eq!(fixture.run_until_error(), ExtractError::EditsMissed);
    fixture.run_until_synced();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn another_thread_edits_only_between_updates() {
    let (mut fixture, game, ..) = Fixture::with_mesh();
    let root = game.root.get();
    let copy = VtableCopy::new(game.engine, []).unwrap();
    assert!(unsafe { copy.install_on(root) });
    fixture.run_until_synced();

    let (address, start) = (root.expose_provenance(), Barrier::new(2));
    thread::scope(|scope| {
        let read = |_: GameMemory<'_>| {
            let edit = scope.spawn(|| {
                start.wait();
                TestGame::reserve(with_exposed_provenance_mut(address), 500);
            });
            start.wait();
            thread::sleep(Duration::from_millis(50));
            assert!(!edit.is_finished());
            Ok(())
        };
        on_game_thread(|game| EditLock::read(game, read).unwrap());
    });
    assert_eq!(TestGame::child_array(root).capacity, 500);
    fixture.run_until_synced();
}

/// Copies the vtable of plain nodes, with a method of somebody else in a slot that we hook.
fn foreign_vtable(engine: &Engine) -> *mut Vtable<Node> {
    unsafe extern "system-unwind" fn attach(_: *mut Node, _: *mut Node, _: u8) {}
    let class: *mut [usize; Node::METHOD_COUNT] = engine.node.vtable.address().cast();
    let vtable = Box::into_raw(Box::new(class.get())).cast();
    let slot = &engine.node.attach_child.slot;
    slot.set(vtable, Some(attach));
    vtable
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn notices_missed_edits_and_edits_on_another_thread() {
    let (mut fixture, game, root) = Fixture::new();
    let parent = game.add_node(root, "NiNode");
    let spare_mesh = game.mesh();
    fixture.meshes.insert(spare_mesh.node, spare_mesh);
    fixture.run_until_synced();

    let address = Address::from_ptr(parent);
    let missed_edit = ExtractError::ChangedWithoutEdit(address);
    game.attach_without_hook(parent, spare_mesh.node);
    assert_eq!(fixture.run_until_error(), missed_edit);
    fixture.run_until_synced();
    game.detach_without_hook(parent, spare_mesh.node);
    assert_eq!(fixture.run_until_error(), missed_edit);
    fixture.run_until_synced();
    game.attach_on_other_thread(parent, null_mut());
    let edit_on_other_thread = ExtractError::EditOnOtherThread(address);
    assert_eq!(fixture.run_until_error(), edit_on_other_thread);
    fixture.run_until_synced();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn notices_replaced_vtables() {
    let (mut fixture, game, root) = Fixture::new();
    let parent = game.add_node(root, "NiNode");
    let leaf = fixture.add_mesh(parent).node;
    fixture.run_until_synced();
    for changed in [parent, leaf] {
        let vtable: *mut *mut Vtable<Node> = changed.cast();
        let class_vtable = vtable.get();
        vtable.set(foreign_vtable(&game.engine));
        let [first, second] = [(); 2].map(|()| fixture.run_until_error());
        let changed = Address::from_ptr(changed);
        assert_matches!(first, ExtractError::VtableChanged { node, .. } if node == changed);
        assert_matches!(second, ExtractError::UnhookedVtable { .. });
        vtable.set(class_vtable);
        fixture.run_until_synced();
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn notices_missed_edit_above_our_unit() {
    /// Some more than from one check of a unit of ours to the next, and far fewer than until all nodes
    /// were checked.
    const FRAMES: usize = 12;
    let (mut fixture, game, root) = Fixture::new();
    let subtree = game.add_node(root, "NiNode");
    let parent = game.add_node(subtree, "NiNode");
    let mesh = fixture.add_mesh(parent);
    fixture.add_idle_nodes();
    fixture.run_until_synced();
    fixture.give_to_us(mesh.node);
    game.detach_without_hook(subtree, parent);
    game.attach_without_hook(subtree, game.node("NiNode"));
    let error = (0..FRAMES).find_map(|_| fixture.try_frame().err());
    let missed_edit = ExtractError::ChangedWithoutEdit(Address::from_ptr(subtree));
    assert_eq!(error, Some(missed_edit));
}
