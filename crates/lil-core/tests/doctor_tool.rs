//! `workspace.doctor` over the real pipe of an in-process core (ARCH-085, CORE-026, CORE-038,
//! CORE-040, QA-060): the repository's git config, the `.gitignore` and `.gitattributes`
//! entries, the LFS baseline block, the pre-commit hook and the binaries committed outside LFS
//! (ARCH-086), the read-only attribute of sealed files, and the problems it lists without fixing.
//!
//! Every core gets the test profile's git environment through `CoreConfig.git_env`, so its git
//! runs never read the system or user config (QA-038); every workspace is under the test's
//! `TestEnv` root. Durations are failure deadlines only (QA-031).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use lil_core::backup::pin::Pin;
use lil_core::diagnostics::State;
use lil_core::identity::{MCP_EXE, TrustedDirs};
use lil_core::store::FailPoints;
use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_platform::fs::{FileIdentity, PLACEHOLDER_ATTRIBUTES, Probe, SystemProbe, VolumeInfo};
use lil_platform::process::{ProcessInfo, ProcessInspector, SystemInspector};
use lil_testkit::files::{sha256_bytes, sha256_file, write_file};
use lil_testkit::{RawPipe, TestEnv};
use serde_json::{Value, json};

/// The checks, in the order the tool reports them (`legacy.sealed_refs` follows
/// `legacy.names` only when a sealed snapshot holds a legacy ref), the backup checks last: with
/// no backup drive, one `backup.destinations` line and no `backup.drive.*` line.
const CHECK_IDS: [&str; 20] = [
    "git.repository",
    "git.core_longpaths",
    "git.lfs_setlockablereadonly",
    "git.core_autocrlf",
    "gitignore.entries",
    "gitattributes.entries",
    "lfs.baseline",
    "git.pre_commit",
    "git.plain_binaries",
    "sealed.readonly",
    "workspace.volume",
    "workspace.watcher",
    "workspace.orphans",
    "workspace.needs_repair",
    "workspace.missing",
    "legacy.names",
    "claude.rules",
    "backup.restic",
    "backup.destinations",
    "backup.age",
];

/// The five `.gitignore` entries (Global Constraints, CORE-040).
const GITIGNORE: [&str; 5] = [
    ".lilith/",
    ".trash/",
    "inbox/*",
    "projects/*/assets/*/candidates/",
    "projects/*/assets/*/work/",
];

/// The fixture asset with a sealed `v1.0.0/`.
const CRANE: &str = "projects/sketchbook/assets/chr_paper_crane";

/// Says this test process is `lil-mcp.exe` in a trusted MCP folder and its parent (the test
/// runner) is `claude.exe`, so a hello that declares `mcp` is granted it (ARCH-046,
/// ARCH-047); everything else, start times included, is the real process.
#[derive(Debug)]
struct McpHere {
    dir: PathBuf,
}

impl ProcessInspector for McpHere {
    fn inspect(&self, pid: u32) -> io::Result<ProcessInfo> {
        let mut info = SystemInspector.inspect(pid)?;
        let me = SystemInspector.inspect(std::process::id())?;
        if pid == me.pid {
            info.image = self.dir.join(MCP_EXE);
        } else if Some(pid) == me.parent_pid {
            info.image = self.dir.join("claude.exe");
        }
        Ok(info)
    }

    fn started(&self, pid: u32) -> io::Result<u64> {
        SystemInspector.started(pid)
    }
}

/// An in-process core with the test profile's git environment and `fp`.
fn core_with(env: &TestEnv, fp: FailPoints) -> CoreThread {
    core_with_probe(env, fp, Arc::new(SystemProbe))
}

/// The real probe, except that files whose name ends in `suffix` carry the cloud placeholder
/// attributes (a cloud-only file, faked without a real sync root).
#[derive(Debug)]
struct CloudOnly {
    suffix: &'static str,
}

impl Probe for CloudOnly {
    fn identity(&self, path: &Path) -> io::Result<FileIdentity> {
        let mut id = SystemProbe.identity(path)?;
        if path.to_string_lossy().ends_with(self.suffix) {
            id.attributes |= PLACEHOLDER_ATTRIBUTES;
        }
        Ok(id)
    }

    fn volume_info(&self, path: &Path) -> io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> io::Result<std::fs::File> {
        assert!(
            !path.to_string_lossy().ends_with(self.suffix),
            "a cloud-only file was read: {}",
            path.display()
        );
        SystemProbe.open_read(path)
    }
}

fn core_with_probe(env: &TestEnv, fp: FailPoints, probe: Arc<dyn Probe>) -> CoreThread {
    let mcp_dir = env.root().join("mcp bin");
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    start_in_thread(CoreConfig {
        test_parent_pid: None,
        probe,
        failpoints: Arc::new(fp),
        git_env: env.git_env(),
        inspector: Arc::new(McpHere {
            dir: mcp_dir.clone(),
        }),
        trusted: TrustedDirs {
            app_dirs: base.trusted.app_dirs.clone(),
            mcp_dirs: vec![mcp_dir],
            test_app: base.trusted.test_app,
        },
        // The stand-in restic, pinned to itself: no test reaches a real restic (OPS-090).
        backup_setup: lil_core::backup::run::Setup {
            restic_exe: lil_testkit::ensure_built().test_restic.clone(),
            restic_pin: Pin::for_tests_of_file(&lil_testkit::ensure_built().test_restic),
            ..base.backup_setup.clone()
        },
        ..base
    })
}

/// A core whose restic is `exe`, checked against `pin`.
fn core_with_restic(env: &TestEnv, exe: PathBuf, pin: Pin) -> CoreThread {
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    start_in_thread(CoreConfig {
        test_parent_pid: None,
        git_env: env.git_env(),
        backup_setup: lil_core::backup::run::Setup {
            restic_exe: exe,
            restic_pin: pin,
            ..base.backup_setup.clone()
        },
        ..base
    })
}

fn core(env: &TestEnv) -> CoreThread {
    core_with(env, FailPoints::parse("").unwrap())
}

