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

pub struct TestProcess;

impl TestProcess {
    const CHILD_MARKER: &str = "P101_TEST_CHILD";
    const TIMEOUT_MS: u32 = 300_000;

    pub fn run(body: impl FnOnce()) {
        if env::var_os(Self::CHILD_MARKER).is_some() {
            return body();
        }
        let mut command = Command::new(env::current_exe().unwrap());
        command.args(["--exact", thread::current().name().unwrap()]);
        command.args(["--include-ignored", "--nocapture"]);
        command.env(Self::CHILD_MARKER, "");
        Self::check(&mut command);
    }

    pub fn check(command: &mut Command) {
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
    }
}
