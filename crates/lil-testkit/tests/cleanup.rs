//! The in-process fixtures of `lil-core`'s tests shut down before their `TestEnv` drops, so no
//! test folder is left in `%TEMP%` (the rename's carry; plan-2b final review).
//!
//! Each fixture's `shutdown()` closes the hub and joins the state actors, then fails its test if
//! `TestEnv::close` leaves anything behind, so every run of those tests checks it. This test
//! runs five of them in one `cargo test` process, the way the leaks showed up (many tests, one
//! process), and checks that [`lil_testkit::cleanup::leftovers_log`] gained no entry for them.
//! It runs cargo, so it is ignored by default:
//! `cargo nextest run -p lil-testkit --run-ignored only -E 'test(leave_no_test_root)'`.
//!
//! It also checks the test registry roots: a `TestEnv` names its owner in its root and its drop
//! removes it, and the sweep of what killed tests leave ([`lil_testkit::env::sweep`]) follows its
//! rule, checked over a fake registry so no other run's key can be hit. How often it runs
//! ([`lil_testkit::env::sweep_when_due`]) is checked with a mutex and a stamp folder of the test's
//! own.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use lil_platform::desktop::{TestRegistryRoot, test_registry_root};
use lil_testkit::env::{Leftovers, SweepEntry, sweep};

/// The five tests, as `(test binary, test name)`.
const TESTS: [(&str, &str); 5] = [
    (
        "assets",
        "import::import_copy_creates_asset_with_uuid_and_candidate_run",
    ),
    (
        "record",
        "record_runs_after_meter_and_applies_the_plan_in_write_order",
    ),
    (
        "projects",
        "resolve_explicit_then_session_then_hint_then_sketchbook",
    ),
    ("settings", "cascade_is_a_plain_override_chain"),
    (
        "versions",
        "seal_moves_files_and_writes_a_read_only_snapshot",
    ),
];

/// The leftovers log's text from byte `from` on (empty when there is no log).
fn log_since(from: u64) -> String {
    let bytes = std::fs::read(lil_testkit::cleanup::leftovers_log()).unwrap_or_default();
    let from = usize::try_from(from).unwrap_or(usize::MAX).min(bytes.len());
    String::from_utf8_lossy(&bytes[from..]).into_owned()
}

#[test] // spec: QA-040
#[ignore = "runs cargo test for five lil-core test binaries"]
fn in_process_fixtures_leave_no_test_root() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("lil-testkit lives at <workspace>/crates/lil-testkit");
    let before = std::fs::metadata(lil_testkit::cleanup::leftovers_log()).map_or(0, |m| m.len());

    let mut cargo = Command::new(env!("CARGO"));
    cargo.args(["test", "--locked", "--offline", "-p", "lil-core"]);
    cargo.arg("--manifest-path").arg(root.join("Cargo.toml"));
    for (binary, _) in TESTS {
        cargo.args(["--test", binary]);
    }
    cargo.args(["--", "--exact"]);
    cargo.args(TESTS.iter().map(|(_, name)| *name));
    let out = cargo.current_dir(root).output().expect("cargo runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "the five tests failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for (_, name) in TESTS {
        assert!(
            stdout.contains(&format!("test {name} ... ok")),
            "{name} didn't run:\n{stdout}"
        );
    }

    let added = log_since(before);
    let leaked: Vec<&str> = TESTS
        .iter()
        .map(|(_, name)| *name)
        .filter(|name| added.contains(&format!("test `{name}`")))
        .collect();
    assert!(
        leaked.is_empty(),
        "these tests left their folder behind: {leaked:?}\n{added}"
    );
}

/// `reg <args>`; whether it succeeded.
fn reg(args: &[&str]) -> bool {
    Command::new("reg")
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap_or_else(|e| panic!("cannot run reg: {e}"))
        .success()
}

const HOUR: Duration = Duration::from_secs(60 * 60);
const MINUTE: Duration = Duration::from_secs(60);