fn key() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!(
        "doctor-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// A connection whose hello names `ws`, as `caller` (`cli` or `mcp`), checked to be granted.
fn session_as(env: &TestEnv, ws: &Path, caller: &str) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({"workspace": env.workspace_id(ws), "caller_kind": caller}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    assert_eq!(hello["result"]["caller_kind"], caller, "{hello}");
    pipe
}

fn session(env: &TestEnv, ws: &Path) -> RawPipe {
    session_as(env, ws, "cli")
}

/// `workspace.doctor {fix}`: the checks by id, in order.
fn doctor(pipe: &mut RawPipe, fix: bool) -> Vec<(String, String, String)> {
    let out = pipe.tool_ok("workspace.doctor", json!({"fix": fix}), Some(&key()));
    let checks: Vec<(String, String, String)> = out["checks"]
        .as_array()
        .unwrap_or_else(|| panic!("no checks: {out}"))
        .iter()
        .map(|c| {
            (
                c["id"].as_str().unwrap().to_string(),
                c["state"].as_str().unwrap().to_string(),
                c["detail"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let ids: Vec<&str> = checks.iter().map(|c| c.0.as_str()).collect();
    assert_eq!(ids, CHECK_IDS, "{out}");
    checks
}

/// The `(state, detail)` of check `id`.
/// One check's `(state, detail)`; a backup check's detail names nothing internal (OPS-103).
fn check<'a>(checks: &'a [(String, String, String)], id: &str) -> (&'a str, &'a str) {
    let c = checks
        .iter()
        .find(|c| c.0 == id)
        .unwrap_or_else(|| panic!("no {id} in {checks:?}"));
    if id.starts_with("backup.") {
        lil_testkit::owner_words::assert_owner_words(id, &c.2);
    }
    (c.1.as_str(), c.2.as_str())
}

fn lines_of(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

fn file(ws: &Path, rel: &str) -> PathBuf {
    ws.join(rel.replace('/', "\\"))
}

/// Removes a file as an outside program would.
#[allow(clippy::disallowed_methods)]
fn outside_remove(path: &Path) {
    std::fs::remove_file(path).unwrap_or_else(|e| panic!("cannot remove {}: {e}", path.display()));
}

fn readonly(path: &Path) -> bool {
    std::fs::metadata(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .permissions()
        .readonly()
}

/// The fixture workspace as the default, a git repository.
fn git_fixture(env: &TestEnv, name: &str) -> PathBuf {
    let ws = env.copy_fixture_workspace(name);
    env.register_workspace(&ws, true);
    env.git_init(&ws);
    ws
}

#[test] // spec: CORE-040, ARCH-085, QA-060
fn doctor_sets_git_config_and_gitignore_then_changes_nothing() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = git_fixture(&env, "doctor");
    let _core = core(&env);
    let mut pipe = session(&env, &ws);

    let first = doctor(&mut pipe, true);
    for id in [
        "git.core_longpaths",
        "git.lfs_setlockablereadonly",
        "gitignore.entries",
        "gitattributes.entries",
        "sealed.readonly",
    ] {
        assert_eq!(check(&first, id).0, "fixed", "{id}: {first:?}");
    }
    for (id, state, _) in &first {
        // The LFS block and the hook are written only through their offers (after your y).
        if id != "lfs.baseline" && id != "git.pre_commit" {
            assert_ne!(state, "problem", "{id}: {first:?}");
        }
    }
    assert_eq!(
        env.git(&ws, &["config", "--local", "core.longpaths"])
            .trim(),
        "true"
    );
    assert_eq!(
        env.git(&ws, &["config", "--local", "lfs.setlockablereadonly"])
            .trim(),
        "false"
    );
    let ignored = lines_of(&ws.join(".gitignore"));
    for entry in GITIGNORE {
        assert!(ignored.iter().any(|l| l == entry), "{entry}: {ignored:?}");
    }
    assert!(lines_of(&ws.join(".gitattributes")).contains(&"projects/** -text".to_string()));
    assert!(readonly(&file(&ws, &format!("{CRANE}/v1.0.0/crane_b.png"))));

    let watched = [
        ws.join(".gitignore"),
        ws.join(".gitattributes"),
        ws.join(".git").join("config"),
    ];
    let hashes: Vec<String> = watched.iter().map(|p| sha256_file(p)).collect();
    let second = doctor(&mut pipe, true);
    for (id, state, detail) in &second {
        // `fix` never adds the Claude Code rules, the LFS block or the hook: only their offers
        // do. The fixture's images are committed in plain git.
        let want = match id.as_str() {
            "claude.rules" | "git.plain_binaries" => "info",
            "lfs.baseline" | "git.pre_commit" => "problem",
            // No backup drive, so no backup yet.
            "backup.destinations" | "backup.age" => "warning",
            _ => "ok",
        };
        assert_eq!(state, want, "{id}: {detail}");
    }
    for (path, before) in watched.iter().zip(&hashes) {
        assert_eq!(&sha256_file(path), before, "{} changed", path.display());
    }
}

#[test] // spec: CORE-040
fn doctor_reports_a_missing_lilith_gitignore_line() {
    use lil_platform::names::{LEGACY_WORKSPACE_DIR, LEGACY_WORKSPACE_FILE, WORKSPACE_FILE};
    let env = TestEnv::new();
    let ws = env.make_legacy_workspace("plugin era");
    // The `.gitignore` a workspace from before the rename has: the legacy folder's line.
    let legacy_line = format!("{LEGACY_WORKSPACE_DIR}/");
    let mut old = vec![legacy_line.clone()];
    old.extend(GITIGNORE[1..].iter().map(|l| (*l).to_string()));
    write_file(
        &ws.join(".gitignore"),
        format!("{}\n", old.join("\n")).as_bytes(),
    );
    let before = sha256_file(&ws.join(".gitignore"));
    env.register_workspace(&ws, true);
    let _core = core(&env);
    let mut pipe = session(&env, &ws);

    // Reported, never fixed without being asked.
    let checks = doctor(&mut pipe, false);
    let (state, detail) = check(&checks, "gitignore.entries");
    assert_eq!(state, "problem", "{detail}");
    assert!(detail.contains(".lilith/"), "{detail}");
    assert!(!detail.contains(&legacy_line), "{detail}");
    assert_eq!(sha256_file(&ws.join(".gitignore")), before);

    // Asked to fix, it adds the line and keeps the legacy one.
    let checks = doctor(&mut pipe, true);
    assert_eq!(check(&checks, "gitignore.entries").0, "fixed");
    let ignored = lines_of(&ws.join(".gitignore"));
    assert_eq!(ignored[0], legacy_line, "{ignored:?}");
    assert!(ignored.iter().any(|l| l == ".lilith/"), "{ignored:?}");
    let checks = doctor(&mut pipe, false);
    assert_eq!(
        check(&checks, "gitignore.entries"),
        ("ok", ".gitignore has its LILITH entries")
    );
    assert!(ws.join(LEGACY_WORKSPACE_FILE).is_file());
    assert!(!ws.join(WORKSPACE_FILE).exists());
}

/// The backup tool's line: restic matching its pin, missing, and not matching it (never run);
/// with no backup drive, the one `backup.destinations` warning.
#[test] // spec: OPS-103, OPS-049
fn doctor_checks_restic_against_its_pin() {
    let env = TestEnv::new();
    let ws = git_fixture(&env, "doctor");
    let stand_in = lil_testkit::ensure_built().test_restic.clone();
    for (exe, pin, state, detail) in [
        (
            stand_in.clone(),
            Pin::for_tests_of_file(&stand_in),
            "ok",
            "backup tool: restic 0.20.0, matching its pin",
        ),
        (
            env.root().join("no tools").join("restic.exe"),
            Pin::compiled(),
            "problem",
            "backup tool: restic.exe is missing; reinstall LILITH, or run lil dev fetch-tools in \
             a development checkout",
        ),
        (
            stand_in.clone(),
            Pin::expecting(&"0".repeat(64)),
            "problem",
            "backup tool: restic.exe doesn't match its pin, so it won't be run; reinstall LILITH",
        ),
    ] {
        let core = core_with_restic(&env, exe, pin);
        let mut pipe = session(&env, &ws);
        let checks = doctor(&mut pipe, false);
        assert_eq!(check(&checks, "backup.restic"), (state, detail));
        assert_eq!(
            check(&checks, "backup.destinations"),
            (
                "warning",
                "backups: no backup drive yet; add one in the Backups panel"
            )
        );
        assert_eq!(
            check(&checks, "backup.age"),
            ("warning", "last backup: none yet")
        );
        // Run alone, as Diagnostics does by itself: a problem opens its finding.
        let ran = pipe.tool_ok(
            "diagnostics.check_run",
            json!({"id": "backup.restic"}),
            Some(&key()),
        );
        assert_eq!(ran["check"]["state"], state, "{ran}");
        let code = match state {
            "problem" => json!("check.backup.restic"),
            _ => serde_json::Value::Null,
        };
        assert_eq!(ran["finding"]["code"], code, "{ran}");
        drop(pipe);
        drop(core);
    }
    // A restic.exe another program holds with no sharing can't be read: its own line, not a
    // mismatch.
    let held = env.root().join("held tools").join("restic.exe");
    lil_testkit::files::write_file(&held, b"a held restic");
    let pin = Pin::for_tests_of_file(&held);
    let holder = lil_testkit::handles::HandleHolder::hold(&held, lil_platform::fs::Share::None);
    let core = core_with_restic(&env, held.clone(), pin);
    let mut pipe = session(&env, &ws);
    let checks = doctor(&mut pipe, false);
    assert_eq!(
        check(&checks, "backup.restic"),
        (
            "problem",
            "backup tool: restic.exe can't be read, so it isn't run; another program may be \
             holding it, so try again later"
        )
    );
    drop(pipe);
    drop(core);
    holder.release();

    // A restic.exe reached through a junctioned tools folder is never run: its own line.
    let tools = env.root().join("linked").join("tools");
    lil_core::store::fsops::ensure_dir(tools.parent().unwrap()).unwrap();
    junction(&tools, held.parent().unwrap());
    let core = core_with_restic(
        &env,
        tools.join("restic.exe"),
        Pin::for_tests_of_file(&held),
    );
    let mut pipe = session(&env, &ws);
    let checks = doctor(&mut pipe, false);
    assert_eq!(
        check(&checks, "backup.restic"),
        (
            "problem",
            "backup tool: restic.exe is reached through a link, so it isn't run; reinstall \
             LILITH, or run lil dev fetch-tools in a development checkout"
        )
    );
    drop(pipe);
    drop(core);
}

#[test] // spec: CORE-040
fn doctor_without_git_skips_with_a_note() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.make_workspace("Ünïcödé no git");
    env.register_workspace(&ws, true);
    let _core = core(&env);
    let mut pipe = session(&env, &ws);

    let checks = doctor(&mut pipe, true);
    assert_eq!(
        check(&checks, "git.repository"),
        ("ok", "not a git repository; git checks skipped")
    );
    for id in &CHECK_IDS[1..4] {
        assert_eq!(check(&checks, id), ("ok", "not a git repository; skipped"));
    }
    for id in ["git.pre_commit", "git.plain_binaries"] {
        assert_eq!(
            check(&checks, id),
            ("skipped", "not a git repository; skipped")
        );
    }
    assert!(!ws.join(".git").exists(), "the doctor made a repository");
    // The ignore and attribute entries are still the store's to add.
    assert_eq!(check(&checks, "gitignore.entries").0, "fixed");
}

#[test] // spec: CORE-038
fn doctor_lists_orphans_and_needs_repair_without_fixing() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.copy_fixture_workspace("listed");
    env.register_workspace(&ws, true);
    // An orphan run folder and a manifest that doesn't parse.
    let orphan = format!("{CRANE}/candidates/r_20260101_0000");
    write_file(&file(&ws, &format!("{orphan}/stray.png")), b"stray");
    let lamp = "projects/sketchbook/assets/prop_signal_lamp/prop_signal_lamp.manifest.json";
    write_file(&file(&ws, lamp), b"{ not json");
    let lamp_before = sha256_file(&file(&ws, lamp));

    let _core = core(&env);
    let mut pipe = session(&env, &ws);
    // An expected file removed outside the suite while the workspace is watched.
    pipe.fence(&ws);
    let gone = format!("{CRANE}/v1.0.0/crane_b.png");
    outside_remove(&file(&ws, &gone));
    pipe.fence(&ws);
    for fix in [false, true] {
        let checks = doctor(&mut pipe, fix);
        let (state, detail) = check(&checks, "workspace.orphans");
        assert_eq!(state, "problem", "{detail}");
        assert!(detail.contains(&orphan), "{detail}");
        let (state, detail) = check(&checks, "workspace.needs_repair");
        assert_eq!(state, "problem", "{detail}");
        assert!(detail.contains(lamp), "{detail}");
        let (state, detail) = check(&checks, "workspace.missing");
        assert_eq!(state, "problem", "{detail}");
        assert!(detail.contains(&gone), "{detail}");
        assert!(
            detail.contains(" — "),
            "a problem says what to do: {detail}"
        );
    }
    // Nothing was fixed.
    assert_eq!(
        std::fs::read(file(&ws, &format!("{orphan}/stray.png"))).unwrap(),
        b"stray"
    );
    assert_eq!(sha256_file(&file(&ws, lamp)), lamp_before);
    assert!(!file(&ws, &gone).exists());
}

/// The paths a `listed` check's detail names (`<n> <what> — <todo>: <a>, <b>`).
fn listed_paths(detail: &str) -> Vec<&str> {
    let todo = detail.split_once(" — ").map_or("", |(_, rest)| rest);
    let list = todo.split_once(": ").map_or("", |(_, paths)| paths);
    list.split(", ").collect()
}

#[test] // spec: CORE-038, ARCH-125
fn doctor_lists_what_project_status_lists_beside_the_index() {
    // Final review A M-1: a redirect loop that no trash entry explains, a `project.yaml` that
    // doesn't parse and a redirects file that can't be read are listed as `project.status`
    // lists them.
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.copy_fixture_workspace("listed-status");
    env.register_workspace(&ws, true);
    let entry = |from: &str, to: &str| {
        format!(
            "  - from: sketchbook/{from}\n    to: sketchbook/{to}\n    \
             moved_utc: 2026-11-01T10:00:00Z\n    by: cli\n"
        )
    };
    let redirects = file(&ws, "registry/redirects.yaml");
    write_file(
        &redirects,
        format!(
            "redirects:\n{}{}",
            entry("ghost_a", "ghost_b"),
            entry("ghost_b", "ghost_a")
        )
        .as_bytes(),
    );
    let yaml = "projects/sketchbook/project.yaml";
    write_file(&file(&ws, yaml), b"- not a mapping\n");

    let _core = core(&env);
    let mut pipe = session(&env, &ws);
    let status = pipe.tool_ok("project.status", json!({"project": "sketchbook"}), None);
    let checks = doctor(&mut pipe, false);
    let (state, detail) = check(&checks, "workspace.needs_repair");
    assert_eq!(state, "problem", "{detail}");
    for listed in [
        "registry/redirects.yaml#sketchbook/ghost_a",
        "registry/redirects.yaml#sketchbook/ghost_b",
        yaml,
    ] {
        assert!(
            status["needs_repair"]
                .as_array()
                .unwrap()
                .contains(&json!(listed)),
            "{status}"
        );
        assert!(listed_paths(detail).contains(&listed), "{listed}: {detail}");
    }

    write_file(&redirects, b"redirects: [\n");
    pipe.fence(&ws);
    let status = pipe.tool_ok("project.status", json!({"project": "sketchbook"}), None);
    assert!(
        status["needs_repair"]
            .as_array()
            .unwrap()
            .contains(&json!("registry/redirects.yaml")),
        "{status}"
    );
    let checks = doctor(&mut pipe, false);
    let (_, detail) = check(&checks, "workspace.needs_repair");
    assert!(
        listed_paths(detail).contains(&"registry/redirects.yaml"),
        "{detail}"
    );
}

/// The real probe, except that no volume's facts can be read.
#[derive(Debug)]
struct NoVolumeFacts;

impl Probe for NoVolumeFacts {
    fn identity(&self, path: &Path) -> io::Result<FileIdentity> {
        SystemProbe.identity(path)
    }

    fn volume_info(&self, _: &Path) -> io::Result<VolumeInfo> {
        Err(io::Error::other("the drive didn't answer"))
    }

    fn open_read(&self, path: &Path) -> io::Result<std::fs::File> {
        SystemProbe.open_read(path)
    }
}

/// A check that couldn't look at everything, and found nothing wrong in the rest, neither passes
/// nor warns: it is `skipped` and names what it couldn't look at.
#[test] // spec: QA-108, QA-114, CORE-026, CORE-038
#[allow(clippy::disallowed_methods)] // the test puts folders where files belong
fn a_check_that_could_not_look_is_skipped_and_says_at_what() {
    let env = TestEnv::new();
    let ws = env.copy_fixture_workspace("unread");
    env.register_workspace(&ws, true);
    // The asset with the sealed version has a broken manifest, and folders stand where the
    // checks read files.
    let manifest = format!("{CRANE}/chr_paper_crane.manifest.json");
    write_file(&file(&ws, &manifest), b"{ not json");
    for name in [".gitignore", ".gitattributes", ".claude/settings.json"] {
        let path = file(&ws, name);
        if path.is_file() {
            outside_remove(&path);
        }
        std::fs::create_dir_all(&path).unwrap();
    }
    let probe = Arc::new(NoVolumeFacts);
    let _core = core_with_probe(&env, FailPoints::parse("").unwrap(), probe);
    let mut pipe = session(&env, &ws);
    let checks = all_checks(&mut pipe, false);
    for (id, names) in [
        ("sealed.readonly", manifest.as_str()),
        ("workspace.orphans", CRANE),
        ("workspace.volume", "drive"),
        ("gitignore.entries", ".gitignore"),
        ("gitattributes.entries", ".gitattributes"),
        ("lfs.baseline", ".gitattributes"),
        ("claude.rules", "settings"),
        ("legacy.names", manifest.as_str()),
    ] {
        let (state, detail) = check(&checks, id);
        assert_eq!(state, "skipped", "{id}: {detail}");
        assert!(detail.contains(names), "{id}: {detail}");
    }
    // What is known to be wrong is still a problem, and only one.
    assert!(
        checks.iter().all(|c| c.0 != "legacy.unreadable"),
        "{checks:?}"
    );
    let (state, detail) = check(&checks, "workspace.needs_repair");
    assert_eq!(state, "problem", "{detail}");
    assert!(detail.contains(&manifest), "{detail}");
}

/// Keeps `dir` from being listed until dropped, as a folder of another account's is.
struct Unlistable(PathBuf);

impl Unlistable {
    fn new(dir: &Path) -> Unlistable {
        icacls(dir, &["/deny", "*S-1-1-0:(RD)"]);
        let made = Unlistable(dir.to_path_buf());
        assert!(
            std::fs::read_dir(dir).is_err(),
            "{} is listed",
            dir.display()
        );
        made
    }
}

impl Drop for Unlistable {
    fn drop(&mut self) {
        icacls(&self.0, &["/remove:d", "*S-1-1-0"]);
    }
}

fn icacls(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("icacls")
        .arg(dir)
        .args(args)
        .output()
        .expect("icacls");
    assert!(out.status.success(), "icacls {}: {out:?}", dir.display());
}

/// A folder that can't be listed: no check that walks it passes, and one that found something
/// elsewhere names both.
#[test] // spec: QA-108, CORE-040, ARCH-124
fn a_folder_that_cannot_be_listed_is_named_by_the_checks_that_walk_it() {
    let env = TestEnv::new();
    let ws = env.copy_fixture_workspace("unlisted");
    env.register_workspace(&ws, true);
    let _core = core(&env);
    let mut pipe = session(&env, &ws);
    pipe.fence(&ws);
    let _locked = Unlistable::new(&file(&ws, CRANE));

    let checks = all_checks(&mut pipe, false);
    let (state, detail) = check(&checks, "legacy.names");
    assert_eq!(state, "skipped", "{detail}");
    let (_, detail) = check(&checks, "legacy.unreadable");
    assert!(detail.contains(CRANE), "{detail}");
    let (state, detail) = check(&checks, "instruction.files");
    assert_eq!(state, "skipped", "{detail}");
    assert!(detail.contains(CRANE), "{detail}");

    write_file(&file(&ws, "notes/CLAUDE.md"), b"# a file\n");
    let rel = "v1.0.0/manifest.snapshot.json";
    new_asset(&ws, "sealed", rel, &with_old_ref(&env, &ws));
    let checks = all_checks(&mut pipe, false);
    for (id, found) in [
        ("instruction.files", "notes/CLAUDE.md"),
        ("legacy.sealed_refs", "assets/sealed/"),
    ] {
        let (state, detail) = check(&checks, id);
        assert_eq!(state, "info", "{id}: {detail}");
        assert!(detail.contains(found), "{id}: {detail}");
        assert!(detail.contains(CRANE), "{id}: {detail}");
    }
}

/// A project whose whole folder is gone is no longer in `projects/`, and its files are missing
/// all the same.
#[test] // spec: CORE-038, QA-108
#[allow(clippy::disallowed_methods)] // the test is the outside program
fn the_files_of_a_project_folder_that_is_gone_are_missing() {
    let env = TestEnv::new();
    let ws = env.copy_fixture_workspace("gone project");
    env.register_workspace(&ws, true);
    let _core = core(&env);
    let mut pipe = session(&env, &ws);
    pipe.fence(&ws);
    std::fs::rename(
        file(&ws, "projects/sketchbook"),
        env.root().join("taken away"),
    )
    .unwrap();
    pipe.fence(&ws);
    let checks = all_checks(&mut pipe, false);
    let (state, detail) = check(&checks, "workspace.missing");
    assert_eq!(state, "problem", "{detail}");
    assert!(
        detail.contains(&format!("{CRANE}/v1.0.0/crane_b.png")),
        "{detail}"
    );
}

/// The summary counts what wasn't checked.
#[test] // spec: CORE-040, QA-108
fn the_doctors_summary_counts_the_skipped_checks() {
    let env = TestEnv::new();
    let ws = env.make_workspace("summary");
    env.register_workspace(&ws, true);
    let _core = core_with_probe(
        &env,
        FailPoints::parse("").unwrap(),
        Arc::new(NoVolumeFacts),
    );
    let mut pipe = session(&env, &ws);
    let done = pipe.tool("workspace.doctor", json!({"fix": false}), Some(&key()));
    let skipped = done["structured"]["checks"]
        .as_array()
        .unwrap_or_else(|| panic!("no checks: {done}"))
        .iter()
        .filter(|c| c["state"] == "skipped")
        .count();
    assert!(skipped > 0, "{done}");
    let said = done.to_string();
    assert!(said.contains(&format!("{skipped} skipped")), "{said}");
}

/// Without the index, nobody knows which files need repair, are missing or are sealed.
#[test] // spec: QA-108, CORE-038
fn without_the_index_its_checks_are_skipped() {
    let env = TestEnv::new();
    let ws = env.copy_fixture_workspace("no index");
    let id = env.workspace_id(&ws);
    env.register_workspace(&ws, true);
    let _core = core(&env);
    let mut pipe = session(&env, &ws);
    assert_eq!(
        check(&doctor(&mut pipe, false), "sealed.readonly").0,
        "problem"
    );
    let local = env.env.workspace_local_dir_for(&ws, &id).unwrap();
    let index = rusqlite::Connection::open(local.join("index.db")).unwrap();
    index
        .execute_batch("PRAGMA foreign_keys=OFF; DROP TABLE files; DROP TABLE assets;")
        .unwrap();
    let checks = doctor(&mut pipe, false);
    for id in [
        "workspace.needs_repair",
        "workspace.missing",
        "sealed.readonly",
    ] {
        let (state, detail) = check(&checks, id);
        assert_eq!(state, "skipped", "{id}: {detail}");
        assert!(detail.contains("projects/"), "{id}: {detail}");
    }
}

/// An orphan that neither fix may move is listed apart, without advice that can't work.
#[test] // spec: CORE-026, CORE-038
fn doctor_lists_apart_the_orphans_no_fix_moves() {
    let env = TestEnv::new();
    let ws = env.copy_fixture_workspace("sealed orphan");
    env.register_workspace(&ws, true);
    let run = format!("{CRANE}/candidates/r_20260101_0000");
    write_file(&file(&ws, &format!("{run}/stray.png")), b"stray");
    let sealed = format!("{CRANE}/v9.0.0");
    write_file(
        &file(&ws, &format!("{sealed}/manifest.snapshot.json")),
        b"{}\n",
    );
    let old_data = lil_platform::names::LEGACY_WORKSPACE_DIR;
    let old_staging = format!("{old_data}/staging/sh_00000000000000bb");
    write_file(&file(&ws, &format!("{old_staging}/half.bin")), b"half");
    let _core = core(&env);
    let mut pipe = session(&env, &ws);
    let checks = doctor(&mut pipe, false);
    let (state, detail) = check(&checks, "workspace.orphans");
    assert_eq!(state, "problem", "{detail}");
    let line = |orphan: &str| {
        let mut lines = detail.lines().filter(|l| l.contains(orphan));
        lines
            .next()
            .unwrap_or_else(|| panic!("no {orphan}: {detail}"))
    };
    assert!(line(&run).contains("move them to the trash"), "{detail}");
    assert!(
        !line(&sealed).contains("move them to the trash"),
        "{detail}"
    );
    assert!(line(&sealed).contains("LILITH moves nothing"), "{detail}");
    assert_eq!(line(&old_staging), line(&sealed), "{detail}");
}

#[test] // spec: ARCH-079, CORE-038
fn doctor_reports_a_missing_watcher() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.make_workspace("Ünïcödé unwatched");
    env.register_workspace(&ws, true);
    let _core = core_with(&env, FailPoints::parse("watch.start=unsupported").unwrap());
    let mut pipe = session(&env, &ws);

    let checks = doctor(&mut pipe, true);
    let (state, detail) = check(&checks, "workspace.watcher");
    assert_eq!(state, "problem", "{detail}");
    assert!(
        detail.contains("outside edits are found only by `lil notify` and at open"),
        "{detail}"
    );
}

/// A lost folder watch is one problem, which `watch.lost` names: its check's finding is listed
/// under it. The next core that watches the folder closes both, with no claim.
#[test] // spec: QA-113, QA-114, QA-115
fn a_lost_watch_is_one_problem_and_closes_once_the_folder_is_watched() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.make_workspace("Ünïcödé unwatched");
    env.register_workspace(&ws, true);
    let place = format!("workspace:{}", env.workspace_id(&ws));
    let found = |running: &CoreThread| {
        let d = running
            .core()
            .diagnostics()
            .expect("the core's diagnostics");
        let mut pipe = session(&env, &ws);
        pipe.tool_ok(
            "diagnostics.check_run",
            json!({"id": "workspace.watcher"}),
            Some(&key()),
        );
        let listed = d.findings(None, None).findings;
        let of = |code: &str| listed.iter().find(|f| f.code == code).unwrap().clone();
        let (lost, checked) = (of("watch.lost"), of("check.workspace.watcher"));
        assert_eq!(lost.place, place);
        (lost, checked, d.needs_you())
    };
    let unwatched = core_with(&env, FailPoints::parse("watch.start=unsupported").unwrap());
    let (lost, checked, needs_you) = found(&unwatched);
    assert_eq!(checked.caused_by.as_deref(), Some(lost.id.as_str()));
    assert_eq!((lost.state, needs_you), (State::New, 1));
    drop(unwatched);

    let watched = core(&env);
    let (lost, checked, needs_you) = found(&watched);
    assert_eq!(
        (lost.state, checked.state, needs_you),
        (State::VerifiedFixed, State::VerifiedFixed, 0)
    );
}

#[test] // spec: QA-038, CORE-040
fn doctor_git_calls_use_the_configured_git_env() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.make_workspace("Ünïcödé git env");
    env.register_workspace(&ws, true);
    env.git_init(&ws);
    let profile_config = env.git_profile().join(".gitconfig");
    let base = std::fs::read_to_string(&profile_config).unwrap();
    let _core = core(&env);
    let mut pipe = session(&env, &ws);

    // The test profile, which only CoreConfig.git_env points at, says autocrlf=true.
    write_file(
        &profile_config,
        format!("{base}[core]\n\tautocrlf = true\n").as_bytes(),
    );
    let checks = doctor(&mut pipe, true);
    let (state, detail) = check(&checks, "git.core_autocrlf");
    assert_eq!(state, "problem", "{detail}");
    assert!(detail.contains("core.autocrlf is true"), "{detail}");

    // Without it the setting is unset, whatever this machine's system or user config says.
    write_file(&profile_config, base.as_bytes());
    let checks = doctor(&mut pipe, true);
    assert_eq!(
        check(&checks, "git.core_autocrlf"),
        ("ok", "core.autocrlf is not set")
    );
}

