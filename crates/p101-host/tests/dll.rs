//! Tests of the built DLL, loaded into this program and into a copy of it that has the name of the game.

use libloading::{Library, os::windows::Library as WindowsLibrary};
use object::read::{Object, pe::PeFile64};
use p101_hooks::{
    Address, ClientChanges, DllEntry, LoadedModule, Log, PRODUCT, testing::TestProcess,
};
use std::{
    env,
    ffi::c_void,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{LazyLock, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::Direct3D9::{D3D_SDK_VERSION, IDirect3D9, IDirect3D9Ex},
    core::{HRESULT, Interface},
};

/// How long the start of the DLL may take, and then its shutdown.
const TIMEOUT: Duration = Duration::from_secs(60);

/// How the reason begins that the DLL gives in a client that it does not know.
const UNKNOWN_BUILD: &str = "cannot find the engine: client build";
/// How the last line of a shutdown begins, before the reasons.
const SHUTDOWN_ENDED: &str = "shutdown ended, the game plays on: ";

/// The finished release in `P101_TEST_RELEASE`, or the DLL as a release has it, without the helpers of the tests.
static DLL: LazyLock<PathBuf> =
    LazyLock::new(|| env::var_os("P101_TEST_RELEASE").map_or_else(build_dll, PathBuf::from));

fn build_dll() -> PathBuf {
    let program = env::current_exe().unwrap();
    let is_profile = |folder: &&Path| folder.ends_with("debug") || folder.ends_with("release");
    let profile = program.ancestors().find(is_profile).unwrap();
    let mut build = Command::new(env!("CARGO"));
    build.args(["build", "-p", "p101-host", "--target-dir"]);
    build.arg(profile.parent().unwrap());
    if profile.ends_with("release") {
        build.arg("--release");
    }
    assert!(build.status().unwrap().success());
    profile.join("d3d9.dll")
}

/// Checks that the DLL makes working objects of Direct3D, leaves their methods alone and has not changed the client.
fn assert_only_forwards_direct3d(library: &Library) {
    type Create = unsafe extern "system" fn(u32) -> Option<IDirect3D9>;
    type CreateEx = unsafe extern "system" fn(u32, *mut Option<IDirect3D9Ex>) -> HRESULT;
    let mut direct3d_ex = None;
    let (direct3d, direct3d_ex) = unsafe {
        let create = library.get::<Create>("Direct3DCreate9").unwrap();
        let create_ex = library.get::<CreateEx>("Direct3DCreate9Ex").unwrap();
        let direct3d = create(D3D_SDK_VERSION).unwrap();
        create_ex(D3D_SDK_VERSION, &mut direct3d_ex).unwrap();
        (direct3d, direct3d_ex.unwrap())
    };
    let create_device = Interface::vtable(&direct3d).CreateDevice as *const c_void;
    let adapter_counts = unsafe { [direct3d.GetAdapterCount(), direct3d_ex.GetAdapterCount()] };
    assert!(adapter_counts.iter().all(|&count| count > 0));
    let changes = changes_of(library);
    assert_eq!([changes.method_count, changes.copy_count], [0, 0]);
    assert_ne!(module_of(create_device), module_of(changes));
}

/// Asks what the DLL has changed, as another add-on does. The answer comes as soon as the start is over, even if it
/// failed.
fn changes_of(library: &Library) -> &ClientChanges {
    type GetChanges = extern "system" fn() -> &'static ClientChanges;
    let symbol = unsafe { library.get::<GetChanges>("performance_101_changes") };
    let get_changes = *symbol.unwrap();
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || sender.send(get_changes()));
    receiver
        .recv_timeout(TIMEOUT)
        .expect("the start has not ended")
}

fn module_of<T>(address: *const T) -> Option<LoadedModule> {
    LoadedModule::containing(Address::from_ptr(address))
}