/// A root as the sweep sees it, last written `age` before `now`.
fn root(id: &str, owner: Option<&str>, now: SystemTime, age: Duration) -> TestRegistryRoot {
    TestRegistryRoot {
        id: id.to_string(),
        owner: owner.map(str::to_string),
        last_written: now - age,
    }
}

/// A folder entry as the sweep sees it, last written `age` before `now`.
fn entry(name: &str, is_dir: bool, now: SystemTime, age: Duration) -> SweepEntry {
    SweepEntry {
        path: PathBuf::from(r"C:\scratch").join(name),
        is_dir,
        modified: now - age,
    }
}

/// A registry of the test's own; the owner "live" runs. It notes what it is asked, in order.
#[derive(Default)]
struct Fake {
    roots: BTreeMap<String, TestRegistryRoot>,
    unreadable: Vec<&'static str>,
    stuck: Vec<&'static str>,
    asked: RefCell<Vec<String>>,
}

impl Fake {
    fn with(roots: impl IntoIterator<Item = TestRegistryRoot>) -> Fake {
        Fake {
            roots: roots.into_iter().map(|r| (r.id.clone(), r)).collect(),
            ..Fake::default()
        }
    }

    fn note(&self, what: &str, name: &str) {
        self.asked.borrow_mut().push(format!("{what} {name}"));
    }

    /// What it was asked since the last call, but the lines that start with `without`.
    fn take(&self, without: &str) -> Vec<String> {
        let mut asked = self.asked.take();
        asked.retain(|line| without.is_empty() || !line.starts_with(without));
        asked
    }
}

impl Leftovers for Fake {
    fn root(&self, id: &str) -> io::Result<Option<TestRegistryRoot>> {
        self.note("look up", id);
        if self.unreadable.contains(&id) {
            return Err(io::Error::other("access denied"));
        }
        Ok(self.roots.get(id).cloned())
    }

    fn alive(&self, owner: &str) -> bool {
        owner == "live"
    }

    fn remove_root(&self, id: &str) -> io::Result<()> {
        self.note("key", id);
        if self.stuck.contains(&id) {
            return Err(io::Error::other("access denied"));
        }
        Ok(())
    }

    fn remove_folder(&self, path: &Path) {
        self.note("folder", &path.file_name().unwrap().to_string_lossy());
        let _ = std::fs::remove_dir_all(path);
    }
}

/// The sweep asks for the registry roots of the ids that old folders name, and for no other: a
/// listing of `HKCU\Software` holds up every process start. A root goes before its folders, and
/// one that can't be read, or removed, keeps them, since nothing else leads to it.
#[test] // spec: QA-038
fn the_sweep_looks_up_only_the_ids_folders_name() {
    let now = SystemTime::now();
    let old = 2 * HOUR;
    let mut fake = Fake::with([
        root("0000000a", Some("dead"), now, old),
        root("0000000b", Some("dead"), now, old),
        root("0000000c", Some("dead"), now, old),
        root("0000000d", Some("dead"), now, old), // no folder names it: it stays
        root("0000000e", Some("dead"), now, old), // only a new folder does
    ]);
    fake.unreadable = vec!["0000000b"];
    fake.stuck = vec!["0000000c"];
    let entries = vec![
        entry("LILITH-test-0000000a", true, now, old),
        entry("lil-testenv-0000000a-x1y2z3", true, now, old),
        entry("lil-testenv-0000000b-x1y2z3", true, now, old),
        entry("lil-testenv-0000000c-x1y2z3", true, now, old),
        entry("LILITH-test-0000000c", true, now, old),
        entry("lil-testenv-0000000e-x1y2z3", true, now, MINUTE),
        entry("LILITH-test-0000000f", true, now, old), // its root is gone
    ];
    let swept = sweep(entries, "", now, 40, &fake);
    assert_eq!(
        fake.take(""),
        [
            "look up 0000000a",
            "key 0000000a",
            "folder LILITH-test-0000000a",
            "folder lil-testenv-0000000a-x1y2z3",
            "look up 0000000b",
            "look up 0000000c",
            "key 0000000c",
            "look up 0000000f",
            "folder LILITH-test-0000000f",
        ]
    );
    let failed: Vec<&str> = swept.failed.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(
        failed,
        [
            r"HKCU\Software\LILITH-test-0000000b",
            r"HKCU\Software\LILITH-test-0000000c",
        ]
    );
}

