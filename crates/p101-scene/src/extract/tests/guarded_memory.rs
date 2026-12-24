use super::*;
use crate::stream::MADE_ON_THREAD;
use p101_engine::abi::ChildArray;
use p101_hooks::testing::{TestPages, TestProcess};
use windows::Win32::System::Memory::{PAGE_GUARD, PAGE_NOACCESS, PAGE_READWRITE};

/// A copy of a value on a page of its own, which can be guarded to tell whether anything read it.
/// Such a read shuts down the hooks of the whole process.
struct GuardedValue<T>(*mut T, TestPages);

impl<T> GuardedValue<T> {
    fn copy_of(value: *mut T) -> Self {
        assert!(size_of::<T>() <= TestPages::SIZE);
        let page = TestPages::allocate(1);
        let copy: *mut T = page.at(0).as_mut_ptr();
        unsafe { copy.copy_from(value, 1) };
        Self(copy, page)
    }

    fn guard(&self) {
        self.1.protect(0, PAGE_READWRITE | PAGE_GUARD);
    }

    fn is_unread(&self) -> bool {
        self.1.protection(0).contains(PAGE_GUARD)
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn does_not_read_replaced_material_or_transform() {
    TestProcess::run(|| {
        let (mut fixture, game, root) = Fixture::new();
        let mesh = fixture.attach_mesh(root, game.mesh_with_file_shader());
        let (properties, map) = (mesh.properties, mesh.map);
        let material = GuardedValue::copy_of(properties.get().material);
        let transform = GuardedValue::copy_of(mesh.texture_transform);
        properties.edit(|properties| properties.material = material.0);
        map.edit(|map| map.transform = transform.0);
        fixture.run_until_synced();
        let new_material = TestGame::material([0.1, 0.2, 0.3], 0.75);
        properties.edit(|properties| properties.material = new_material);
        material.guard();
        fixture.run_until_synced();
        assert!(material.is_unread());
        map.edit(|map| map.transform = mesh.texture_transform);
        transform.guard();
        fixture.run_until_synced();
        assert!(transform.is_unread());
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn unreadable_material_leaves_one_mesh_to_the_game() {
    let (mut fixture, game, healthy) = Fixture::with_mesh();
    let broken = fixture.add_mesh(game.root.get());
    let material = GuardedValue::copy_of(broken.properties.get().material);
    (broken.properties).edit(|properties| properties.material = material.0);
    game.animate_property(material.0);
    fixture.run_until_synced();
    fixture.give_to_us(broken.node);
    material.1.protect(0, PAGE_NOACCESS);
    fixture.run_frame();
    assert!(fixture.is_planned(&healthy) && !fixture.is_planned(&broken));
    assert!(!fixture.is_ours(broken.node));
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn makes_no_blob_of_a_shader_with_an_unreadable_program() {
    let (mut fixture, _, mesh) = Fixture::with_mesh();
    fixture.run_until_synced();
    let code = TestPages::allocate(1);
    code.protect(0, PAGE_NOACCESS);
    let program = TestGame::program(&[0; 4]);
    program.edit(|program| program.code = code.at(0).as_mut_ptr());
    mesh.pass.edit(|pass| pass.pixel_program = program);
    let made_count = MADE_ON_THREAD.get();
    fixture.run_until(|fixture| !fixture.is_planned(&mesh));
    fixture.run_frames(40);
    assert_eq!(MADE_ON_THREAD.get(), made_count);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn does_not_read_children_of_changed_class() {
    TestProcess::run(|| {
        let (mut fixture, game, root) = Fixture::new();
        let parent = game.add_node(root, "NiNode");
        fixture.add_mesh(parent);
        fixture.run_until_synced();
        fixture.run_frame();
        let mut child = TestGame::child(parent, 0);
        let list = GuardedValue::copy_of(&mut child);
        game.init_node(parent, "NiMesh");
        let children = ChildArray {
            items: list.0,
            ..TestGame::new_children(&[child])
        };
        game.engine.node.children.set(parent, children);
        list.guard();
        assert_eq!(fixture.split().unwrap_err(), WorldFallback::SnapshotLost);
        assert!(list.is_unread());
    });
}
