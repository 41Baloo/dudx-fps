use std::{env, process::Command};

/// Passes the short hash of the commit to the crate as `P101_COMMIT`, for the log. A release with the minimal log gets
/// no symbols and does not name a file with them.
fn main() {
    let is_release = env::var("PROFILE").is_ok_and(|profile| profile == "release");
    let is_msvc = env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc");
    if is_msvc && is_release && cfg!(feature = "minimal-log") {
        println!("cargo::rustc-link-arg-cdylib=/DEBUG:NONE");
    }
    let commit = git(&["rev-parse", "--short", "HEAD"]);
    let commit = commit.unwrap_or("unknown".into());
    println!("cargo::rustc-env=P101_COMMIT={commit}");
    if let Some(reflog) = git(&["rev-parse", "--git-path", "logs/HEAD"]) {
        println!("cargo::rerun-if-changed={reflog}");
    }
}

fn git(arguments: &[&str]) -> Option<String> {
    let output = Command::new("git").args(arguments).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then(|| text.trim().into())
}