/// The rule: a root goes only when at least an hour old and its owner, if it names one, is dead;
/// a folder goes only when it is a directory of a `TestEnv`'s name, that old, and has no root.
#[test] // spec: QA-038
fn only_old_leftovers_without_a_live_owner_are_swept() {
    let now = SystemTime::now();
    let old = 2 * HOUR;
    let fake = Fake::with([
        root("0000000b", Some("live"), now, old),
        root("0000000c", Some("dead"), now, 5 * MINUTE), // too new, so its folder waits
        root("0000000d", None, now, old),                // an older test kit's
        root("0000000e", None, now, old),                // the same, with a new folder
        root("0000000f", Some("dead"), now, old),        // a new folder beside the old one
        TestRegistryRoot {
            // Written after `now` (a clock change): kept.
            last_written: now + old,
            ..root("00000010", Some("dead"), now, old)
        },
    ]);
    let entries = vec![
        entry("lil-testenv-Ünïcödé space-0000000a-a1b2c3", true, now, old),
        entry("lil-testenv-0000000b-x1y2z3", true, now, old),
        entry("lil-testenv-0000000c-x1y2z3", true, now, old),
        entry("lil-testenv-0000000d-x1y2z3", true, now, old),
        entry("lil-testenv-0000000e-x1y2z3", true, now, old),
        entry("LILITH-test-0000000e", true, now, MINUTE),
        entry("lil-testenv-0000000f-x1y2z3", true, now, old),
        entry("LILITH-test-0000000f", true, now, MINUTE),
        entry("lil-testenv-00000010-x1y2z3", true, now, old),
        entry("lil-testenv-00000011-x1y2z3", true, now + old, old - MINUTE), // from the future
        entry("lil-testenv-00000012-x1y2z3", false, now, old),               // a file
        entry("lil-testenv-leftovers.log", false, now, old),
        entry("lil-testenv-a1b2c3", true, now, old), // the old form, without an id
        entry("lil-testenv-0000001A-x1y2z3", true, now, old), // not lowercase hex
        entry("LILITH-test-topbarcheck", true, now, old), // a script's
        entry("LILITH-test-00000013-extra", true, now, old),
        entry("LILITH", true, now, old),
        entry("other-0000000a-x1y2z3", true, now, old),
    ];
    let swept = sweep(entries, "", now, 40, &fake);
    assert_eq!(
        fake.take("look up"),
        [
            "folder lil-testenv-Ünïcödé space-0000000a-a1b2c3",
            "key 0000000d",
            "folder lil-testenv-0000000d-x1y2z3",
            "key 0000000f",
            "folder lil-testenv-0000000f-x1y2z3",
        ]
    );
    assert!(swept.failed.is_empty(), "{swept:?}");
}

/// A sweep looks up at most its limit of ids and begins no other id once it removed as many
/// folders, and the next one goes on where it ended: leftovers that have to stay never take the
/// others' turn.
#[test] // spec: QA-038
fn a_sweep_goes_on_where_the_last_one_ended() {
    let now = SystemTime::now();
    let old = 2 * HOUR;
    let kept = (0..5).map(|i| root(&format!("0000000{i}"), Some("live"), now, old));
    let fake = Fake::with(kept);
    let mut entries: Vec<_> = (0..6)
        .map(|i| entry(&format!("lil-testenv-0000000{i}-x1y2z3"), true, now, old))
        .collect();
    let mut last = String::new();
    let mut seen = Vec::new();
    for _ in 0..4 {
        last = sweep(entries.clone(), &last, now, 2, &fake).last;
        seen.push(fake.take(""));
    }
    let look_up = |a: u32, b: u32| vec![format!("look up {a:08x}"), format!("look up {b:08x}")];
    let mut third = look_up(4, 5);
    third.push("folder lil-testenv-00000005-x1y2z3".to_string());
    assert_eq!(seen, [look_up(0, 1), look_up(2, 3), third, look_up(0, 1)]);

    // An id's folders go together, also past the limit; then it is the next sweep's turn.
    entries.truncate(1);
    entries.extend(["9-a", "9-b", "9-c", "a-a"].map(|tail| {
        let name = format!("lil-testenv-0000000{tail}");
        entry(&name, true, now, old)
    }));
    let swept = sweep(entries, "00000005", now, 2, &fake);
    assert_eq!(swept.last, "00000009");
    assert_eq!(fake.take("look up").len(), 3);
}

