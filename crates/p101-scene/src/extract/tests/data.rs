use super::*;
use crate::extract::buffer_copies::{BufferCopies, MissingCopy};
use p101_engine::abi::{Vtable, mesh::DataStream};
use std::{
    sync::atomic::{
        AtomicPtr,
        Ordering::{Acquire, Release},
    },
    thread,
};

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn never_draws_half_written_buffer() {
    let (mut fixture, game, root) = Fixture::new();
    let mesh = game.mesh_with_access(TestGame::DYNAMIC_ACCESS);
    fixture.attach_mesh(root, mesh);
    fixture.run_until_synced();
    let bytes = TestGame::vertex_bytes(3);
    mesh.vertices.edit(|stream| stream.is_locked = 1);
    let half = bytes.len() / 2;
    unsafe {
        mesh.vertices
            .get()
            .system_copy
            .copy_from(bytes.as_ptr(), half)
    };
    fixture.run_until(|fixture| !fixture.is_planned(&mesh));
    for _ in 0..100 {
        fixture.run_frame();
        assert!(!fixture.is_planned(&mesh));
    }
    mesh.vertices.edit(|stream| stream.is_locked = 0);
    game.rewrite(mesh.vertices, &bytes);
    fixture.run_until_synced();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn game_draws_changed_mesh_until_it_is_read_again() {
    let (mut fixture, game, mesh) = Fixture::with_mesh();
    let node = mesh.node;
    mesh.remove_texture_transform();
    fixture.run_until_synced();
    fixture.give_to_us(node);
    game.set_hidden(node, true);
    fixture.run_frame();
    game.rewrite(mesh.vertices, &TestGame::vertex_bytes(2));
    fixture.run_frame();
    game.set_hidden(node, false);
    fixture.run_frame();
    TestClock::set_step(TestClock::NO_BACKGROUND);
    assert_eq!(fixture.next_game_subtrees(), [node]);

    fixture.run_until_synced();
    let mut frame = fixture.give_to_us(node);
    fixture.fill_queue(Fixture::NO_ROOM_FOR_MESHES);
    let counts = fixture.extractor.meshes.counts();
    let texture = mesh.texture();
    for (texture, is_ours) in [(TestGame::texture(), false), (texture, true)] {
        mesh.map.edit(|map| map.texture = texture);
        for _ in 0..3 {
            assert_eq!(fixture.update(), Ok(()));
            fixture.verify(frame, node);
            frame = fixture.split().unwrap().frame;
        }
        assert_eq!(fixture.is_ours(node), is_ours);
    }
    game.rewrite(mesh.vertices, &TestGame::vertex_bytes(3));
    for _ in 0..3 {
        assert_eq!(fixture.update(), Ok(()));
        fixture.verify(frame, node);
        let split = fixture.split().unwrap();
        assert_eq!(split.game_subtrees, [node]);
        frame = split.frame;
    }
    assert!(!fixture.extractor.stream.can_send_meshes());
    assert_eq!(fixture.extractor.meshes.counts(), counts);
    fixture.run_until_synced();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn mesh_that_changes_all_the_time_holds_up_no_other() {
    /// Enough for one mesh.
    const TWO_LOOKS: Duration = Extractor::MIN_BACKGROUND_BUDGET.checked_div(2).unwrap();
    let (mut fixture, game, root) = Fixture::new();
    TestClock::set_step(TWO_LOOKS);
    let changing = game.mesh_with_access(TestGame::DYNAMIC_ACCESS);
    let changing = fixture.attach_mesh(root, changing);
    let other = fixture.add_mesh(root);
    for first_byte in 0..200 {
        game.rewrite(changing.vertices, &TestGame::vertex_bytes(first_byte));
        fixture.run_frame();
    }
    assert!(fixture.is_planned(&changing));
    assert!(fixture.is_planned(&other));
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn copies_use_limited_memory() {
    let (mut fixture, game, ..) = Fixture::with_mesh();
    let large = game.mesh().vertices;
    large.edit(|stream| stream.size = BufferCopies::MAX_USED_BYTES as u32);
    game.unlock(large);
    fixture.run_until_synced();
    let copy = BufferCopies::get(large);
    assert_eq!(copy.err(), Some(MissingCopy::TooManyBytes));
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn mesh_without_copies_stays_with_game() {
    let (mut fixture, game, mesh) = Fixture::with_mesh();
    mesh.free_static_copies();
    fixture.run_until_synced();
    game.delete_buffers(&mesh);
    fixture.run_until(|fixture| !fixture.is_planned(&mesh));
    let reason = Fallback::Mesh(MeshFallback::NotCopied(MissingCopy::NotFound));
    assert_eq!(fixture.fallbacks(), [reason]);
    game.rewrite(mesh.vertices, &TestGame::vertex_bytes(2));
    game.rewrite(mesh.indices, &game.written_bytes(mesh.indices));
    fixture.run_until_synced();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn takes_buffers_up_to_a_limit_from_the_engine() {
    let (mut fixture, game, root) = Fixture::new();
    let buffers = [
        (TestGame::STATIC_ACCESS, 1 << 20),
        (TestGame::STATIC_ACCESS, (1 << 20) + 1),
        (TestGame::DYNAMIC_ACCESS, (16 << 10) + 1),
    ];
    let [largest, ..] = buffers.map(|(access, size)| {
        let mut mesh = game.mesh();
        mesh.vertices = game.vertex_stream(access, &vec![1; size], &[[0, 4]; 2]);
        game.set_mesh_streams(&mesh);
        fixture.attach_mesh(root, mesh)
    });
    BufferCopies::forget_all();
    let reasons = [
        MeshFallback::NotCopied(MissingCopy::NotFound),
        MeshFallback::LargeDynamicBuffer,
    ];
    let reasons = reasons.map(Fallback::Mesh);
    fixture.run_until(|fixture| fixture.is_planned(&largest) && fixture.fallbacks() == reasons);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn trusts_no_copy_after_a_missed_write() {
    unsafe extern "system-unwind" fn unlock(_: *mut DataStream, _: u8) {}
    let (mut fixture, game, mesh) = Fixture::with_mesh();
    let slot = &game.engine.data_stream.unlock_mutable.slot;
    let vtable = mesh.vertices.cast::<*mut Vtable<DataStream>>().get();
    let hook = slot.get(vtable);
    slot.set(vtable, Some(unlock));
    game.rewrite(mesh.vertices, &TestGame::vertex_bytes(2));
    let error = fixture.run_until_error();
    slot.set(vtable, hook);
    assert_matches!(error, ExtractError::HookReplaced(_));
    mesh.free_static_copies();
    let reason = Fallback::Mesh(MeshFallback::NotCopied(MissingCopy::NotFound));
    fixture.run_until(|fixture| fixture.fallbacks() == [reason]);
    for stream in [mesh.vertices, mesh.indices] {
        game.rewrite(stream, &game.written_bytes(stream));
    }
    fixture.run_until_synced();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn new_dynamic_buffer_is_not_taken_for_a_static_one() {
    let (mut fixture, game, root) = Fixture::new();
    let mesh = game.mesh();
    BufferCopies::forget_all();
    fixture.attach_mesh(root, mesh);
    fixture.run_until_synced();
    game.detach(root, mesh.node);
    fixture.run_frame();

    let [static_count, dynamic_count] =
        [true, false].map(|is_static| BufferCopies::change_counter(mesh.vertices, is_static));
    dynamic_count.store(static_count.load(Acquire) - 1, Release);
    (mesh.vertices).edit(|stream| stream.access = TestGame::DYNAMIC_ACCESS);
    game.rewrite(mesh.vertices, &TestGame::vertex_bytes(2));
    assert_eq!(dynamic_count.load(Acquire), static_count.load(Acquire));
    game.attach(root, mesh.node);
    fixture.run_until_synced();
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn meshes_stay_ours_with_more_shaders_than_remembered() {
    let (mut fixture, _, root) = Fixture::new();
    let meshes = [(); 300].map(|()| fixture.add_mesh(root).node);
    fixture.run_until_synced();
    let frame = fixture.next_split().frame;
    fixture.change_owner(frame, &meshes, OwnershipChange::UnitVerified);
    fixture.run_frames(40);
    assert!(meshes.iter().all(|mesh| fixture.is_ours(*mesh)));
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn copy_is_never_older_than_its_counter() {
    const WRITES: u64 = 200_000;
    let (_fixture, game, _) = Fixture::new();
    let stream = game.mesh().vertices;
    let mut number = 0_u64;
    let bytes = &raw mut number;
    stream.edit(|stream| {
        stream.size = size_of::<u64>() as u32;
        stream.system_copy = bytes.cast();
    });
    game.unlock(stream);
    let counter = BufferCopies::change_counter(stream, true);
    let start = counter.load(Acquire);
    let address = AtomicPtr::new(stream);
    thread::scope(|scope| {
        scope.spawn(move || {
            let stream = address.into_inner();
            let mut count = 0;
            while count < WRITES {
                count = counter.load(Acquire) - start;
                let copy = BufferCopies::get(stream).ok().unwrap();
                assert!(u64::from_ne_bytes(copy.bytes[..].try_into().unwrap()) >= count);
            }
        });
        for number in 1..=WRITES {
            unsafe { bytes.write(number) };
            game.unlock(stream);
        }
    });
}
