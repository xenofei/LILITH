//! Generates the Qt bridge (feature `qt`) and records the build stamp (`build_stamp`, QA-097).

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    stamp();

    // The Qt bridge is generated only with the `qt` feature. Without it no bridge is made, so the
    // workspace builds and tests with no Qt installed (P4a-R1).
    #[cfg(feature = "qt")]
    cxx_qt_build::CxxQtBuilder::new_qml_module(cxx_qt_build::QmlModule::new("Lilith.Core"))
        .file("src/qt/mod.rs")
        .file("src/qt/core_object.rs")
        .file("src/qt/layout.rs")
        .cpp_file("src/qt/core_helpers.cpp")
        .file("src/qt/json_list_model.rs")
        .file("src/qt/preview_feed.rs")
        .cpp_file("src/qt/core_link.cpp")
        .cpp_file("src/qt/preview_sink.cpp")
        .file("src/qt/csv_export.rs")
        .file("src/qt/money_text.rs")
        .file("src/qt/hardware.rs")
        .file("src/qt/job_text.rs")
        .file("src/qt/inbox_count.rs")
        .file("src/qt/live_jobs_model.rs")
        .file("src/qt/boot.rs")
        .cpp_file("src/qt/launch_sink.cpp")
        .file("src/qt/bundle_export.rs")
        .file("src/qt/confirm_input.rs")
        .cpp_file("src/qt/pointer_filter.cpp")
        .qt_module("Gui")
        .qt_module("Quick")
        .file("src/qt/setup_bridge.rs")
        .file("src/qt/thumb_client.rs")
        .file("src/qt/asset_list_model.rs")
        .file("src/qt/asset_detail.rs")
        .file("src/qt/exports_bridge.rs")
        .build();
}

/// Records `LIL_SOURCE_COMMIT`, `LIL_SOURCE_DIRTY`, `LIL_PLAN_BRANCH` and `LIL_SOURCE_ROOT`, each
/// empty when nothing is recorded: in a `stable` build, or when git is missing or fails. The build
/// never fails because of git. It reruns when the channel, HEAD, the branch's ref (or
/// `packed-refs` while the ref is packed) or the index changes; an edit not yet in the index
/// doesn't rerun it.
fn stamp() {
    println!("cargo::rerun-if-env-changed=LIL_BUILD_CHANNEL");
    let stable = std::env::var("LIL_BUILD_CHANNEL").is_ok_and(|c| c == "stable");
    let found = if stable { None } else { source() };
    let (commit, dirty, branch, root) = found.unwrap_or_default();
    println!("cargo::rustc-env=LIL_SOURCE_COMMIT={commit}");
    println!("cargo::rustc-env=LIL_SOURCE_DIRTY={dirty}");
    println!("cargo::rustc-env=LIL_PLAN_BRANCH={branch}");
    println!("cargo::rustc-env=LIL_SOURCE_ROOT={root}");
}

/// The commit, `1` or `0` for dirty, the `plan-*` branch (else empty) and the checkout root,
/// with a rerun on what changes them; `None` when git doesn't answer.
fn source() -> Option<(String, String, String, String)> {
    let here = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR")?);
    // `.git` is a file in a linked worktree: git names the paths it reads.
    let watch = |name: &str| -> Option<PathBuf> {
        let path = git(&here, &["rev-parse", "--git-path", name])?;
        Some(here.join(path))
    };
    let head = watch("HEAD")?;
    let index = watch("index")?;
    let commit = git(&here, &["rev-parse", "HEAD"])?;
    // `--no-optional-locks`: no refresh of the index, which would rerun the next build.
    let status = git(&here, &["--no-optional-locks", "status", "--porcelain"])?;
    let root = git(&here, &["rev-parse", "--show-toplevel"])?;
    let symbolic = git(&here, &["symbolic-ref", "-q", "HEAD"]);

    println!("cargo::rerun-if-changed={}", head.display());
    println!("cargo::rerun-if-changed={}", index.display());
    if let Some(reference) = &symbolic {
        let loose = watch(reference)?;
        // A packed ref has no file of its own (and a missing file would rerun every build).
        let watched = if loose.is_file() {
            loose
        } else {
            watch("packed-refs")?
        };
        println!("cargo::rerun-if-changed={}", watched.display());
    }
    let branch = symbolic
        .as_deref()
        .and_then(|r| r.strip_prefix("refs/heads/"))
        .filter(|b| b.starts_with("plan-"))
        .unwrap_or_default()
        .to_string();
    let dirty = if status.is_empty() { "0" } else { "1" };
    Some((commit, dirty.to_string(), branch, root))
}

/// `git <args>` run in `dir`: its trimmed output, or `None` when git is missing or fails.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8(out.stdout).ok()?.trim().to_string())
}