#[test] // spec: CORE-040
fn doctor_tool_reports_autocrlf_and_never_sets_it() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.make_workspace("Ünïcödé autocrlf");
    env.register_workspace(&ws, true);
    env.git_init(&ws);
    env.git(&ws, &["config", "--local", "core.autocrlf", "true"]);
    env.git(&ws, &["config", "--local", "core.longpaths", "true"]);
    env.git(
        &ws,
        &["config", "--local", "lfs.setlockablereadonly", "false"],
    );
    let config = ws.join(".git").join("config");
    let before = sha256_file(&config);
    let _core = core(&env);

    for caller in ["cli", "mcp"] {
        let mut pipe = session_as(&env, &ws, caller);
        let checks = doctor(&mut pipe, true);
        let (state, detail) = check(&checks, "git.core_autocrlf");
        assert_eq!(state, "problem", "{caller}: {detail}");
        assert!(detail.contains(" — "), "{caller}: {detail}");
        assert_eq!(
            sha256_file(&config),
            before,
            "{caller}: .git\\config changed"
        );
        assert_eq!(
            env.git(&ws, &["config", "--local", "core.autocrlf"]).trim(),
            "true"
        );
    }
    assert!(lines_of(&ws.join(".gitattributes")).contains(&"projects/** -text".to_string()));
}