/// The sweep over real folders (scratch ones, so no other run's folder can be hit), which it
/// finds itself. Time is read as two hours on, so the fresh folders are old.
#[test] // spec: QA-038
fn the_sweep_finds_and_removes_real_folders() {
    let temp = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let make = |dir: &Path, name: &str| {
        let dir = dir.join(name);
        std::fs::create_dir_all(dir.join("local")).unwrap();
        std::fs::write(dir.join("local").join("f.txt"), name).unwrap();
        dir
    };
    let doomed = [
        make(temp.path(), "lil-testenv-00000010-x1y2z3"),
        make(local.path(), "LILITH-test-00000010"),
        make(local.path(), "LILITH-test-00000011"),
    ];
    let kept = [
        make(temp.path(), "lil-testenv-0000001a-x1y2z3"),
        make(local.path(), "LILITH-test-topbarcheck"),
    ];
    let file = temp.path().join("lil-testenv-0000001b-x1y2z3");
    std::fs::write(&file, "a file").unwrap();

    let now = SystemTime::now() + 2 * HOUR;
    let fake = Fake::with([root("0000001a", Some("live"), now, MINUTE)]);
    let dirs = [temp.path().to_path_buf(), local.path().to_path_buf()];
    let entries = lil_testkit::env::folders_with_ids(&dirs).unwrap();
    sweep(entries, "", now, 40, &fake);
    assert!(doomed.iter().all(|d| !d.exists()), "{:?}", fake.take(""));
    assert!(kept.iter().all(|d| d.exists()) && file.exists());
}

/// `lil-test-keys` removes a root only when no sweep can find it (no folder of either kind has
/// its id, whatever its age), it is past the minimum age and no owner of it runs.
#[test] // spec: QA-038
fn only_roots_without_a_folder_are_orphans() {
    let now = SystemTime::now();
    let old = 2 * HOUR;
    let roots = [
        root("0000000a", Some("dead"), now, old), // an orphan
        root("0000000b", None, now, old),         // an orphan of an older test kit
        root("0000000c", Some("live"), now, old),
        root("0000000d", Some("dead"), now, 5 * MINUTE), // too new
        root("0000000e", Some("dead"), now, old),        // the sweep's: a folder names it
        root("0000000f", None, now, old),                // the same, by a new Qt cache folder
    ];
    let folders = [
        entry("lil-testenv-0000000e-x1y2z3", true, now, old),
        entry("LILITH-test-0000000f", true, now, MINUTE),
    ];
    let alive = |owner: &str| owner == "live";
    assert_eq!(
        lil_testkit::env::orphaned_roots(&roots, &folders, now, &alive),
        ["0000000a", "0000000b"]
    );
}

/// `key` and every key below it, each with its values, as `reg query /s` prints them.
fn values_below(key: &str) -> Vec<String> {
    let out = Command::new("reg").args(["query", key, "/s"]).output();
    let out = String::from_utf8_lossy(&out.unwrap().stdout).replace("\r\n", "\n");
    out.split("\n\n")
        .map(|block| block.trim().to_string())
        .filter(|block| !block.is_empty())
        .collect()
}

