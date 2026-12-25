use crate::{exports::performance_101_changes, startup::Startup};
use p101_engine::{Image, SectionKind};
use p101_hooks::{
    Log, Session, Shutdown,
    testing::{TestProcess, load_client},
};
use std::{
    collections::BTreeMap,
    env, fs,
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

/// Starts and ends everything in a saved image of the client. The only warning may be that this process imports
/// other functions than the client. Another add-on relies on the list of our changes.
#[test]
#[ignore = "run by `cargo xtask check-client FOLDER`"]
fn all_parts_start_and_list_their_changes() {
    TestProcess::run(|| {
        let (client, engine) = load_client(|_| ());
        let folder = env::temp_dir();
        let log = || fs::read_to_string(env::temp_dir().join(Log::FILE_NAME)).unwrap_or_default();
        let started = Session::start(move |session| {
            session.open_log(&folder, "test");
            Startup::start_parts(engine, &folder, session).unwrap();
        });
        started.unwrap();
        let changes = performance_101_changes();
        assert!(!Shutdown::is_requested(), "{}", log());
        Shutdown::request("the test ends");
        let start = Instant::now();
        while !log().ends_with("plays on: the test ends\n") {
            assert!(start.elapsed() < Duration::from_secs(20), "{}", log());
            thread::sleep(Duration::from_millis(5));
        }
        let log = log();
        let mut warnings = log.lines().filter(|line| line.contains("WARN"));
        assert!(
            warnings.all(|line| line.contains("the module does not import the function")),
            "{log}"
        );

        let mut saved = Image::supported();
        saved.rebase(client.address(0));
        let methods = unsafe { slice::from_raw_parts(changes.methods, changes.method_count) };
        let listed = methods
            .iter()
            .map(|method| (method.slot.addr(), method.original.addr()));
        let listed: BTreeMap<_, _> = listed.collect();
        assert!(!listed.is_empty());
        assert_eq!(listed, changed_slots(&saved));
    });
}