#[test] // spec: CORE-026
fn doctor_restores_read_only_on_matching_sealed_files() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.copy_fixture_workspace("sealed");
    env.register_workspace(&ws, true);
    // A second sealed file the manifest records, and the first one edited outside the suite.
    // Neither is read-only, as after a clone or `git checkout`.
    let extra = format!("{CRANE}/v1.0.0/crane_extra.png");
    let extra_bytes = "Ünïcödé extra".as_bytes();
    write_file(&file(&ws, &extra), extra_bytes);
    let manifest_path = file(&ws, &format!("{CRANE}/chr_paper_crane.manifest.json"));
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest["hashes"]["v1.0.0/crane_extra.png"] =
        json!(format!("sha256:{}", sha256_bytes(extra_bytes)));
    write_file(
        &manifest_path,
        format!("{}\n", serde_json::to_string_pretty(&manifest).unwrap()).as_bytes(),
    );
    // A git-lfs pointer to a sealed file's recorded bytes (not fetched yet, ARCH-085), and a
    // cloud-only sealed file (never read).
    let pointer = format!("{CRANE}/v1.0.0/crane_lfs.png");
    let behind = sha256_bytes(b"the real bytes behind the pointer");
    write_file(
        &file(&ws, &pointer),
        format!("version https://git-lfs.github.com/spec/v1\noid sha256:{behind}\nsize 33\n")
            .as_bytes(),
    );
    let cloud = format!("{CRANE}/v1.0.0/crane_cloud.png");
    write_file(&file(&ws, &cloud), b"cloud bytes");
    manifest["hashes"]["v1.0.0/crane_lfs.png"] = json!(format!("sha256:{behind}"));
    manifest["hashes"]["v1.0.0/crane_cloud.png"] =
        json!(format!("sha256:{}", sha256_bytes(b"cloud bytes")));
    write_file(
        &manifest_path,
        format!("{}\n", serde_json::to_string_pretty(&manifest).unwrap()).as_bytes(),
    );
    let edited = format!("{CRANE}/v1.0.0/crane_b.png");
    write_file(&file(&ws, &edited), b"edited outside the suite");
    for rel in [&extra, &edited, &pointer, &cloud] {
        assert!(!readonly(&file(&ws, rel)), "{rel}");
    }

    let _core = core_with_probe(
        &env,
        FailPoints::parse("").unwrap(),
        Arc::new(CloudOnly {
            suffix: "crane_cloud.png",
        }),
    );
    let mut pipe = session(&env, &ws);
    let report = doctor(&mut pipe, false);
    let (state, detail) = check(&report, "sealed.readonly");
    assert_eq!(state, "problem", "{detail}");
    assert!(
        !readonly(&file(&ws, &extra)),
        "fix false changed an attribute"
    );

    let fixed = doctor(&mut pipe, true);
    let (state, detail) = check(&fixed, "sealed.readonly");
    assert_eq!(
        state, "problem",
        "the edited file stays a problem: {detail}"
    );
    assert!(
        detail.contains(&extra),
        "the restored file is named: {detail}"
    );
    assert!(
        detail.contains(&edited),
        "the edited file is listed: {detail}"
    );
    assert!(
        readonly(&file(&ws, &extra)),
        "the matching file is read-only again"
    );
    assert!(
        !readonly(&file(&ws, &edited)),
        "the edited file was touched"
    );
    assert_eq!(
        std::fs::read(file(&ws, &edited)).unwrap(),
        b"edited outside the suite"
    );
    // The pointer is not fetched, not edited: named as such and left writable.
    assert!(
        detail.contains(&format!("not fetched yet, left writable: {pointer}")),
        "{detail}"
    );
    assert!(
        !readonly(&file(&ws, &pointer)),
        "the pointer was made read-only"
    );
    // The cloud-only file is reported as such, never as unreadable, and never read.
    assert!(
        detail.contains(&format!("cloud-only and weren't read: {cloud}")),
        "{detail}"
    );
    assert!(!detail.contains("can't be checked"), "{detail}");
    assert!(!readonly(&file(&ws, &cloud)));
    // The edited file is the only problem left.
    let differ = detail
        .lines()
        .find(|p| p.contains("differ from the hash"))
        .unwrap_or_else(|| panic!("{detail}"));
    assert!(
        !differ.contains(&pointer) && !differ.contains(&cloud),
        "{differ}"
    );
}