/// `lil-test-keys` over real keys and folders of this test's own: the keys are below a parent
/// inside the test channel's root, so nothing else can be hit, and the drop removes them. Only a
/// key that has the exact name, no folder of either kind, no living owner and an hour behind it
/// goes, and only with `remove`.
#[test] // spec: QA-038
fn only_an_orphaned_key_is_really_removed() {
    let env = lil_testkit::TestEnv::new();
    let root = env.env.registry_root();
    let parent = format!(r"{root}\keys");
    let alive = lil_testkit::env::process_owner().expect("this process's start time");
    let (pid, started) = alive.split_once(':').unwrap();
    let dead = format!("{pid}:{}", started.parse::<u64>().unwrap() + 1);
    let owner = lil_platform::desktop::TEST_OWNER;
    let plant = |key: &str, name: &str, kind: &str, value: &str| {
        assert!(
            reg(&["add", key, "/v", name, "/t", kind, "/d", value, "/f"]),
            "{key}"
        );
    };

    let orphan = format!(r"{parent}\LILITH-test-0000000a");
    let mut keys = vec![orphan.clone()];
    keys.extend(
        [
            "LILITH-test-0000000c", // a folder in the temporary folder
            "LILITH-test-0000000d", // a Qt cache folder
            "LILITH-test-homecheck",
            "LILITH-test-desktop-0123456789abcdef",
            "LILITH-test-0000001",
            "LILITH-test-000000012",
            "LILITH-test-0000001A",
            "LILITH",
        ]
        .map(|name| format!(r"{parent}\{name}")),
    );
    keys.push(format!(r"{root}\LILITH-test-0000000f")); // beside the parent
    for key in &keys {
        plant(key, owner, "REG_SZ", &dead);
    }
    plant(&format!(r"{orphan}\Classes\x"), "v", "REG_SZ", "text");
    let living = format!(r"{parent}\LILITH-test-0000000b");
    plant(&living, owner, "REG_SZ", &alive);
    let unreadable = format!(r"{parent}\LILITH-test-0000000e");
    plant(&unreadable, owner, "REG_DWORD", "1");

    let dirs = [env.root().join("temp"), env.root().join("app-data")];
    std::fs::create_dir_all(dirs[0].join("lil-testenv-0000000c-x1y2z3")).unwrap();
    std::fs::create_dir_all(dirs[1].join("LILITH-test-0000000d")).unwrap();

    let planted = values_below(&root);
    // The living and the unreadable one, the orphan's two subkeys, the root and the parent.
    assert_eq!(planted.len(), keys.len() + 6, "{planted:#?}");
    let run = |now, remove| {
        let below = parent.strip_prefix(r"HKCU\").unwrap();
        lil_testkit::env::orphaned_keys(below, &dirs, now, remove).unwrap()
    };
    let later = SystemTime::now() + 2 * HOUR;

    let found = run(later, false);
    assert_eq!(found.orphans, ["0000000a"]);
    let counts = (found.readable, found.without_folder, found.unreadable);
    assert_eq!(counts, (4, 2, 1), "{found:?}");
    assert_eq!(values_below(&root), planted, "counting removes nothing");

    let found = run(SystemTime::now(), true);
    assert_eq!(values_below(&root), planted, "everything is too new");
    assert!(found.orphans.is_empty(), "{found:?}");

    let found = run(later, true);
    let gone = orphan.replace("HKCU", "HKEY_CURRENT_USER");
    let mut kept = planted;
    kept.retain(|block| !block.starts_with(&gone));
    assert_eq!(values_below(&root), kept, "only the orphan goes, whole");
    assert!(!reg(&["query", &orphan]));
    assert_eq!((found.orphans.len(), found.failed.len()), (1, 0));
}

/// The owner test: this process is alive; the same pid with another start time, or a value that
/// doesn't parse, isn't.
#[test] // spec: QA-038
fn a_root_owner_is_alive_only_as_this_very_process() {
    let owner = lil_testkit::env::process_owner().expect("this process's start time");
    assert!(lil_testkit::env::owner_alive(&owner), "{owner}");
    let (pid, started) = owner.split_once(':').unwrap();
    let reused = format!("{pid}:{}", started.parse::<u64>().unwrap() + 1);
    assert!(!lil_testkit::env::owner_alive(&reused));
    for bad in ["", "x", "1:", ":1", "4294967296:1"] {
        assert!(!lil_testkit::env::owner_alive(bad), "{bad}");
    }
}

/// A `TestEnv`'s registry root names its owner from the start and is found by its id (nothing but
/// this test's own key is written or removed); one that is there but can't be read is an error,
/// never absent; and the drop removes the root with everything a doctor `y` would write below it.
#[test] // spec: QA-038
fn a_test_env_owns_its_registry_root_and_its_drop_removes_it() {
    let env = lil_testkit::TestEnv::new();
    let id = env.env.channel().to_string();
    let id = id.strip_prefix("test-").unwrap().to_string();
    let ours = test_registry_root(&id).unwrap().expect("our root");
    assert_eq!(ours.id, id);
    assert_eq!(ours.owner, lil_testkit::env::process_owner());
    let age = SystemTime::now()
        .duration_since(ours.last_written)
        .unwrap_or_default();
    assert!(age < Duration::from_secs(600), "{ours:?}");

    let key = env.env.registry_root();
    lil_platform::desktop::register_handlers(&env.env, &env.root().join("lil-image.exe")).unwrap();
    assert!(reg(&["query", &format!(r"{key}\Classes")]));

    let owner = lil_platform::desktop::TEST_OWNER;
    assert!(reg(&["delete", &key, "/v", owner, "/f"]));
    assert_eq!(test_registry_root(&id).unwrap().unwrap().owner, None);
    assert!(reg(&[
        "add",
        &key,
        "/v",
        owner,
        "/t",
        "REG_DWORD",
        "/d",
        "1",
        "/f"
    ]));
    assert!(test_registry_root(&id).is_err(), "not a readable owner");

    drop(env);
    assert_eq!(
        test_registry_root(&id).unwrap(),
        None,
        "left after the drop"
    );
}

/// A process's first `TestEnv` at `now`, over a mutex and a stamp folder of the test's own: the
/// id its sweep begins after, or `None` when it doesn't sweep. The sweep ends at `ends_at`.
fn first_test_env(lock: &str, stamp_dir: &Path, now: SystemTime, ends_at: &str) -> Option<String> {
    let after = RefCell::new(None);
    lil_testkit::env::sweep_when_due(lock, stamp_dir, || now, &|last| {
        assert_eq!(after.replace(Some(last.to_string())), None, "swept twice");
        Ok(ends_at.to_string())
    });
    after.into_inner()
}

/// Of the processes that start within 10 minutes of a sweep that got through everything, none
/// sweeps. Later, or with a stamp from the future (a clock set back), the next one does. After a
/// sweep that ended at an id, the next one goes on from it at once.
#[test] // spec: QA-038
fn test_processes_within_the_interval_sweep_once() {
    let dir = tempfile::tempdir().unwrap();
    let lock = format!(r"Local\lil-testkit-interval-{}", std::process::id());
    let start = SystemTime::now();
    let at = |now, ends_at| first_test_env(&lock, dir.path(), now, ends_at);
    assert_eq!(at(start, "").as_deref(), Some(""), "nothing swept yet");
    assert_eq!(at(start + 9 * MINUTE, "x"), None, "within the interval");
    assert_eq!(at(start + 10 * MINUTE, "a").as_deref(), Some(""), "over");
    assert_eq!(at(start + 11 * MINUTE, "").as_deref(), Some("a"), "goes on");
    assert_eq!(at(start + 20 * MINUTE, "x"), None, "from the last sweep");
    assert_eq!(at(start, "").as_deref(), Some(""), "a stamp to come");
    assert_eq!(at(start + MINUTE, "x"), None, "and is right again");
}

/// The first `TestEnv` of a process at `now`, with a limit of 2, over the folders `left_over` and
/// the registry `fake`: the ids it looked up, or `None` when it didn't sweep. The folders it
/// removed are gone from `left_over`.
fn next_process(
    lock: &str,
    stamp_dir: &Path,
    now: SystemTime,
    left_over: &RefCell<Vec<SweepEntry>>,
    fake: &Fake,
) -> Option<Vec<String>> {
    let looked_up = RefCell::new(None);
    lil_testkit::env::sweep_when_due(lock, stamp_dir, || now, &|after| {
        let swept = sweep(left_over.borrow().clone(), after, now, 2, fake);
        let asked = fake.take("key");
        left_over.borrow_mut().retain(|e| {
            let name = e.path.file_name().unwrap().to_string_lossy();
            !asked.contains(&format!("folder {name}"))
        });
        let ids = asked
            .iter()
            .filter_map(|line| line.strip_prefix("look up "));
        looked_up.replace(Some(ids.map(str::to_string).collect()));
        Ok(swept.last)
    });
    looked_up.into_inner()
}

/// More leftovers than one sweep takes are taken by the processes that start next, one after the
/// other without a wait, and the 10 minutes count once all are gone.
#[test] // spec: QA-038
fn a_backlog_is_swept_by_the_next_processes_without_a_wait() {
    let dir = tempfile::tempdir().unwrap();
    let lock = format!(r"Local\lil-testkit-backlog-{}", std::process::id());
    let start = SystemTime::now();
    let fake = Fake::default();
    let folder = |i| {
        entry(
            &format!("lil-testenv-0000000{i}-x1y2z3"),
            true,
            start,
            2 * HOUR,
        )
    };
    let left_over = RefCell::new((0..6).map(folder).collect());
    let next = |now| next_process(&lock, dir.path(), now, &left_over, &fake);
    let ids = |a: u32, b: u32| Some(vec![format!("{a:08x}"), format!("{b:08x}")]);
    let swept: Vec<_> = (0..4).map(|_| next(start)).collect();
    assert_eq!(swept, [ids(0, 1), ids(2, 3), ids(4, 5), None]);
    assert!(left_over.borrow().is_empty());
    assert_eq!(next(start + 9 * MINUTE), None);
    assert_eq!(next(start + 10 * MINUTE), Some(Vec::new()));
}

/// More ids that have to stay (a living owner, a key that can't be read or removed) than one
/// sweep looks up don't make every process sweep: one round over them, then the 10 minutes count.
#[test] // spec: QA-038
fn leftovers_that_stay_are_passed_once_and_then_the_wait_counts() {
    let dir = tempfile::tempdir().unwrap();
    let lock = format!(r"Local\lil-testkit-staying-{}", std::process::id());
    let start = SystemTime::now();
    let old = 2 * HOUR;
    let owners = ["live", "live", "dead", "dead", "live"];
    let mut fake = Fake::with(
        (0..)
            .zip(owners)
            .map(|(i, owner)| root(&format!("0000000{i}"), Some(owner), start, old)),
    );
    fake.unreadable = vec!["00000002"];
    fake.stuck = vec!["00000003"];
    let folder = |i| entry(&format!("lil-testenv-0000000{i}-x1y2z3"), true, start, old);
    let left_over = RefCell::new((0..5).map(folder).collect());
    let next = |now| next_process(&lock, dir.path(), now, &left_over, &fake);
    let ids = |a: u32, b: u32| Some(vec![format!("{a:08x}"), format!("{b:08x}")]);
    let swept: Vec<_> = (0..4).map(|_| next(start)).collect();
    let last = Some(vec!["00000004".to_string()]);
    assert_eq!(swept, [ids(0, 1), ids(2, 3), last, None]);
    assert_eq!(left_over.borrow().len(), 5, "all stay");
    assert_eq!(next(start + 9 * MINUTE), None);
    assert_eq!(next(start + 10 * MINUTE), ids(0, 1), "the next round");
}

/// A sweep that didn't end leaves no stamp, so the next process makes up for it; a stamp that
/// can't be read or written fails nothing: each process sweeps; and a process that finds
/// another one sweeping skips it at once.
#[test] // spec: QA-038
fn a_sweep_without_a_stamp_is_made_up_for_and_a_busy_one_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let lock = format!(r"Local\lil-testkit-made-up-{}", std::process::id());
    let now = SystemTime::now();
    lil_testkit::env::sweep_when_due(&lock, dir.path(), || now, &|_| {
        Err(io::Error::other("no listing"))
    });
    let killed = std::panic::catch_unwind(|| {
        lil_testkit::env::sweep_when_due(&lock, dir.path(), || now, &|_| panic!("killed part-way"));
    });
    assert!(killed.is_err());
    let swept = |dir: &Path| first_test_env(&lock, dir, now, "a").is_some();
    assert!(swept(dir.path()), "made up for");

    let missing = dir.path().join("missing");
    assert!(swept(&missing));
    assert!(swept(&missing));

    let held = lil_platform::named_mutex::try_lock(&lock).unwrap();
    let skipped = std::thread::scope(|s| s.spawn(|| !swept(&missing)).join().unwrap());
    assert!(skipped, "another process sweeps");
    drop(held);
}

