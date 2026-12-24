use std::{
    env,
    fs::{self, File},
    os::windows::io::AsRawHandle,
    process::Command,
    thread,
};
use tempfile::tempdir;
use windows::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0},
    System::Threading::WaitForSingleObject,
};

/// Runs a test that changes the state of its process, such as a shutdown, in a process of its own.
pub struct TestProcess;

impl TestProcess {
    const CHILD_MARKER: &str = "P101_TEST_CHILD";
    const TIMEOUT_MS: u32 = 300_000;

    /// Runs the current test again in a child process with a temporary folder of its own, and there the
    /// body. Returns what the child wrote to stderr, or `None` in the child.
    ///
    /// # Panics
    /// As [`Self::check`] does.
    pub fn run(body: impl FnOnce()) -> Option<String> {
        if env::var_os(Self::CHILD_MARKER).is_some() {
            body();
            return None;
        }
        let mut command = Command::new(env::current_exe().unwrap());
        command.args(["--exact", thread::current().name().unwrap()]);
        command.args(["--include-ignored", "--nocapture"]);
        command.env(Self::CHILD_MARKER, "");
        Some(Self::check(&mut command))
    }

    /// Runs one test in a process with a temporary folder of its own, and returns what it wrote to
    /// stderr.
    ///
    /// # Panics
    /// If the test fails or needs more than five minutes.
    pub fn check(command: &mut Command) -> String {
        let folder = tempdir().unwrap();
        command.env("TMP", folder.path());
        let paths = ["stdout", "stderr"].map(|name| folder.path().join(name));
        let [stdout, stderr] = paths.each_ref().map(|path| File::create(path).unwrap());
        let mut child = command.stdout(stdout).stderr(stderr).spawn().unwrap();
        let process = HANDLE(child.as_raw_handle());
        if unsafe { WaitForSingleObject(process, Self::TIMEOUT_MS) } != WAIT_OBJECT_0 {
            eprintln!("the child is stopped after {} s", Self::TIMEOUT_MS / 1000);
            child.kill().unwrap();
        }
        let status = child.wait().unwrap();
        let [text, errors] =
            paths.map(|path| String::from_utf8_lossy(&fs::read(path).unwrap()).into_owned());
        let has_passed = status.success() && text.contains("1 passed");
        assert!(has_passed, "{status} {text}{errors}");
        errors
    }
}