/// The game would not start if it needed a function that we do not forward.
#[test]
#[ignore = "needs the installed client"]
fn client_imports_only_forwarded_functions() {
    const CLIENT: &str =
        "C:/ProgramData/KingsIsle Entertainment/Wizard101/Bin/WizardGraphicalClient.exe";
    let [client, dll] = [Path::new(CLIENT), &DLL].map(|path| fs::read(path).unwrap());
    let [client, dll] = [&client, &dll].map(|file| PeFile64::parse(&**file).unwrap());
    let exports: Vec<_> = dll.exports().unwrap().map(Result::unwrap).collect();
    let imports = client.imports().unwrap().map(Result::unwrap);
    let imports = imports.filter(|it| it.library().eq_ignore_ascii_case(b"d3d9.dll"));
    let imports: Vec<_> = imports.map(|import| import.name()).collect();
    let is_exported = |name| exports.iter().any(|export| export.name() == name);
    assert!(!imports.is_empty() && imports.into_iter().all(is_exported));
}

#[test]
fn stays_idle_in_other_programs() {
    let library = unsafe { Library::new(&*DLL) }.unwrap();
    assert_only_forwards_direct3d(&library);
    library.close().unwrap();
    assert!(WindowsLibrary::open_already_loaded(&*DLL).is_err());
}

/// Loads the DLL, which starts because of the program's name, and shuts down because it does not know this client.
fn check_in_unknown_client(folder: &Path) {
    let dll = folder.join("d3d9.dll");
    let library = unsafe { Library::new(&dll) }.unwrap();
    let changes = changes_of(&library);
    let start = Instant::now();
    while !read_log(folder).contains(&format!("{SHUTDOWN_ENDED}{UNKNOWN_BUILD}")) {
        assert!(start.elapsed() < TIMEOUT, "{}", read_log(folder));
        thread::sleep(Duration::from_millis(5));
    }
    if cfg!(debug_assertions) {
        let log = read_log(folder);
        let base = module_of(changes).unwrap().base();
        assert!(log.contains(&format!(", at {base}\n")), "{log}");
    }
    assert_only_forwards_direct3d(&library);
    library.close().unwrap();
    assert!(WindowsLibrary::open_already_loaded(dll).is_ok());
}

fn read_log(folder: &Path) -> String {
    fs::read_to_string(folder.join(PRODUCT).join(Log::FILE_NAME)).unwrap_or_default()
}

/// Returns the line without the time and the process ID.
fn release_message(line: &str) -> &str {
    line.split_once("] ").unwrap().1
}

/// Runs itself again in a copy of this program that is called like the game.
#[test]
fn shuts_down_in_unknown_client() {
    let this_program = env::current_exe().unwrap();
    if DllEntry::runs_in(DllEntry::GAME) {
        return check_in_unknown_client(this_program.parent().unwrap());
    }
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let program = folder.join(DllEntry::GAME);
    fs::copy(this_program, &program).unwrap();
    fs::copy(&*DLL, folder.join("d3d9.dll")).unwrap();
    let mut test = Command::new(program);
    test.args(["--exact", "shuts_down_in_unknown_client", "--nocapture"]);
    TestProcess::check(test.env("LOCALAPPDATA", folder));
    let log = read_log(folder);
    assert!(log.ends_with("process exit\n"), "{log}");
    if !cfg!(debug_assertions) {
        let (commit, repository) = (env!("P101_COMMIT"), env!("CARGO_PKG_REPOSITORY"));
        let expected = [
            format!("start {commit}, {repository}"),
            format!("ERROR shutting down: {UNKNOWN_BUILD}"),
            format!("{SHUTDOWN_ENDED}{UNKNOWN_BUILD}"),
            "process exit".into(),
        ];
        let messages: Vec<_> = log.lines().map(release_message).collect();
        assert_eq!(messages.len(), expected.len(), "{log}");
        for (message, expected) in messages.iter().zip(&expected) {
            assert!(message.starts_with(expected), "{log}");
        }
    }
}