/// The leftovers log is renamed aside once it is over its limit, so a report that opens it later
/// starts a fresh log; the renamed copy (`.old`) is cut to its tail, from a line start. At or
/// below the limit it is left alone.
#[test] // spec: QA-038
fn the_leftovers_log_is_trimmed_to_its_tail_over_the_limit() {
    let dir = tempfile::Builder::new()
        .prefix("lil-testkit-trim-")
        .tempdir()
        .unwrap();
    let log = dir.path().join("lil-testenv-leftovers.log");
    let lines: Vec<String> = (0..100)
        .map(|i| format!("line {i:03} {}", "x".repeat(40)))
        .collect();
    std::fs::write(&log, lines.join("\n") + "\n").unwrap();
    let size = std::fs::metadata(&log).unwrap().len();

    assert!(
        !lil_testkit::env::trim_log(&log, size, 1000).unwrap(),
        "at the limit: kept"
    );
    assert_eq!(std::fs::metadata(&log).unwrap().len(), size);

    assert!(lil_testkit::env::trim_log(&log, size - 1, 1000).unwrap());
    assert!(!log.exists(), "the log itself is a fresh one now");
    let old = dir.path().join("lil-testenv-leftovers.log.old");
    let kept = std::fs::read_to_string(&old).unwrap();
    assert!(kept.len() <= 1000 && kept.len() > 900, "{}", kept.len());
    assert!(kept.starts_with("line "), "from a line start: {kept:?}");
    assert!(
        kept.ends_with(&format!("{}\n", lines[99])),
        "the newest line is kept"
    );
    assert!(!kept.contains("line 000"));
    // A report after the trim lands in the fresh log, and the tail stays as it was.
    let mut fresh = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
        .unwrap();
    std::io::Write::write_all(&mut fresh, b"a new report\n").unwrap();
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "a new report\n");
    assert_eq!(std::fs::read_to_string(&old).unwrap(), kept);
}

/// A `TestEnv` removes its channel's Qt cache folder in the real local app-data folder,
/// `LILITH-test-<own id>`, when it closes; a folder of another id there stays.
#[test] // spec: QA-038
fn closing_a_test_env_removes_its_qt_cache_folder() {
    let env = lil_testkit::TestEnv::new();
    let id = env.env.channel().to_string();
    let id = id.strip_prefix("test-").unwrap().to_string();
    let real = lil_platform::RealLocations::from_system().unwrap();
    let ours = real.local.join(format!("LILITH-test-{id}"));
    std::fs::create_dir_all(ours.join("image").join("cache")).unwrap();
    // Exactly this id: one more character is another channel's folder, never touched.
    let other = real.local.join(format!("LILITH-test-{id}0"));
    std::fs::create_dir_all(&other).unwrap();

    let closed = env.close();
    let ours_left = ours.exists();
    let other_left = other.exists();
    // Exact names, made by this test.
    let _ = std::fs::remove_dir_all(&ours);
    let _ = std::fs::remove_dir_all(&other);
    closed.unwrap();
    assert!(!ours_left, "{} was left", ours.display());
    assert!(other_left, "another id's folder was removed");
}
