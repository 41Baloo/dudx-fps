//! - `cargo xtask release` makes a release, with `--no-watermark` one without the watermark.
//! - `cargo xtask check-client FOLDER` shows after an update of the game what of ours no longer fits it. The
//!   folder holds images of the game's program, saved with Process Dump while the game ran without us: the
//!   new one and older ones to compare it with. Code of these images runs, so use only ones that you trust.

#![forbid(unsafe_code)]

use aho_corasick::{AhoCorasick, MatchKind};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsStr,
    fs, io,
    path::{self, Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};
use thiserror::Error;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
/// The address that the DLL writes into its log.
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const DLL: &str = "target/release/d3d9.dll";
const RELEASE_FOLDER: &str = "target/release/dudx-fps";
/// The start of the notices, with the licences that no package holds as a file.
const NOTICES: &str = include_str!("../notices.txt");
/// The package whose licence stands in [`NOTICES`].
const WITHOUT_LICENCE_FILE: &str = "iced-x86";
const USABLE_LICENCES: [&str; 3] = ["MIT", "ISC", "Zlib"];
const LICENCE_FILES: [&str; 3] = ["license", "license.md", "license-mit"];

#[derive(Debug, Error)]
enum ReleaseError {
    #[error("{}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
    #[error("cannot run {0}: {1}")]
    CannotRun(&'static str, io::Error),
    #[error("there are uncommitted changes, so the log would name the wrong commit")]
    UncommittedChanges,
    #[error("a commit came during the build, so the log could name the wrong one")]
    NewCommit,
    #[error("{0} failed")]
    CommandFailed(&'static str),
    #[error("the user's folder is unknown")]
    NoHome,
    #[error("d3d9.dll holds the name of the user, their folder or this PC: {0}")]
    PrivateName(String),
    #[error("{package} has a licence that nobody has checked: {licence}")]
    UncheckedLicence { package: String, licence: String },
    #[error("the source of {package} is not in {}", registries.display())]
    NoSource {
        package: String,
        registries: PathBuf,
    },
    #[error("{0} has no file with its licence")]
    NoLicenceFile(String),
}

fn at(path: &Path) -> impl FnOnce(io::Error) -> ReleaseError {
    move |source| ReleaseError::File {
        path: path.to_owned(),
        source,
    }
}

/// Runs a program and returns its output.
fn run(name: &'static str, command: &mut Command) -> Result<Vec<u8>, ReleaseError> {
    let output = command.stderr(Stdio::inherit()).output();
    let output = output.map_err(|error| ReleaseError::CannotRun(name, error))?;
    if !output.status.success() {
        return Err(ReleaseError::CommandFailed(name));
    }
    Ok(output.stdout)
}

/// Returns the hash of the commit, which the DLL writes into its log. Fails if a file has changed or is
/// new since then.
fn read_commit() -> Result<Vec<u8>, ReleaseError> {
    let status = ["status", "--porcelain", "--untracked-files=all"];
    if !run("git status", Command::new("git").args(status))?.is_empty() {
        return Err(ReleaseError::UncommittedChanges);
    }
    run(
        "git rev-parse",
        Command::new("git").args(["rev-parse", "HEAD"]),
    )
}

struct Release {
    has_watermark: bool,
    home: PathBuf,
    cargo_home: PathBuf,
}

impl Release {
    fn build_dll(&self) -> Result<Vec<u8>, ReleaseError> {
        let path = Path::new(DLL);
        if path.exists() {
            fs::remove_file(path).map_err(at(path))?;
        }
        let flags = [&self.home, &self.cargo_home]
            .map(|folder| format!("--remap-path-prefix={}=~", folder.display()));
        let mut build = Command::new("cargo");
        build
            .args(["build", "--release", "--locked", "--package", "p101-host"])
            .args(["--target-dir", "target"])
            .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"));
        if !self.has_watermark {
            build.args(["--features", "no-watermark"]);
        }
        run("cargo build", &mut build)?;
        fs::read(path).map_err(at(path))
    }

    fn check_private_names(&self, dll: &[u8]) -> Result<(), ReleaseError> {
        let [user, computer] = ["USERNAME", "COMPUTERNAME"].map(env::var_os);
        let folder = self.home.file_name().map(OsStr::to_owned);
        for name in [folder, user, computer].into_iter().flatten() {
            let name = name.to_string_lossy().into_owned();
            if has_name(dll, &name) {
                return Err(ReleaseError::PrivateName(name));
            }
        }
        Ok(())
    }

    fn collect_notices(&self) -> Result<String, ReleaseError> {
        let mut tree = Command::new("cargo");
        tree.args(["tree", "--locked", "--package", "p101-host", "--no-dedupe"])
            .args(["--edges", "normal,no-proc-macro"])
            .args(["--prefix", "none", "--format", "{p}|{l}"]);
        let tree = run("cargo tree", &mut tree)?;
        let tree = String::from_utf8_lossy(&tree);
        let packages: BTreeSet<_> = tree
            .lines()
            .filter(|package| !package.starts_with("p101-"))
            .filter_map(|package| package.split_once('|'))
            .collect();

        let mut users = BTreeMap::<_, Vec<_>>::new();
        for (package, licence) in packages {
            let mut choices = licence.split(" OR ");
            if !choices.any(|choice| USABLE_LICENCES.contains(&choice)) {
                return Err(ReleaseError::UncheckedLicence {
                    package: package.to_owned(),
                    licence: licence.to_owned(),
                });
            }
            let licences = read_licences(&self.package_folder(package)?)?;
            if licences.is_empty() && package.split(' ').next() != Some(WITHOUT_LICENCE_FILE) {
                return Err(ReleaseError::NoLicenceFile(package.to_owned()));
            }
            for text in licences {
                users.entry(text).or_default().push(package);
            }
        }
        let mut notices = NOTICES.replace("\r\n", "\n");
        for (text, users) in users {
            let (line, users) = ("=".repeat(80), users.join("\n"));
            notices += &format!("\n{line}\n{users}\n\n{text}\n");
        }
        Ok(notices)
    }

    fn package_folder(&self, package: &str) -> Result<PathBuf, ReleaseError> {
        let registries = self.cargo_home.join("registry/src");
        let name = package.replacen(" v", "-", 1);
        for registry in fs::read_dir(&registries).map_err(at(&registries))? {
            let folder = registry.map_err(at(&registries))?.path().join(&name);
            if folder.exists() {
                return Ok(folder);
            }
        }
        Err(ReleaseError::NoSource {
            package: package.to_owned(),
            registries,
        })
    }
}

/// Returns whether the bytes hold the name in UTF-8 or UTF-16, in upper or lower case. A name in the address of the
/// repository does not count.
fn has_name(bytes: &[u8], name: &str) -> bool {
    let utf16: Vec<_> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let search = AhoCorasick::builder()
        .ascii_case_insensitive(true)
        .match_kind(MatchKind::LeftmostFirst)
        .build([REPOSITORY.as_bytes(), name.as_bytes(), &utf16]);
    let search = search.unwrap();
    let mut found = search.find_iter(bytes);
    found.any(|found| found.pattern().as_usize() > 0)
}

/// Tests the finished DLL in a program that is called like the game.
fn test_dll() -> Result<(), ReleaseError> {
    let dll = path::absolute(DLL).map_err(at(Path::new(DLL)))?;
    let mut test = Command::new("cargo");
    test.args(["test", "--release", "--locked", "--package", "p101-host"])
        .args(["--test", "dll", "--", "--nocapture"])
        .env("P101_TEST_RELEASE", dll);
    run("the test of the release", &mut test).map(drop)
}

/// Runs the tests that need saved images of the client, with those in this folder and below it.
fn check_client(folder: &str) -> Result<(), ReleaseError> {
    let folder = path::absolute(folder).map_err(at(Path::new(folder)))?;
    for linker in ["14.20", "14.29"] {
        let mut tests = Command::new("cargo");
        tests
            .args(["test", "--workspace", "--no-fail-fast", "--", "--ignored"])
            .env("WIZ_DUMP_IMAGES", &folder)
            .env("WIZ_LINKER", linker)
            .current_dir(ROOT)
            .stdout(Stdio::inherit());
        run("cargo test", &mut tests)?;
    }
    Ok(())
}

/// Returns the licences in a folder and all folders below it, as a package can hold a copy of
/// another one.
fn read_licences(folder: &Path) -> Result<Vec<String>, ReleaseError> {
    let mut licences = vec![];
    for entry in fs::read_dir(folder).map_err(at(folder))? {
        let path = entry.map_err(at(folder))?.path();
        let name = path.file_name().unwrap_or_default().to_ascii_lowercase();
        if path.is_dir() {
            licences.extend(read_licences(&path)?);
        } else if LICENCE_FILES.iter().any(|&file| name == file) {
            let text = fs::read_to_string(&path).map_err(at(&path))?;
            licences.push(text.trim().replace("\r\n", "\n"));
        }
    }
    Ok(licences)
}

fn make_release(has_watermark: bool) -> Result<(), ReleaseError> {
    env::set_current_dir(ROOT).map_err(at(Path::new(ROOT)))?;
    let folder = Path::new(RELEASE_FOLDER);
    if folder.exists() {
        fs::remove_dir_all(folder).map_err(at(folder))?;
    }
    let commit = read_commit()?;
    let home = env::home_dir().ok_or(ReleaseError::NoHome)?;
    let cargo_home = env::var_os("CARGO_HOME").filter(|path| !path.is_empty());
    let release = Release {
        has_watermark,
        cargo_home: cargo_home.map_or_else(|| home.join(".cargo"), PathBuf::from),
        home,
    };
    let notices = release.collect_notices()?;
    let dll = release.build_dll()?;
    release.check_private_names(&dll)?;
    test_dll()?;
    if read_commit()? != commit {
        return Err(ReleaseError::NewCommit);
    }

    fs::create_dir_all(folder).map_err(at(folder))?;
    let save = |name, bytes: &[u8]| {
        let path = folder.join(name);
        fs::write(&path, bytes).map_err(at(&path))
    };
    save("LICENSE", include_bytes!("../../LICENSE"))?;
    save("NOTICES.txt", notices.as_bytes())?;
    save("d3d9.dll", &dll)?;
    let watermark = if has_watermark { "with" } else { "without" };
    println!("release {watermark} the watermark saved: {RELEASE_FOLDER}");
    Ok(())
}

fn main() -> ExitCode {
    let arguments: Vec<_> = env::args().skip(1).collect();
    let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
    let result = match arguments[..] {
        ["release"] => make_release(true),
        ["release", "--no-watermark"] => make_release(false),
        ["check-client", folder] => check_client(folder),
        _ => {
            eprintln!("usage: cargo xtask release [--no-watermark]");
            eprintln!("       cargo xtask check-client FOLDER");
            eprintln!(
                "       (runs code of the images in FOLDER, so use only ones that you trust)"
            );
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = result {
        eprintln!("xtask: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
