//! The list of our changes for other add-ons, compared with the client's memory.

use super::harness::GameHarness;
use p101_engine::{Engine, Image, SectionKind};
use p101_hooks::{Live, testing::TestProcess};
use std::{
    collections::BTreeMap,
    ffi::c_void,
    ptr::with_exposed_provenance,
    slice, thread,
    time::{Duration, Instant},
};

/// Compares the client's read-only memory, where its vtables lie, with the image that was saved of it. Returns
/// each slot that differs, and what the image has in it.
fn changed_slots(saved: &Image) -> BTreeMap<usize, usize> {
    let mut changed = BTreeMap::new();
    for (rva, bytes) in saved.sections(SectionKind::ReadOnly) {
        let section = with_exposed_provenance::<usize>(saved.address(rva) as usize);
        for (index, word) in bytes.as_chunks().0.iter().enumerate() {
            let slot = section.wrapping_add(index);
            let original = u64::from_le_bytes(*word) as usize;
            if unsafe { slot.read() } != original {
                changed.insert(slot.addr(), original);
            }
        }
    }
    changed
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn lists_all_changes_and_logs_no_warning() {
    TestProcess::run(|| {
        let client = Image::supported().rebase_and_leak();
        let engine = Box::leak(Box::new(Engine::resolve(client).unwrap()));
        let changes = GameHarness::start_parts(unsafe { Live::assume(engine) });
        GameHarness::request_shutdown();
        let start = Instant::now();
        while !GameHarness::has_shut_down() {
            let is_in_time = start.elapsed() < GameHarness::TIMEOUT;
            assert!(is_in_time, "{}", GameHarness::log());
            thread::sleep(Duration::from_millis(5));
        }
        let log = GameHarness::log();
        let mut warnings = log.lines().filter(|line| line.contains("WARN"));
        let is_expected = |line: &str| line.contains("the module does not import the function");
        assert_eq!(
            log.contains("start: ready"),
            p101_hooks::Log::DETAILED,
            "{log}"
        );
        assert!(warnings.all(is_expected), "{log}");

        let mut saved = Image::supported();
        saved.rebase(client.address(0));
        let client_range = saved.address(0)..saved.address(saved.size());
        let methods = unsafe { slice::from_raw_parts(changes.methods, changes.method_count) };
        let copies = unsafe { slice::from_raw_parts(changes.copies, changes.copy_count) };
        assert!(!methods.is_empty() && !copies.is_empty());
        let listed = methods
            .iter()
            .map(|method| (method.slot.addr(), method.original.addr()));
        assert_eq!(listed.collect::<BTreeMap<_, _>>(), changed_slots(&saved));
        for copy in copies {
            assert!(!client_range.contains(&(copy.table.addr() as u64)));
            assert!(client_range.contains(&(copy.original.addr() as u64)));
            let class_info = |table: *mut *mut c_void| unsafe { table.sub(1).read() };
            assert_eq!(class_info(copy.table), class_info(copy.original));
        }
    });
}
