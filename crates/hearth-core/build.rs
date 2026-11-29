//! Stamps the git commit into the build (`HEARTH_GIT`) for the version string of development
//! builds (see `src/version.rs`). Build scripts may pass `HEARTH_BUILD` (a build id, e.g.
//! `tools/build_id.sh`) and `HEARTH_RELEASE=1` (a release build: the plain version).
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

fn main() {
    println!("cargo:rerun-if-env-changed=HEARTH_BUILD");
    println!("cargo:rerun-if-env-changed=HEARTH_RELEASE");
    // rebuild when the checked-out commit changes (works in worktrees too)
    for p in ["HEAD", "packed-refs"] {
        if let Some(path) = git(&["rev-parse", "--git-path", p]) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    if let Some(r) = git(&["symbolic-ref", "-q", "HEAD"]) {
        if let Some(path) = git(&["rev-parse", "--git-path", &r]) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    let id = git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_default();
    println!("cargo:rustc-env=HEARTH_GIT={id}");
}