/// The checks of `workspace.doctor {fix}`, whatever their ids: `(id, state, detail)`.
fn all_checks(pipe: &mut RawPipe, fix: bool) -> Vec<(String, String, String)> {
    let out = pipe.tool_ok("workspace.doctor", json!({"fix": fix}), Some(&key()));
    out["checks"]
        .as_array()
        .unwrap_or_else(|| panic!("no checks: {out}"))
        .iter()
        .map(|c| {
            (
                c["id"].as_str().unwrap().to_string(),
                c["state"].as_str().unwrap().to_string(),
                c["detail"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// `instruction.files` (`info`) lists every instruction-named path, the trash's included,
/// except AI-114's `.claude/settings.json` at the root and anything in `.git/`; links are
/// listed, never followed. A workspace without any lists nothing (the other tests' check list).
#[test] // spec: CORE-040, AI-114
fn doctor_lists_them_except_its_own_root_files() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = git_fixture(&env, "instructions");
    for rel in [
        ".claude/settings.json",
        ".git/CLAUDE.md",
        ".git/hooks/.claude/settings.json",
        "CLAUDE.md",
        "notes/Agents.MD",
        "projects/sketchbook/.claude/settings.json",
        ".claude/commands/go.md",
        ".trash/2027-01-15/te_00000000000000a1/payload/claude.local.md",
        "notes/.mcp.json",
        "notes/claude_notes.txt",
    ] {
        write_file(&file(&ws, rel), b"# a file\n");
    }
    // A link named like instructions is listed; a link to a folder that holds them is not
    // followed.
    let elsewhere = env.root().join("elsewhere");
    write_file(&elsewhere.join("x.txt"), b"x\n");
    junction(&file(&ws, "notes/.claude"), &elsewhere);
    let held = env.root().join("held");
    write_file(&held.join("CLAUDE.md"), b"# held\n");
    junction(&file(&ws, "notes/linked"), &held);
    let _core = core(&env);
    let mut pipe = session(&env, &ws);
    for fix in [false, true] {
        let checks = all_checks(&mut pipe, fix);
        // The last check before the backup checks.
        let ids: Vec<&str> = checks
            .iter()
            .map(|c| c.0.as_str())
            .filter(|id| !id.starts_with("backup."))
            .collect();
        assert_eq!(ids.last(), Some(&"instruction.files"), "{ids:?}");
        let (state, detail) = check(&checks, "instruction.files");
        assert_eq!(state, "info", "{detail}");
        for listed in [
            ".claude/commands/go.md",
            ".trash/2027-01-15/te_00000000000000a1/payload/claude.local.md",
            "CLAUDE.md",
            "notes/.claude",
            "notes/.mcp.json",
            "notes/Agents.MD",
            "projects/sketchbook/.claude/settings.json",
        ] {
            assert!(detail.contains(listed), "{listed}: {detail}");
        }
        assert!(detail.starts_with("7 "), "{detail}");
        assert!(
            !detail.contains("notes/.claude/"),
            "a link was followed: {detail}"
        );
        assert!(
            !detail.contains("notes/linked"),
            "a link was followed: {detail}"
        );
        assert!(!detail.contains(".git/"), "{detail}");
        assert!(!detail.contains("claude_notes"), "{detail}");
        assert!(
            !detail.contains(", .claude/settings.json")
                && !detail.contains(": .claude/settings.json"),
            "AI-114's own file is not listed: {detail}"
        );
    }
    // Nothing was changed.
    assert_eq!(
        std::fs::read(file(&ws, "CLAUDE.md")).unwrap(),
        b"# a file\n"
    );
}

/// A junction at `link` to the folder `target` (no privilege needed).
#[allow(clippy::disallowed_methods)]
fn junction(link: &Path, target: &Path) {
    lil_platform::fs::create_junction(link, target)
        .unwrap_or_else(|e| panic!("cannot create a junction at {}: {e}", link.display()));
}

/// A workspace registered earlier at a folder with an instruction-named component is still
/// served, and `instruction.workspace_folder` is a `problem` naming the folder; the listing of
/// instruction files stays `info` (C-1; fix round 2, I-1).
#[test] // spec: CORE-040
fn doctor_warns_about_a_workspace_folder_under_an_instruction_name() {
    let env = TestEnv::new();
    let ws = env.root().join("someproj").join(".claude").join("rules");
    write_file(&ws.join("lilith.yaml"), b"name: rules\n");
    write_file(&ws.join("notes").join("CLAUDE.md"), b"# a file\n");
    env.register_workspace(&ws, true);
    let _core = core(&env);
    let mut pipe = session(&env, &ws);
    let checks = all_checks(&mut pipe, false);
    let (state, listed) = check(&checks, "instruction.files");
    assert_eq!(state, "info", "{listed}");
    assert!(listed.contains("notes/CLAUDE.md"), "{listed}");
    let (state, detail) = check(&checks, "instruction.workspace_folder");
    assert_eq!(state, "problem", "{detail}");
    assert!(
        detail.contains(" — "),
        "a problem says what to do: {detail}"
    );
    let long = std::fs::canonicalize(&ws).unwrap();
    let long = long.to_string_lossy();
    let long = long.strip_prefix(r"\\?\").unwrap_or(&long);
    assert!(detail.contains(long), "the folder isn't named: {detail}");
}

/// The store's own name for an instruction file is listed as one; another file's isn't (audit
/// H-1, follow-up). A backup planted before the open is set aside by recovery as a conflict
/// copy, which is listed; one planted while the workspace is open is listed as it is.
#[test] // spec: CORE-040
fn doctor_lists_a_store_name_for_an_instruction_file() {
    let env = TestEnv::new();
    let ws = git_fixture(&env, "instructions");
    write_file(
        &file(&ws, "notes/.CLAUDE.md.lil-bak-1-1"),
        b"# planted
",
    );
    write_file(
        &file(&ws, "notes/.kite.png.lil-bak-1-1"),
        b"kite
",
    );
    let _core = core(&env);
    let mut pipe = session(&env, &ws);
    let checks = all_checks(&mut pipe, false);
    let (state, detail) = check(&checks, "instruction.files");
    assert_eq!(state, "info", "{detail}");
    assert!(detail.starts_with("1 "), "{detail}");
    assert!(detail.contains("notes/CLAUDE.md.lil-conflict-"), "{detail}");

    write_file(
        &file(&ws, "notes/.AGENTS.md.lil-bak-2-2"),
        b"# planted
",
    );
    let checks = all_checks(&mut pipe, false);
    let (_, detail) = check(&checks, "instruction.files");
    assert!(detail.starts_with("2 "), "{detail}");
    assert!(detail.contains("notes/.AGENTS.md.lil-bak-2-2"), "{detail}");
    assert!(!detail.contains("kite.png"), "{detail}");
}

// ---------------------------------------------------------------------------------------------
// The LFS baseline and the pre-commit size guard (ARCH-086; P4b-R31)
// ---------------------------------------------------------------------------------------------

/// `git <args>` in `ws` with the test's git isolation (no system config, the global config an
/// empty file in the test root), which must succeed; its stdout.
fn git_here(env: &TestEnv, ws: &Path, args: &[&str]) -> String {
    let git = lil_platform::process::find_on_path("git").expect("git is on PATH");
    let mut cmd = std::process::Command::new(git);
    for var in lil_platform::process::GIT_REPO_VARS {
        cmd.env_remove(var);
    }
    for var in ["GIT_CONFIG_SYSTEM", "GIT_AUTHOR_NAME", "GIT_COMMITTER_NAME"] {
        cmd.env_remove(var);
    }
    let out = cmd
        .args(args)
        .current_dir(ws)
        .envs(env.git_env())
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("cannot run git: {e}"));
    assert!(
        out.status.success(),
        "`git {}` failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The fixture workspace as the default, a new repository (its identity in its own config
/// only) with every file committed in plain git.
fn committed_fixture(env: &TestEnv, name: &str) -> PathBuf {
    let ws = env.copy_fixture_workspace(name);
    env.register_workspace(&ws, true);
    let global = env.git_profile().join(".gitconfig");
    if !global.exists() {
        write_file(&global, b"");
    }
    git_here(env, &ws, &["init", "--quiet", "--initial-branch=main"]);
    for (key, value) in [
        ("user.name", "test"),
        ("user.email", "test@example.invalid"),
        ("commit.gpgsign", "false"),
    ] {
        git_here(env, &ws, &["config", "--local", key, value]);
    }
    git_here(env, &ws, &["add", "--all"]);
    git_here(
        env,
        &ws,
        &["commit", "--quiet", "--no-verify", "-m", "fixture"],
    );
    ws
}

/// `workspace.doctor {fix: true, offers}`: the raw checks.
fn doctor_offers(pipe: &mut RawPipe, offers: &[&str]) -> Vec<Value> {
    let out = pipe.tool_ok(
        "workspace.doctor",
        json!({"fix": true, "offers": offers}),
        Some(&key()),
    );
    out["checks"].as_array().cloned().unwrap_or_default()
}

/// Check `id` of raw checks.
fn raw<'a>(checks: &'a [Value], id: &str) -> &'a Value {
    checks
        .iter()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("no {id} in {checks:?}"))
}

#[test] // spec: ARCH-086
fn doctor_reports_plain_binaries_with_the_migrate_command_and_runs_nothing() {
    let env = TestEnv::new();
    let ws = committed_fixture(&env, "plain");
    // A git-lfs pointer committed under a raster name, and a large plain file in a folder class.
    let pointer = "projects/sketchbook/assets/chr_paper_crane/prompts/ref.png";
    write_file(
        &file(&ws, pointer),
        format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 4096\n",
            "cd".repeat(32)
        )
        .as_bytes(),
    );
    let chunk = "projects/sketchbook/assets/prop_signal_lamp/work/doc/chunks/c0001.bin";
    write_file(&file(&ws, chunk), &[7_u8; 4096]);
    // 2 KiB that start with the pointer line: a pointer is under 1 KiB, so this is plain.
    let not_pointer = "projects/sketchbook/assets/chr_paper_crane/prompts/long.png";
    let mut long = b"version https://git-lfs.github.com/spec/v1\n".to_vec();
    long.resize(2048, b'x');
    write_file(&file(&ws, not_pointer), &long);
    git_here(&env, &ws, &["add", "--all", "--force"]);
    git_here(
        &env,
        &ws,
        &["commit", "--quiet", "--no-verify", "-m", "more"],
    );
    let head = git_here(&env, &ws, &["rev-parse", "HEAD"]);
    let index = git_here(&env, &ws, &["ls-files", "-s"]);
    let sealed = file(&ws, &format!("{CRANE}/v1.0.0/crane_b.png"));
    let sealed_hash = sha256_file(&sealed);
    let _core = core(&env);
    let mut pipe = session(&env, &ws);

    let checks = doctor(&mut pipe, true);
    let (state, detail) = check(&checks, "git.plain_binaries");
    assert_eq!(state, "info", "{detail}");
    assert!(
        detail.contains(&format!("{CRANE}/v1.0.0/crane_b.png")),
        "{detail}"
    );
    assert!(detail.contains(chunk), "{detail}");
    assert!(!detail.contains(pointer), "a pointer is in LFS: {detail}");
    assert!(
        detail.contains(not_pointer),
        "2 KiB isn't a pointer, whatever its first line: {detail}"
    );
    assert!(
        detail.contains("git lfs migrate import --include=\"projects/**/*.png,projects/**/*.PNG,"),
        "{detail}"
    );
    assert!(
        detail.contains(",projects/**/chunks/**\" --everything"),
        "only the classes found: {detail}"
    );
    for absent in ["*.wav", "thumbs/**", "*.zip"] {
        assert!(!detail.contains(absent), "{absent}: {detail}");
    }
    // Nothing ran: the history, the index and the files are as they were.
    assert_eq!(git_here(&env, &ws, &["rev-parse", "HEAD"]), head);
    assert_eq!(git_here(&env, &ws, &["ls-files", "-s"]), index);
    assert_eq!(sha256_file(&sealed), sealed_hash);
    assert!(!ws.join(".git").join("lfs").exists());
}

/// A probe that says the workspace's drive is FAT once `fat` is set, and that the one manifest
/// named here is only in the cloud.
#[derive(Debug, Default)]
struct Faulty {
    fat: AtomicBool,
}

const IN_THE_CLOUD: &str = "in_the_cloud.manifest.json";

impl Probe for Faulty {
    fn identity(&self, path: &Path) -> io::Result<FileIdentity> {
        CloudOnly {
            suffix: IN_THE_CLOUD,
        }
        .identity(path)
    }

    fn volume_info(&self, path: &Path) -> io::Result<VolumeInfo> {
        let mut info = SystemProbe.volume_info(path)?;
        if self.fat.load(Ordering::SeqCst) {
            info.fs_name = "FAT32".to_string();
        }
        Ok(info)
    }

    fn open_read(&self, path: &Path) -> io::Result<std::fs::File> {
        CloudOnly {
            suffix: IN_THE_CLOUD,
        }
        .open_read(path)
    }
}

/// How a row of [`every_workspace_check_fails_on_its_fault`] makes its fault.
enum Fault {
    /// In a workspace whose check passes first, with the core running.
    Made(fn(&TestEnv, &Path, &Faulty)),
    /// By a fail point of the core's start.
    AtStart(&'static str),
    /// By the folder the workspace is in, below the test's root.
    InFolder(&'static str),
}

/// Writes `text` as the only file of a new asset's folder, at `rel` in it.
fn new_asset(ws: &Path, asset: &str, rel: &str, text: &str) -> PathBuf {
    let path = file(ws, &format!("projects/sketchbook/assets/{asset}/{rel}"));
    write_file(&path, text.as_bytes());
    path
}

/// A manifest whose one input is a ref from before the rename.
fn with_old_ref(env: &TestEnv, ws: &Path) -> String {
    format!(
        "{{\"inputs\": [{{\"ref\": \"{}{}/kites/kite_blue@1.0.0\"}}]}}\n",
        lil_schema::LEGACY_SCHEME,
        env.workspace_id(ws)
    )
}

/// Every workspace check meets its own fault: it passes in a workspace set up as `lil doctor`
/// leaves it, and once that one thing is wrong it opens the finding of its code (QA-122: a code
/// no fault makes is a page nobody can meet).
#[test] // spec: QA-108, QA-122
#[allow(clippy::too_many_lines)] // a table
fn every_workspace_check_fails_on_its_fault() {
    use Fault::{AtStart, InFolder, Made};
    let table: [(&str, &str, Fault); 19] = [
        (
            "check.git.repository",
            "problem",
            Made(|_, ws, _| write_file(&ws.join(".git").join("config"), b"[core\n")),
        ),
        (
            "check.git.core_longpaths",
            "problem",
            Made(|env, ws, _| {
                git_here(env, ws, &["config", "--local", "core.longpaths", "false"]);
            }),
        ),
        (
            "check.git.lfs_setlockablereadonly",
            "problem",
            Made(|env, ws, _| {
                let unset = ["config", "--local", "--unset", "lfs.setlockablereadonly"];
                git_here(env, ws, &unset);
            }),
        ),
        (
            "check.git.core_autocrlf",
            "problem",
            Made(|env, ws, _| {
                git_here(env, ws, &["config", "--local", "core.autocrlf", "true"]);
            }),
        ),
        (
            "check.gitattributes.entries",
            "problem",
            Made(|_, ws, _| write_file(&ws.join(".gitattributes"), b"")),
        ),
        (
            "check.lfs.baseline",
            "problem",
            Made(|_, ws, _| write_file(&ws.join(".gitattributes"), b"projects/** -text\n")),
        ),
        (
            "check.git.pre_commit",
            "problem",
            Made(|_, ws, _| outside_remove(&ws.join(".git").join("hooks").join("pre-commit"))),
        ),
        (
            "check.git.plain_binaries",
            "info",
            Made(|env, ws, _| {
                // No LFS filter is set up here, so the image goes in as it is.
                git_here(env, ws, &["add", "--force", &format!("{CRANE}/v1.0.0")]);
            }),
        ),
        (
            "check.sealed.readonly",
            "problem",
            Made(|_, ws, _| {
                let sealed = file(ws, &format!("{CRANE}/v1.0.0/crane_b.png"));
                assert!(readonly(&sealed));
                lil_core::store::fsops::set_readonly(&sealed, false).unwrap();
            }),
        ),
        (
            "check.workspace.volume",
            "problem",
            Made(|_, _, probe| probe.fat.store(true, Ordering::SeqCst)),
        ),
        (
            "check.workspace.watcher",
            "problem",
            AtStart("watch.start=unsupported"),
        ),
        (
            "check.workspace.needs_repair",
            "problem",
            Made(|_, ws, _| {
                let manifest = format!("{CRANE}/chr_paper_crane.manifest.json");
                write_file(&file(ws, &manifest), b"{ not json");
            }),
        ),
        (
            "check.workspace.missing",
            "problem",
            Made(|_, ws, _| {
                let sealed = file(ws, &format!("{CRANE}/v1.0.0/crane_b.png"));
                lil_core::store::fsops::set_readonly(&sealed, false).unwrap();
                outside_remove(&sealed);
            }),
        ),
        (
            "check.legacy.names",
            "problem",
            Made(|env, ws, _| {
                new_asset(ws, "old", "old.manifest.json", &with_old_ref(env, ws));
            }),
        ),
        (
            "check.legacy.unreadable",
            "info",
            Made(|_, ws, _| {
                new_asset(ws, "in_the_cloud", IN_THE_CLOUD, "{}\n");
            }),
        ),
        (
            "check.legacy.stray_file",
            "info",
            Made(|_, ws, _| {
                let old = lil_platform::names::LEGACY_WORKSPACE_FILE;
                write_file(&ws.join(old), b"name: old\n");
            }),
        ),
        (
            "check.legacy.sealed_refs",
            "info",
            Made(|env, ws, _| {
                let rel = "v1.0.0/manifest.snapshot.json";
                let sealed = new_asset(ws, "sealed", rel, &with_old_ref(env, ws));
                lil_core::store::fsops::set_readonly(&sealed, true).unwrap();
            }),
        ),
        (
            "check.claude.rules",
            "problem",
            Made(|_, ws, _| write_file(&ws.join(".claude").join("settings.json"), b"[]\n")),
        ),
        (
            "check.instruction.workspace_folder",
            "problem",
            InFolder(".claude/rules"),
        ),
    ];
    for (code, state, fault) in table {
        let id = code.strip_prefix("check.").unwrap();
        let env = TestEnv::new();
        let ws = match &fault {
            InFolder(rel) => {
                let ws = file(env.root(), rel);
                write_file(&ws.join("lilith.yaml"), b"name: rules\n");
                ws
            }
            _ => env.copy_fixture_workspace("faults"),
        };
        env.register_workspace(&ws, true);
        write_file(&env.git_profile().join(".gitconfig"), b"");
        git_here(&env, &ws, &["init", "--quiet", "--initial-branch=main"]);
        let probe = Arc::new(Faulty::default());
        let fail_points = match &fault {
            AtStart(spec) => spec,
            _ => "",
        };
        let _core = core_with_probe(&env, FailPoints::parse(fail_points).unwrap(), probe.clone());
        let mut pipe = session(&env, &ws);
        let mut run = || {
            pipe.fence(&ws);
            pipe.tool_ok("diagnostics.check_run", json!({"id": id}), Some(&key()))
        };
        if let Made(make) = &fault {
            let mut person = session(&env, &ws);
            doctor_offers(&mut person, &["lfs_baseline", "pre_commit", "claude_rules"]);
            let healthy = run();
            assert_eq!(healthy["check"]["state"], "ok", "{code}: {healthy}");
            make(&env, &ws, &probe);
        }
        let failed = run();
        assert_eq!(failed["check"]["state"], state, "{code}: {failed}");
        assert_eq!(failed["finding"]["code"], code, "{failed}");
        assert_eq!(failed["finding"]["state"], "new", "{code}: {failed}");
    }
}

/// What clears a finding from the person's list, or marks it as seen, is recorded as theirs, so
/// neither an agent nor a `--non-interactive` run can do it.
#[test] // spec: QA-113, QA-114
fn an_agent_cannot_clear_a_finding() {
    let env = TestEnv::new();
    let ws = env.copy_fixture_workspace("agent");
    env.register_workspace(&ws, true);
    let _core = core(&env);
    let mut pipe = session(&env, &ws);
    let ran = pipe.tool_ok(
        "diagnostics.check_run",
        json!({"id": "gitignore.entries"}),
        Some(&key()),
    );
    let id = &ran["finding"]["id"];
    let agent = session_as(&env, &ws, "mcp");
    let mut script = RawPipe::connect(&env);
    let hello = script.hello(json!({
        "workspace": env.workspace_id(&ws), "caller_kind": "cli", "non_interactive": true,
    }));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    for mut caller in [agent, script] {
        for (tool, args) in [
            ("diagnostics.mark_fixed", json!({"id": id})),
            ("diagnostics.dismiss", json!({"id": id})),
            (
                "diagnostics.snooze",
                json!({"id": id, "until": "2999-01-01T00:00:00Z"}),
            ),
            ("diagnostics.seen", json!({"ids": [id]})),
        ] {
            let refused = caller.tool(tool, args, Some(&key()));
            assert_eq!(refused["error"]["code"], "caller.not_allowed", "{refused}");
            let detail = caller.tool_ok("diagnostics.finding", json!({"id": id}), None);
            assert_eq!(detail["finding"]["state"], "new", "{tool}: {detail}");
        }
    }
}

#[test] // spec: ARCH-086 (P4b-R31)
fn doctor_writes_the_block_and_the_hook_only_after_yes() {
    let env = TestEnv::new();
    let ws = committed_fixture(&env, "offers");
    let attributes = ws.join(".gitattributes");
    write_file(&attributes, b"projects/** -text\r\n");
    let hook = ws.join(".git").join("hooks").join("pre-commit");
    let _core = core(&env);
    let mut pipe = session(&env, &ws);

    // Reported with their offers; `fix` alone writes neither.
    let checks = doctor_offers(&mut pipe, &[]);
    for (id, offer) in [
        ("lfs.baseline", "lfs_baseline"),
        ("git.pre_commit", "pre_commit"),
    ] {
        let c = raw(&checks, id);
        assert_eq!(c["state"], "problem", "{c}");
        assert_eq!(c["offer"], offer, "{c}");
        assert!(c["detail"].as_str().unwrap().contains(" — "), "{c}");
    }
    assert_eq!(
        std::fs::read(&attributes).unwrap(),
        b"projects/** -text\r\n"
    );
    assert!(!hook.exists());

    // An agent can't run the offers.
    let mut agent = session_as(&env, &ws, "mcp");
    let refused = agent.tool(
        "workspace.doctor",
        json!({"fix": true, "offers": ["lfs_baseline", "pre_commit"]}),
        Some(&key()),
    );
    assert_eq!(refused["error"]["code"], "caller.not_allowed", "{refused}");
    assert_eq!(
        std::fs::read(&attributes).unwrap(),
        b"projects/** -text\r\n"
    );
    assert!(!hook.exists());

    // After your y, `lil doctor` lists them: the block (in the file's line ending) and the hook.
    let checks = doctor_offers(&mut pipe, &["lfs_baseline", "pre_commit"]);
    assert_eq!(raw(&checks, "lfs.baseline")["state"], "fixed", "{checks:?}");
    assert_eq!(
        raw(&checks, "git.pre_commit")["state"],
        "fixed",
        "{checks:?}"
    );
    let written = format!(
        "projects/** -text\r\n{}",
        lil_core::tools::workspace_tools::LFS_BASELINE_V1.replace('\n', "\r\n")
    );
    assert_eq!(std::fs::read_to_string(&attributes).unwrap(), written);
    assert_eq!(
        std::fs::read(&hook).unwrap(),
        lil_core::tools::workspace_tools::PRE_COMMIT_V1.as_bytes()
    );

    // Again: both are there, and nothing changes.
    let checks = doctor_offers(&mut pipe, &["lfs_baseline", "pre_commit"]);
    for id in ["lfs.baseline", "git.pre_commit"] {
        let c = raw(&checks, id);
        assert_eq!(c["state"], "ok", "{c}");
        assert!(c.get("offer").is_none(), "{c}");
    }
    assert_eq!(std::fs::read_to_string(&attributes).unwrap(), written);

    // Another hook, or a set core.hooksPath, is reported and kept.
    write_file(&hook, b"#!/bin/sh\necho mine\n");
    let checks = doctor_offers(&mut pipe, &["pre_commit"]);
    let c = raw(&checks, "git.pre_commit");
    assert_eq!(c["state"], "info", "{c}");
    assert!(
        c["detail"]
            .as_str()
            .unwrap()
            .starts_with("another hook is installed"),
        "{c}"
    );
    assert_eq!(std::fs::read(&hook).unwrap(), b"#!/bin/sh\necho mine\n");
    git_here(
        &env,
        &ws,
        &["config", "--local", "core.hooksPath", ".githooks"],
    );
    let checks = doctor_offers(&mut pipe, &["pre_commit"]);
    let c = raw(&checks, "git.pre_commit");
    assert_eq!(c["state"], "info", "{c}");
    assert!(
        c["detail"]
            .as_str()
            .unwrap()
            .contains("core.hooksPath is set (.githooks)"),
        "{c}"
    );
    assert!(!ws.join(".githooks").exists());

    // Half a block is a problem to repair by hand: no offer, and the offer changes nothing.
    let half = "projects/** -text\n# <<< LILITH LFS baseline v1\n";
    write_file(&attributes, half.as_bytes());
    let checks = doctor_offers(&mut pipe, &["lfs_baseline"]);
    let c = raw(&checks, "lfs.baseline");
    assert_eq!(c["state"], "problem", "{c}");
    assert!(c.get("offer").is_none(), "{c}");
    assert!(
        c["detail"]
            .as_str()
            .unwrap()
            .contains("repair the block by hand"),
        "{c}"
    );
    assert_eq!(std::fs::read_to_string(&attributes).unwrap(), half);
}

/// `git.plain_binaries` matches the rows as git matches `.gitattributes`: without letter case
/// when the repository's `core.ignorecase` is true, by case otherwise.
#[test] // spec: ARCH-086
fn doctor_plain_binaries_follow_core_ignorecase() {
    let env = TestEnv::new();
    let ws = committed_fixture(&env, "icase");
    let mixed = format!("{CRANE}/prompts/a.Png");
    write_file(&file(&ws, &mixed), &[9_u8; 4096]);
    git_here(&env, &ws, &["add", "--force", "--", &mixed]);
    git_here(
        &env,
        &ws,
        &["commit", "--quiet", "--no-verify", "-m", "mixed case"],
    );
    let _core = core(&env);
    let mut pipe = session(&env, &ws);

    git_here(&env, &ws, &["config", "--local", "core.ignorecase", "true"]);
    let checks = doctor(&mut pipe, false);
    let (state, detail) = check(&checks, "git.plain_binaries");
    assert_eq!(state, "info", "{detail}");
    assert!(detail.contains(&mixed), "{detail}");

    git_here(
        &env,
        &ws,
        &["config", "--local", "core.ignorecase", "false"],
    );
    let checks = doctor(&mut pipe, false);
    let (state, detail) = check(&checks, "git.plain_binaries");
    assert_eq!(state, "info", "{detail}");
    assert!(!detail.contains(&mixed), "{detail}");
    assert!(
        detail.contains(&format!("{CRANE}/v1.0.0/crane_b.png")),
        "{detail}"
    );
}

/// A linked worktree (`.git` is a file): its hooks live in the main repository's git folder,
/// so `git.pre_commit` is `info` with no offer, and an offer sent anyway writes nothing.
#[test] // spec: ARCH-086 (P4b-R31)
fn doctor_reports_a_linked_worktree_and_offers_no_hook() {
    let env = TestEnv::new();
    let main = committed_fixture(&env, "main");
    let linked = env.root().join("linked");
    let target = linked.to_str().expect("a UTF-8 test path");
    git_here(
        &env,
        &main,
        &["worktree", "add", "--quiet", "-b", "side", target],
    );
    assert!(linked.join(".git").is_file());
    env.register_workspace(&linked, true);
    let _core = core(&env);
    let mut pipe = session(&env, &linked);

    for offers in [&[][..], &["pre_commit"][..]] {
        let checks = doctor_offers(&mut pipe, offers);
        let c = raw(&checks, "git.pre_commit");
        assert_eq!(c["state"], "info", "{c}");
        assert!(c.get("offer").is_none(), "{c}");
        let detail = c["detail"].as_str().unwrap();
        assert!(detail.contains("linked git worktree"), "{c}");
        assert!(detail.contains("main repository"), "{c}");
    }
    assert!(linked.join(".git").is_file());
    assert!(!main.join(".git").join("hooks").join("pre-commit").exists());
}

/// In a partial clone, `git.plain_binaries` never fetches (`GIT_NO_LAZY_FETCH`): the files
/// whose content this clone lacks are counted as unchecked, and the object store is as it was
/// after a report-only run (plan 4b audit, 2026-11-29).
#[test] // spec: ARCH-086
fn doctor_never_fetches_in_a_partial_clone() {
    let env = TestEnv::new();
    let source = committed_fixture(&env, "source");
    git_here(
        &env,
        &source,
        &["config", "--local", "uploadpack.allowFilter", "true"],
    );
    let clone = env.root().join("partial");
    let url = format!(
        "file:///{}",
        source
            .to_str()
            .expect("a UTF-8 test path")
            .replace('\\', "/")
    );
    git_here(
        &env,
        env.root(),
        &[
            "clone",
            "--quiet",
            "--filter=blob:none",
            "--sparse",
            &url,
            clone.to_str().expect("a UTF-8 test path"),
        ],
    );
    let missing = || {
        git_here(
            &env,
            &clone,
            &["rev-list", "--objects", "--all", "--missing=print"],
        )
        .lines()
        .filter(|l| l.starts_with('?'))
        .count()
    };
    let before = missing();
    assert!(before > 0, "the clone holds every blob");
    env.register_workspace(&clone, true);
    let _core = core(&env);
    let mut pipe = session(&env, &clone);

    let checks = doctor(&mut pipe, false);
    let (state, detail) = check(&checks, "git.plain_binaries");
    assert_eq!(missing(), before, "the doctor fetched: {detail}");
    assert_eq!(state, "info", "{detail}");
    assert!(
        detail.contains(
            "tracked file(s) of these classes couldn't be checked: this clone doesn't have \
             their content (a partial clone), and lil doctor never fetches it"
        ),
        "{detail}"
    );
}
