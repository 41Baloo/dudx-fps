use super::*;
use crate::testing::TestProcess;
use std::{env, fs::read_to_string, panic::catch_unwind, time::Instant};

#[test]
fn empty_session_returns_without_requesting_shutdown() {
    TestProcess::run(|| {
        Session::run(|_| {});
        assert!(!Shutdown::is_requested());
        let changes = ClientChanges::wait();
        assert_eq!([changes.method_count, changes.copy_count], [0, 0]);
    });
}

#[test]
fn thread_panic_runs_shutdown_steps_in_reverse() {
    TestProcess::run(|| {
        let (start, folder) = (Instant::now(), env::temp_dir());
        Session::run(|session| {
            session.open_log(&folder, "test");
            for step in ["first step", "second step"] {
                session.on_shutdown(move || Shutdown::request(step));
            }
            let sleep = |stop: &StopSignal| while stop.sleep(Duration::from_secs(60)) {};
            session.spawn("sleeper", sleep).unwrap();
            session.spawn("worker", |_| panic!("a mistake")).unwrap();
        });
        assert!(start.elapsed() < Duration::from_secs(30));
        catch_unwind(|| panic!("after the end")).unwrap_err();
        let log = read_to_string(folder.join(Log::FILE_NAME)).unwrap();
        for [start, end] in [
            ["ERROR thread p101 worker panicked at", ": a mistake"],
            ["ERROR shutting down:", ": a mistake"],
            ["plays on: worker", ": a mistake; second step; first step"],
            ["ERROR thread", ": after the end"],
        ] {
            let is_line = |line: &str| line.contains(start) && line.ends_with(end);
            assert!(log.lines().any(is_line), "{log}");
        }
    });
}

#[test]
fn shutdown_steps_run_after_panics() {
    TestProcess::run(|| {
        Session::run(|session| {
            let not_a_folder = env::current_exe().unwrap();
            session.open_log(&not_a_folder, "test");
            session.on_shutdown(|| Shutdown::request("the last step"));
            session.on_shutdown(|| panic!("a step"));
            panic!("setup");
        });
        let [setup, step] = ["setup", "a step"].map(|it| format!("main thread panicked: {it}"));
        assert_eq!(*Shutdown::reasons(), [setup, step, "the last step".into()]);
    });
}
