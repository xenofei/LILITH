//! A whole backup run (OPS-061, OPS-063, OPS-071 to OPS-076, OPS-080, OPS-081; Appendix L "The
//! stage folder and the two phases", "Retention and the monthly check", "restic's exit codes")
//! with the stand-in restic (`lil-test-restic`, OPS-090): the exact arguments of every call, the
//! checks before restic, the lock, a stale lock, a partial backup, a cancelled first pass and
//! the steps after the backup. The module `readme` has the README a run leaves on the drive, and
//! `real_restic` runs with the real restic.
//!
//! The drive is a temporary folder posing as a mounted volume, the secret store is in memory
//! and no test reads this PC's volumes or sync programs. The core's write gate is one per
//! process, so these tests take turns ([`serial`]). Wall-clock durations here are failure
//! deadlines only, never measurements (QA-031).

#[path = "backup_run/readme.rs"]
mod readme;
#[path = "backup_run/real_restic.rs"]
mod real_restic;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lil_core::backup::Shared;
use lil_core::backup::drive::{BACKUPS_FOLDER, Location, MARKER_FILE};
use lil_core::backup::exclude;
use lil_core::backup::readme::README_FILE;
use lil_core::backup::records::{self, Learned, Record, RunOutcome, Step};
use lil_core::backup::run::{self, Cancelled, Facts, Phase, RunCtx, RunResult};
use lil_core::backup::secret::{Secret, SecretEnv, entry};
use lil_core::backup::stage;
use lil_core::events::PlacedSink;
use lil_core::state::{StateRegistry, WorkspaceRef};
use lil_core::store::{Access, FailPoints};
use lil_core::write_gate::DRAIN_WITHIN;
use lil_platform::Env;
use lil_platform::fs::SyncProvider;
use lil_platform::volume::Volume;
use lil_testkit::files::write_file;
use lil_testkit::owner_words::assert_owner_words;
use lil_testkit::{FakeClock, TestEnv};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

const DST: &str = "dst_0123abcd";
const LABEL: &str = "Blue drive";
const GUID: &str = "{aaaaaaaa-0000-0000-0000-000000000001}";
const REPO_ID: &str = "5f1e0000";
const FIRST: &str = "1111aaaa";
const SECOND: &str = "2222bbbb";
/// The disks the stand-in drive and the workspace are on.
const DRIVE_DISK: u32 = 9;
const WORKSPACE_DISK: u32 = 1;
/// A failure deadline only (QA-031).
const DEADLINE: Duration = Duration::from_secs(60);
const DAY: Duration = Duration::from_secs(24 * 3600);

static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn serial() -> tokio::sync::MutexGuard<'static, ()> {
    ONE.lock().await
}

/// Removes `path` if it is there: a stand-in's log or its rows' use counts, between runs.
#[allow(clippy::disallowed_methods)] // the test's own scratch files
fn clear(path: &Path) {
    let _ = std::fs::remove_file(path);
}

fn status(percent: f64) -> String {
    json!({"message_type": "status", "percent_done": percent}).to_string()
}

fn summary(id: &str, added: u64) -> String {
    json!({"message_type": "summary", "snapshot_id": id, "data_added": added}).to_string()
}

fn row(args: &[&str], stdout: &[String], exit: i32) -> Value {
    json!({"args_contain": args, "stdout": stdout, "exit": exit})
}

/// The script of a run where every call succeeds: the first match wins, so the second pass's
/// row (`--parent`) comes before the first's, and the retention `forget`s before the first
/// snapshot's.
fn ok_rows() -> Vec<Value> {
    vec![
        row(
            &["backup", "--parent"],
            &[status(0.5), summary(SECOND, 20)],
            0,
        ),
        row(&["backup"], &[status(0.25), summary(FIRST, 100)], 0),
        row(&["forget", "--keep-daily"], &[], 0),
        row(&["forget", "--keep-within"], &[], 0),
        row(&["forget"], &[], 0),
        row(&["prune"], &[], 0),
        row(&["check"], &[], 0),
        row(&["unlock"], &[], 0),
    ]
}

/// A phase and percent `on_progress` heard.
type Heard = (Phase, Option<u8>);

struct Fixture {
    states: Arc<StateRegistry>,
    ws: WorkspaceRef,
    drive: PathBuf,
    repo: PathBuf,
    script: PathBuf,
    log: PathBuf,
    shared: Shared,
    clock: Arc<FakeClock>,
    /// The folders the stand-in sync program syncs.
    synced: Arc<Mutex<Vec<PathBuf>>>,
    /// Whether the drive's volume is mounted, and its disks.
    volume: Arc<Mutex<Option<Vec<u32>>>>,
    /// The GUID of the volume the drive folder is on.
    guid: Arc<Mutex<&'static str>>,
    phases: Arc<Mutex<Vec<Heard>>>,
    env: TestEnv,
}

impl Fixture {
    async fn new() -> Fixture {
        let env = TestEnv::new();
        let folder = std::fs::canonicalize(env.make_workspace("w")).unwrap();
        let text = folder.to_string_lossy().into_owned();
        let ws = WorkspaceRef {
            id: Env::workspace_id(&folder),
            path: PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
        };
        write_file(&ws.path.join("notes").join("a.txt"), b"a note");
        write_file(&ws.path.join(".lilith").join("core.lock"), b"");
        let states = Arc::new(StateRegistry::open(&env.env, Arc::new(|_: &str| {})).unwrap());
        states.for_workspace(&ws, Access::ReadWrite).await.unwrap();
        let local = env.env.workspace_local_dir_for(&ws.path, &ws.id).unwrap();
        write_file(&local.join("assistant").join("c1.jsonl"), b"{}\n");

        let drive = env.root().join("drive");
        let repo = drive.join(BACKUPS_FOLDER).join(REPO_ID);
        write_file(
            &repo.join(MARKER_FILE),
            json!({"id": DST, "repo_id": REPO_ID, "created": "2026-12-19T10:00:00Z"})
                .to_string()
                .as_bytes(),
        );
        records::add(
            &env.env,
            &Record {
                id: DST.into(),
                label: LABEL.into(),
                created: "2026-12-19T10:00:00Z".into(),
                repo_id: REPO_ID.into(),
                volume_guid: GUID.into(),
                marker: DST.into(),
                path: records::repository_path(REPO_ID),
            },
            &FailPoints::none(),
        )
        .await
        .unwrap();
        let shared = Shared::for_env(&env.env);
        shared
            .secrets
            .set(&entry(DST), &Secret::new("A".repeat(52)))
            .unwrap();
        let f = Fixture {
            script: env.root().join("script.json"),
            log: env.root().join("calls.jsonl"),
            states,
            ws,
            drive,
            repo,
            shared,
            clock: FakeClock::new(),
            synced: Arc::default(),
            volume: Arc::new(Mutex::new(Some(vec![DRIVE_DISK]))),
            guid: Arc::new(Mutex::new(GUID)),
            phases: Arc::default(),
            env,
        };
        f.script(&[]);
        f
    }

    /// The stand-in's script: `front`, then [`ok_rows`].
    fn script(&self, front: &[Value]) {
        let mut rows = front.to_vec();
        rows.extend(ok_rows());
        // A new script starts its rows' use counts afresh.
        let mut used = self.script.clone().into_os_string();
        used.push(".used");
        clear(Path::new(&used));
        write_file(&self.script, Value::Array(rows).to_string().as_bytes());
    }

    fn facts(&self) -> Facts {
        let (drive, volume, guid, synced) = (
            self.drive.clone(),
            self.volume.clone(),
            self.guid.clone(),
            self.synced.clone(),
        );
        Facts {
            volumes: Arc::new(move || {
                volume
                    .lock()
                    .unwrap()
                    .clone()
                    .map(|disks| Volume {
                        guid: (*guid.lock().unwrap()).into(),
                        root: drive.clone(),
                        label: "BLUE".into(),
                        disks,
                        fixed: true,
                        free_bytes: 1 << 40,
                    })
                    .into_iter()
                    .collect()
            }),
            synced_by: Arc::new(move |path: &Path| {
                synced
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|s| path.starts_with(s))
                    .then_some(SyncProvider::OneDrive)
            }),
            protected: Arc::new(|_: &Path| (Location::Local, vec![WORKSPACE_DISK])),
            free_bytes: Arc::new(|_: &Path| Ok(1 << 40)),
        }
    }

    fn ctx(&self) -> RunCtx {
        let phases = self.phases.clone();
        RunCtx {
            env: self.env.env.clone(),
            shared: self.shared.clone(),
            states: self.states.clone(),
            workspace: self.ws.clone(),
            restic_exe: lil_testkit::ensure_built().test_restic.clone(),
            restic_pin: lil_core::backup::pin::Pin::for_tests_of_file(
                &lil_testkit::ensure_built().test_restic,
            ),
            lil_exe: self.env.root().join("bin").join("lil.exe"),
            clock: self.clock.clone(),
            facts: self.facts(),
            restic_env: SecretEnv::none()
                .with(
                    "LIL_TEST_RESTIC_SCRIPT",
                    Secret::new(self.script.display().to_string()),
                )
                .with(
                    "LIL_TEST_RESTIC_LOG",
                    Secret::new(self.log.display().to_string()),
                ),
            on_progress: Arc::new(move |phase, percent| {
                phases.lock().unwrap().push((phase, percent));
            }),
            cancel: CancellationToken::new(),
            drain_within: DRAIN_WITHIN,
            restic_within: DEADLINE,
            diagnostics: PlacedSink::default(),
            while_paused: None,
        }
    }

    async fn run(&self) -> RunResult {
        words(
            run::backup(self.ctx(), DST, run::TAG_MANUAL)
                .await
                .expect("not cancelled"),
        )
    }

    async fn learned(&self) -> Learned {
        records::learned(self.states.suite(), DST).await.unwrap()
    }

    /// Each restic call's arguments after the global flags, which are checked here.
    fn calls(&self) -> Vec<Vec<String>> {
        let Ok(text) = std::fs::read_to_string(&self.log) else {
            return Vec::new();
        };
        let global = [
            "--json".to_string(),
            "--repo".to_string(),
            self.repo.display().to_string(),
            "--cache-dir".to_string(),
            self.env
                .env
                .local_dir()
                .join("cache")
                .join("restic")
                .display()
                .to_string(),
            "--password-command".to_string(),
            format!(
                "\"{}\" \"backup\" \"password-command\" \"{DST}\"",
                self.env.root().join("bin").join("lil.exe").display()
            ),
        ];
        text.lines()
            .map(|l| {
                let call: Value = serde_json::from_str(l).unwrap();
                let args: Vec<String> = call["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|a| a.as_str().unwrap().to_string())
                    .collect();
                assert_eq!(args[..7], global[..], "the global flags");
                args[7..].to_vec()
            })
            .collect()
    }

    /// A pass's whole argument list (Appendix L).
    fn backup_args(&self, parent: Option<&str>) -> Vec<String> {
        let mut args = vec!["backup".to_string()];
        if let Some(parent) = parent {
            args.extend(["--parent".to_string(), parent.to_string()]);
        }
        args.extend([
            "--host".to_string(),
            self.env.env.machine_id(),
            "--tag".to_string(),
            "manual".to_string(),
            "--tag".to_string(),
            format!("ws-{}", self.ws.id),
        ]);
        let local = self
            .env
            .env
            .workspace_local_dir_for(&self.ws.path, &self.ws.id)
            .unwrap();
        for pattern in exclude::list(&self.ws.path, &local, &self.env.env) {
            args.extend(["--iexclude".to_string(), pattern]);
        }
        let stage = stage::folder(&self.env.env);
        args.extend([
            "--iexclude-file".to_string(),
            stage.join(run::EXCLUDES_FILE).display().to_string(),
        ]);
        let local = self
            .env
            .env
            .workspace_local_dir_for(&self.ws.path, &self.ws.id)
            .unwrap();
        for path in [
            self.ws.path.clone(),
            self.env.env.data_dir(),
            stage,
            local.join("assistant"),
        ] {
            args.push(path.display().to_string());
        }
        args
    }
}

/// `result`, its message checked for internal names (Appendix L "Words").
fn words(result: RunResult) -> RunResult {
    if let Some(message) = &result.message {
        assert_owner_words("a backup run's message", message);
    }
    result
}

fn strs(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_string()).collect()
}

fn forget_manual() -> Vec<String> {
    strs(&[
        "forget",
        "--group-by",
        "host,tags",
        "--tag",
        "manual",
        "--keep-within",
        "7d",
        "--keep-daily",
        "7",
        "--keep-weekly",
        "4",
        "--keep-monthly",
        "12",
    ])
}

fn forget_pre() -> Vec<String> {
    strs(&[
        "forget",
        "--group-by",
        "host,tags",
        "--tag",
        "pre-migration",
        "--tag",
        "pre-risky",
        "--keep-within",
        "90d",
    ])
}

/// The calls that remove old backups: retention's two `forget`s and `prune`, not the `forget`
/// of a run's own first pass.
fn removals(calls: &[Vec<String>]) -> Vec<Vec<String>> {
    calls
        .iter()
        .filter(|c| c[0] == "prune" || (c[0] == "forget" && c.contains(&"--group-by".into())))
        .cloned()
        .collect()
}

/// A whole run: both passes, the forget of the first, the first check and retention, with
/// their exact arguments; the second snapshot is the run's, both passes' data counts, and
/// `last_ok`, `last_run`, the check and the size are recorded. The stage is gone and the lock
/// free afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-071, OPS-074, OPS-080
async fn a_run_keeps_the_second_pass_and_forgets_the_first() {
    let _one = serial().await;
    let f = Fixture::new().await;
    let result = f.run().await;
    assert_eq!(result.outcome, RunOutcome::Ok, "{result:?}");
    assert_eq!(result.code, None);
    assert_eq!(result.backup_id.as_deref(), Some(SECOND));
    assert_eq!(result.bytes_added, Some(120));
    assert_eq!(result.partial_count, 0);
    assert_eq!(
        f.calls(),
        [
            f.backup_args(None),
            f.backup_args(Some(FIRST)),
            strs(&["forget", FIRST]),
            strs(&["check", "--read-data-subset=1/12"]),
            forget_manual(),
            forget_pre(),
            strs(&["prune"]),
        ]
    );
    let learned = f.learned().await;
    assert!(learned.last_ok.is_some(), "{learned:?}");
    assert!(learned.last_seen.is_some());
    let last = learned.last_run.clone().unwrap();
    assert_eq!(last.outcome, RunOutcome::Ok);
    assert_eq!((last.code, last.failed_step), (None, None));
    assert_eq!(
        learned.check_ok, learned.last_ok,
        "the check passed in the run"
    );
    assert_eq!(learned.check_round, 1);
    assert!(!learned.check_failed);
    assert!(learned.size_bytes.is_some_and(|s| s > 0));
    let phases: Vec<Phase> = f
        .phases
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, p)| p.is_none())
        .map(|(phase, _)| *phase)
        .collect();
    assert_eq!(
        phases,
        [
            Phase::Staging,
            Phase::Backup,
            Phase::SecondPass,
            Phase::Check,
            Phase::Retention
        ]
    );
    assert!(
        f.phases
            .lock()
            .unwrap()
            .contains(&(Phase::SecondPass, Some(50)))
    );
    assert!(!stage::folder(&f.env.env).exists(), "the stage is removed");
    assert!(!f.shared.lock.is_held(), "the lock is let go");
    assert!(
        !f.shared.operations.is_open(DST),
        "the operations are closed"
    );
}

/// A second run while one is out is `backup.busy` at once, with no restic call and nothing
/// recorded. Cancelling the first during its first pass kills restic and records nothing: no
/// snapshot was saved, so nothing is forgotten; the stage is gone and the next run succeeds.
/// The first pass's restic prints its progress for an hour, far past the deadline: the run
/// ending at all shows restic was stopped at a line, not waited for.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-074, OPS-081
async fn a_second_run_is_busy_and_a_cancelled_first_pass_leaves_nothing_behind() {
    let _one = serial().await;
    let f = Fixture::new().await;
    f.script(&[json!({
        "args_contain": ["backup"],
        "stdout": [status(0.5)],
        "repeat": 72_000,
        "line_ms": 50,
        "exit": 0,
        "times": 1,
    })]);
    let ctx = f.ctx();
    let cancel = ctx.cancel.clone();
    let first = tokio::spawn(run::backup(ctx, DST, run::TAG_MANUAL));
    let started = Instant::now();
    while f.calls().is_empty() {
        assert!(started.elapsed() < DEADLINE, "the first pass never started");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let busy = f.run().await;
    assert_eq!(busy.outcome, RunOutcome::Failed);
    assert_eq!(busy.code.as_deref(), Some("backup.busy"), "{busy:?}");
    assert_eq!(
        busy.message.as_deref(),
        Some("A backup is already running. Wait for it to finish.")
    );
    assert_eq!(f.calls().len(), 1, "the busy run started no restic");

    cancel.cancel();
    let ended = tokio::time::timeout(DEADLINE, first)
        .await
        .expect("the cancel stops restic, which would print for an hour")
        .unwrap();
    assert_eq!(ended, Err(Cancelled));
    assert_eq!(
        f.calls().len(),
        1,
        "nothing to forget: no snapshot was saved"
    );
    assert_eq!(f.learned().await.last_run, None, "nothing recorded");
    assert_eq!(f.learned().await.last_ok, None);
    assert!(!stage::folder(&f.env.env).exists(), "the stage is removed");
    assert!(!f.shared.lock.is_held());
    assert!(
        !f.shared.operations.is_open(DST),
        "the run's operation is closed"
    );

    let next = f.run().await;
    assert_eq!(next.outcome, RunOutcome::Ok, "{next:?}");
    assert_eq!(next.backup_id.as_deref(), Some(SECOND));
}

/// Exit code 11 on a pass: `restic unlock` (never `--remove-all`) and one retry, which
/// succeeds. A second 11 is `backup.tool`: the run fails, recorded, with nothing forgotten.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-081
async fn a_stale_lock_is_unlocked_once_and_the_call_retried_once() {
    let _one = serial().await;
    let f = Fixture::new().await;
    let locked = |times: u32| {
        json!({"args_contain": ["backup"], "stderr": ["Fatal: unable to create lock in backend: repository is already locked"],
               "exit": 11, "times": times})
    };
    f.script(&[locked(1)]);
    let result = f.run().await;
    assert_eq!(result.outcome, RunOutcome::Ok, "{result:?}");
    let calls = f.calls();
    assert_eq!(calls[0], f.backup_args(None));
    assert_eq!(calls[1], strs(&["unlock"]));
    assert_eq!(calls[2], f.backup_args(None));
    assert_eq!(calls[3], f.backup_args(Some(FIRST)));
    assert!(
        calls
            .iter()
            .all(|c| !c.contains(&"--remove-all".to_string())),
        "{calls:?}"
    );

    clear(&f.log);
    f.script(&[locked(2)]);
    let result = f.run().await;
    assert_eq!(result.outcome, RunOutcome::Failed);
    assert_eq!(result.code.as_deref(), Some("backup.tool"), "{result:?}");
    assert_eq!(
        f.calls(),
        [f.backup_args(None), strs(&["unlock"]), f.backup_args(None)],
        "one unlock, one retry, and no forget"
    );
    let last = f.learned().await.last_run.unwrap();
    assert_eq!(last.outcome, RunOutcome::Failed);
    assert_eq!(last.code.as_deref(), Some("backup.tool"));
}

/// Exit code 3 on the second pass (a file restic couldn't read, such as a rolling snapshot's
/// chunk pruned while restic read it): the backup is kept, `partial`, with the files as token
/// paths in the result and in `last_run`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-076
async fn exit_code_3_is_a_partial_backup_with_its_files() {
    let _one = serial().await;
    let f = Fixture::new().await;
    let local = f
        .env
        .env
        .workspace_local_dir_for(&f.ws.path, &f.ws.id)
        .unwrap();
    let unread = [
        f.ws.path.join("notes").join("held.psd"),
        local.join("assistant").join("gone.jsonl"),
    ];
    let errors: Vec<String> = unread
        .iter()
        .map(|p| {
            json!({"message_type": "error", "error": {"message": "the process cannot access the file"},
                   "during": "archival", "item": p.display().to_string()})
            .to_string()
        })
        .chain([summary(SECOND, 20)])
        .collect();
    f.script(&[row(&["backup", "--parent"], &errors, 3)]);
    let result = f.run().await;
    assert_eq!(result.outcome, RunOutcome::Partial, "{result:?}");
    assert_eq!(result.backup_id.as_deref(), Some(SECOND));
    assert_eq!(result.code.as_deref(), Some("backup.partial"));
    assert_eq!(
        result.message.as_deref(),
        Some("Partial backup: 2 files could not be read")
    );
    assert_eq!(result.partial_count, 2);
    assert_eq!(
        result.files_unread,
        [
            PathBuf::from("<workspace>/notes/held.psd"),
            PathBuf::from("<workspace-local>/assistant/gone.jsonl"),
        ]
    );
    let learned = f.learned().await;
    let last = learned.last_run.unwrap();
    assert_eq!(last.outcome, RunOutcome::Partial);
    assert_eq!(last.partial_count, 2);
    assert_eq!(
        last.files_unread,
        [
            "<workspace>/notes/held.psd",
            "<workspace-local>/assistant/gone.jsonl"
        ]
    );
    assert!(learned.last_ok.is_some(), "a partial backup is a backup");
    assert!(f.calls().contains(&strs(&["forget", FIRST])));
}

/// The checks run before restic and stop the run with their codes, recorded: the drive isn't
/// mounted, a copied marker (another volume GUID holds it) isn't the drive, the repository or
/// the workspace is in a synced folder, the drive is on the workspace's disk, and this PC has
/// no password entry for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-051, OPS-061, OPS-063
async fn the_checks_before_restic_stop_the_run_with_their_codes() {
    let _one = serial().await;
    let f = Fixture::new().await;
    let expect = |result: &RunResult, code: &str, message: &str| {
        assert_eq!(result.outcome, RunOutcome::Failed, "{result:?}");
        assert_eq!(result.code.as_deref(), Some(code), "{result:?}");
        assert_eq!(result.message.as_deref(), Some(message), "{result:?}");
    };

    *f.volume.lock().unwrap() = None;
    let result = f.run().await;
    expect(
        &result,
        "backup.destination_missing",
        "The backup drive Blue drive isn't connected. Connect it, then back up again.",
    );
    let last = f.learned().await.last_run.unwrap();
    assert_eq!(last.code.as_deref(), Some("backup.destination_missing"));
    assert!(last.away, "{last:?}");
    *f.volume.lock().unwrap() = Some(vec![DRIVE_DISK]);

    // The record's marker on a volume with another GUID: a copied folder, never written to.
    *f.guid.lock().unwrap() = "{bbbbbbbb-0000-0000-0000-000000000002}";
    expect(
        &f.run().await,
        "backup.destination_missing",
        "The backup drive Blue drive isn't connected. Connect it, then back up again.",
    );
    *f.guid.lock().unwrap() = GUID;

    f.synced.lock().unwrap().push(f.drive.clone());
    expect(
        &f.run().await,
        "backup.synced_folder",
        "This folder is synced by OneDrive: a backup can't live there",
    );
    f.synced.lock().unwrap().clear();
    f.synced.lock().unwrap().push(f.ws.path.clone());
    expect(
        &f.run().await,
        "backup.synced_folder",
        "The workspace is in a folder synced by OneDrive, so it can't be backed up. Move it out \
         of that folder, then back up again.",
    );
    f.synced.lock().unwrap().clear();

    *f.volume.lock().unwrap() = Some(vec![DRIVE_DISK, WORKSPACE_DISK]);
    expect(
        &f.run().await,
        "backup.same_disk",
        "A backup can't live on the disk it protects",
    );
    *f.volume.lock().unwrap() = Some(vec![DRIVE_DISK]);

    assert!(f.shared.secrets.remove(&entry(DST)).unwrap());
    expect(
        &f.run().await,
        "backup.wrong_password",
        "The backup password on this PC doesn't open the backups on Blue drive. Reconnect them \
         with your recovery sheet: lil backup reconnect.",
    );

    assert!(f.calls().is_empty(), "restic never ran");
    assert_eq!(f.learned().await.last_ok, None);
    assert!(!stage::folder(&f.env.env).exists(), "nothing was staged");
}

/// restic's exit code 10 means a drive pulled out in the middle or a broken repository on one that
/// is there: the run records which, at the first pass, the second and the removal of old backups.
/// Its words go by the same look: they say that nothing was written only when nothing was, that the
/// backups aren't there only when no file of one is, and else that they can't be opened.
/// A drive that is merely away after a failure of another kind isn't, until a run succeeds.
#[tokio::test] // spec: OPS-051, APP-134
async fn a_run_records_whether_its_drive_was_merely_away() {
    let _one = ONE.lock().await;
    let f = Fixture::new().await;
    let here = || Some(vec![DRIVE_DISK]);
    let not_connected =
        "The backup drive Blue drive isn't connected. Connect it, then back up again.";
    let without_backups =
        "The backup drive Blue drive is connected, but LILITH's backups aren't on it.";
    let unopened = "The backup drive Blue drive is connected, but LILITH can't open its backups: a \
                    file they need is missing.";

    // The check, due until one passes; its words are kept till then.
    f.script(&[row(&["check"], &[], 10)]);
    let result = f.run().await;
    assert_eq!(result.failed_step, Some(Step::Check), "{result:?}");
    let learned = f.learned().await;
    for said in [result.message, learned.check_message] {
        assert_eq!(said.as_deref(), Some(without_backups));
    }
    f.script(&[]);
    assert_eq!(f.run().await.code, None);

    for (pulled, files_left) in [(true, false), (false, false), (false, true)] {
        if files_left {
            write_file(&f.repo.join("snapshots").join("1111aaaa"), b"a backup");
        }
        for (phase, step) in [
            (Phase::Backup, &["backup"][..]),
            (Phase::SecondPass, &["backup", "--parent"][..]),
            (Phase::Retention, &["forget", "--keep-daily"][..]),
        ] {
            f.script(&[row(step, &[], 10)]);
            let mut ctx = f.ctx();
            let volume = f.volume.clone();
            ctx.on_progress = Arc::new(move |at, _| {
                if pulled && at == phase {
                    *volume.lock().unwrap() = None;
                }
            });
            let result = run::backup(ctx, DST, run::TAG_MANUAL).await.unwrap();
            assert_eq!(
                result.code.as_deref(),
                Some("backup.destination_missing"),
                "{step:?}: {result:?}"
            );
            let last = f.learned().await.last_run.unwrap();
            assert_eq!(last.away, pulled, "{step:?}: {last:?}");
            let says = match (pulled, files_left) {
                (true, _) => not_connected.to_string(),
                (_, true) => unopened.to_string(),
                _ if phase == Phase::Backup => {
                    format!("{without_backups} Nothing was written to it.")
                }
                _ => without_backups.to_string(),
            };
            assert_eq!(result.message, Some(says), "{step:?}, {pulled}");
            assert_eq!(last.message, result.message);
            *f.volume.lock().unwrap() = here();
            f.script(&[]);
            assert_eq!(f.run().await.code, None);
        }
    }

    // A broken repository, then the drive in the drawer.
    f.script(&[row(&["backup"], &[], 10)]);
    f.run().await;
    *f.volume.lock().unwrap() = None;
    f.run().await;
    assert!(!f.learned().await.last_run.unwrap().away);
    *f.volume.lock().unwrap() = here();
    f.script(&[]);
    assert_eq!(f.run().await.outcome, RunOutcome::Ok);
    *f.volume.lock().unwrap() = None;
    f.run().await;
    assert!(f.learned().await.last_run.unwrap().away);
}

/// A backup that was saved, but whose second pass or clean-up failed, leaves a fault of the drive
/// too: a run that then finds no drive doesn't count it as merely away. A second pass you
/// cancelled is no fault, and a failed check is kept on its own.
#[tokio::test] // spec: OPS-051, APP-134
async fn a_failed_step_is_a_fault_that_a_run_without_the_drive_keeps() {
    let _one = ONE.lock().await;
    let f = Fixture::new().await;
    for (step, args, away) in [
        (Step::Check, Some(&["check"][..]), true),
        (Step::SecondPass, Some(&["backup", "--parent"][..]), false),
        (
            Step::Retention,
            Some(&["forget", "--keep-daily"][..]),
            false,
        ),
        (Step::Prune, Some(&["prune"][..]), false),
        (Step::SecondPass, None, true),
    ] {
        let failing: Vec<Value> = args.iter().map(|args| row(args, &[], 1)).collect();
        f.script(&failing);
        let mut ctx = f.ctx();
        if args.is_none() {
            let cancel = ctx.cancel.clone();
            ctx.on_progress = Arc::new(move |at, _| {
                if at == Phase::SecondPass {
                    cancel.cancel();
                }
            });
        }
        let saved = run::backup(ctx, DST, run::TAG_MANUAL).await.unwrap();
        assert_eq!(
            (saved.outcome, saved.failed_step),
            (RunOutcome::Ok, Some(step)),
            "{saved:?}"
        );
        assert_eq!(saved.code.is_none(), args.is_none(), "{saved:?}");

        // In the drawer, for one run and for the next.
        *f.volume.lock().unwrap() = None;
        for _ in 0..2 {
            f.run().await;
            let learned = f.learned().await;
            let last = learned.last_run.unwrap();
            assert_eq!(last.away, away, "{step:?}, {args:?}: {last:?}");
            assert_eq!(learned.check_failed, step == Step::Check);
        }
        *f.volume.lock().unwrap() = Some(vec![DRIVE_DISK]);
        f.script(&[]);
        assert_eq!(f.run().await.code, None);
    }
}

/// A failed prune doesn't undo the backup: the run stays `ok` and `last_run` names the step with
/// its code and message. A failed check is recorded the same way and is due again at the next
/// run, on the same twelfth; once it passes it isn't due again for 30 days, then reads the next
/// twelfth.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-080
async fn a_failed_step_after_the_backup_is_a_warning_and_a_failed_check_is_due_again() {
    let _one = serial().await;
    let f = Fixture::new().await;
    let failing = |args: &[&str]| {
        json!({"args_contain": args, "stdout": [json!({"message_type": "error",
               "error": {"message": format!("a pack is damaged: {}", "C:\\x\\data\\ab")}}).to_string()],
               "exit": 1})
    };
    f.script(&[failing(&["prune"])]);
    let result = f.run().await;
    assert_eq!(result.outcome, RunOutcome::Ok, "{result:?}");
    assert_eq!(result.failed_step, Some(Step::Prune));
    assert_eq!(result.code.as_deref(), Some("backup.tool"));
    // restic's text is only the detail, under a plain line.
    assert_eq!(
        result.message.as_deref(),
        Some("The backup tool couldn't finish its work on Blue drive. Details below.")
    );
    assert_eq!(result.detail.as_deref(), Some("a pack is damaged: <path>"));
    let learned = f.learned().await;
    assert!(learned.last_ok.is_some());
    let last = learned.last_run.unwrap();
    assert_eq!(last.failed_step, Some(Step::Prune));
    assert_eq!(last.detail.as_deref(), Some("a pack is damaged: <path>"));
    assert_eq!(learned.check_round, 1, "the check came first, and passed");

    clear(&f.log);
    f.clock.advance(31 * DAY);
    f.script(&[json!({"args_contain": ["check"], "stdout": [], "exit": 1,
        "stderr": [json!({"message_type": "exit_error", "code": 1,
                          "message": "Fatal: repository contains errors"}).to_string()]})]);
    let result = f.run().await;
    assert_eq!(result.outcome, RunOutcome::Ok);
    assert_eq!(result.failed_step, Some(Step::Check));
    assert_eq!(
        result.message.as_deref(),
        Some("Some backup data on Blue drive is damaged. Details below.")
    );
    assert_eq!(
        f.calls().last().unwrap(),
        &strs(&["check", "--read-data-subset=2/12"])
    );
    let learned = f.learned().await;
    assert!(learned.check_failed);
    // The stored check message is the plain line the warning and `lil doctor` embed.
    assert_eq!(
        learned.check_message.as_deref(),
        Some("Some backup data on Blue drive is damaged.")
    );

    clear(&f.log);
    f.clock.advance(DAY);
    f.script(&[]);
    let result = f.run().await;
    assert_eq!((result.outcome, result.failed_step), (RunOutcome::Ok, None));
    assert!(
        f.calls()
            .contains(&strs(&["check", "--read-data-subset=2/12"])),
        "the failed check is due again, on the same twelfth"
    );
    let learned = f.learned().await;
    assert!(!learned.check_failed);
    assert_eq!(learned.check_round, 2);
    assert_eq!(
        learned.last_run.unwrap().failed_step,
        None,
        "the warning is gone"
    );

    clear(&f.log);
    f.clock.advance(29 * DAY);
    f.run().await;
    assert!(
        !f.calls().iter().any(|c| c[0] == "check"),
        "not due 29 days after a passing check"
    );
    clear(&f.log);
    f.clock.advance(2 * DAY);
    f.run().await;
    assert!(
        f.calls()
            .contains(&strs(&["check", "--read-data-subset=3/12"]))
    );
}

/// On a drive that may be damaged an old backup can be the only good one, so a check that fails
/// removes none: neither retention's `forget`s nor `prune` runs, in that run or a later one,
/// whatever made the check fail. The next run checks before anything is removed, and the first
/// run whose check passes removes old backups again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-080
async fn a_failed_check_removes_no_backup_until_one_passes() {
    let _one = serial().await;
    let f = Fixture::new().await;
    let all = [forget_manual(), forget_pre(), strs(&["prune"])];
    f.run().await;
    assert_eq!(removals(&f.calls()), all);
    f.clock.advance(31 * DAY);

    let check = strs(&["check", "--read-data-subset=2/12"]);
    // Damaged data, then a check that never got to read any (still locked after the unlock).
    for (exit, stderr) in [
        (1, "Fatal: repository contains errors"),
        (11, "Fatal: repository is already locked"),
    ] {
        clear(&f.log);
        f.script(&[
            json!({"args_contain": ["check"], "stdout": [], "exit": exit,
            "stderr": [json!({"message_type": "exit_error", "code": exit,
                              "message": stderr}).to_string()]}),
        ]);
        let result = f.run().await;
        assert_eq!(result.outcome, RunOutcome::Ok, "{result:?}");
        assert_eq!(result.backup_id.as_deref(), Some(SECOND));
        assert_eq!(result.failed_step, Some(Step::Check));
        let calls = f.calls();
        assert!(calls.contains(&check), "{calls:?}");
        assert_eq!(removals(&calls), Vec::<Vec<String>>::new(), "exit {exit}");
        assert!(f.learned().await.check_failed);
        f.clock.advance(DAY);
    }

    clear(&f.log);
    f.script(&[]);
    let result = f.run().await;
    assert_eq!((result.outcome, result.failed_step), (RunOutcome::Ok, None));
    let calls = f.calls();
    assert_eq!(calls[3], check, "the check comes before any removal");
    assert_eq!(calls[4..], all, "and once it passes, they run again");
    assert!(!f.learned().await.check_failed);
}

/// A check that is cancelled removes no old backup either, and stays due: the next run checks
/// first. The backup is kept and recorded, with no failed step.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-080
async fn a_cancelled_check_removes_no_backup_and_stays_due() {
    let _one = serial().await;
    let f = Fixture::new().await;
    f.script(&[
        json!({"args_contain": ["check"], "stdout": [status(0.5)], "repeat": 72_000,
                      "line_ms": 50, "exit": 0, "times": 1}),
    ]);
    let ctx = f.ctx();
    let cancel = ctx.cancel.clone();
    let running = tokio::spawn(run::backup(ctx, DST, run::TAG_MANUAL));
    let started = Instant::now();
    while !f.calls().iter().any(|c| c[0] == "check") {
        assert!(started.elapsed() < DEADLINE, "the check never started");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    cancel.cancel();
    let result = tokio::time::timeout(DEADLINE, running)
        .await
        .expect("the cancel stops restic, which would print for an hour")
        .unwrap()
        .expect("the backup is saved");
    assert_eq!((result.outcome, result.failed_step), (RunOutcome::Ok, None));
    assert_eq!(removals(&f.calls()), Vec::<Vec<String>>::new());
    assert_eq!(f.learned().await.check_ok, None);

    clear(&f.log);
    let result = f.run().await;
    assert_eq!((result.outcome, result.failed_step), (RunOutcome::Ok, None));
    assert_eq!(f.calls()[3], strs(&["check", "--read-data-subset=1/12"]));
    assert_eq!(
        removals(&f.calls()),
        [forget_manual(), forget_pre(), strs(&["prune"])]
    );
}

/// A second pass that fails doesn't undo the first (OPS-074: the first is forgotten only once
/// the second is saved): the run keeps the first pass's backup, `ok`, `last_ok` set, with
/// `failed_step` `second pass` and the second pass's code and message (a `warning`). Retention
/// still runs, and its own failure doesn't replace the second pass's: the first step that
/// failed is the one recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-074, OPS-080
async fn a_failed_second_pass_keeps_the_first() {
    let _one = serial().await;
    let f = Fixture::new().await;
    f.script(&[
        row(&["backup", "--parent"], &[], 1),
        json!({"args_contain": ["prune"], "stdout": [], "exit": 1,
               "stderr": ["prune went wrong"]}),
    ]);
    let result = f.run().await;
    assert_eq!(result.outcome, RunOutcome::Ok, "{result:?}");
    assert_eq!(result.backup_id.as_deref(), Some(FIRST));
    assert_eq!(result.bytes_added, Some(100));
    assert_eq!(result.failed_step, Some(Step::SecondPass));
    assert_eq!(result.code.as_deref(), Some("backup.tool"));
    let message = result.message.clone().unwrap();
    assert_eq!(
        message,
        "The backup tool couldn't finish its work on Blue drive. Details below."
    );
    assert_eq!(result.detail.as_deref(), Some("restic ended with code 1."));
    assert_eq!(
        f.calls(),
        [
            f.backup_args(None),
            f.backup_args(Some(FIRST)),
            strs(&["check", "--read-data-subset=1/12"]),
            forget_manual(),
            forget_pre(),
            strs(&["prune"]),
        ],
        "no forget of the first; the check and retention run, up to the failed prune"
    );
    let learned = f.learned().await;
    assert!(learned.last_ok.is_some(), "the first pass's backup is kept");
    let last = learned.last_run.unwrap();
    assert_eq!(last.outcome, RunOutcome::Ok);
    assert_eq!(last.failed_step, Some(Step::SecondPass));
    assert_eq!(last.code.as_deref(), Some("backup.tool"));
    assert_eq!(last.message, Some(message));
}

/// A cancel during the second pass keeps the first pass's backup too, recorded like a failed
/// second pass: `failed_step` `second pass`, no code, a message saying it was cancelled. Nothing
/// more runs (no forget, no retention); the stage is removed and the lock let go.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-074
async fn a_cancelled_second_pass_keeps_the_first() {
    let _one = serial().await;
    let f = Fixture::new().await;
    let slow: Vec<String> = (0..600).map(|i| status(f64::from(i) / 600.0)).collect();
    f.script(&[
        json!({"args_contain": ["backup", "--parent"], "stdout": slow, "exit": 0,
               "line_ms": 50}),
    ]);
    let ctx = f.ctx();
    let cancel = ctx.cancel.clone();
    let running = tokio::spawn(run::backup(ctx, DST, run::TAG_MANUAL));
    let started = Instant::now();
    while f.calls().len() < 2 {
        assert!(
            started.elapsed() < DEADLINE,
            "the second pass never started"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    cancel.cancel();
    let result = words(
        tokio::time::timeout(DEADLINE, running)
            .await
            .unwrap()
            .unwrap()
            .expect("the first pass's backup is kept, not a cancelled run"),
    );
    assert_eq!(result.outcome, RunOutcome::Ok, "{result:?}");
    assert_eq!(result.backup_id.as_deref(), Some(FIRST));
    assert_eq!(result.failed_step, Some(Step::SecondPass));
    assert_eq!(result.code, None);
    assert_eq!(result.message.as_deref(), Some(run::SECOND_PASS_CANCELLED));
    assert_eq!(f.calls(), [f.backup_args(None), f.backup_args(Some(FIRST))]);
    assert!(f.repo.with_file_name(README_FILE).is_file());
    let learned = f.learned().await;
    assert!(learned.last_ok.is_some());
    let last = learned.last_run.unwrap();
    assert_eq!(last.failed_step, Some(Step::SecondPass));
    assert_eq!(last.code, None);
    assert!(!stage::folder(&f.env.env).exists(), "the stage is removed");
    assert!(!f.shared.lock.is_held());
    assert!(!f.shared.operations.is_open(DST));
}

/// Exit code 3 makes a run partial even when restic named no file: `partial_count` is then 1.
/// A file named twice counts once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-076
async fn exit_code_3_is_partial_even_with_no_file_named() {
    let _one = serial().await;
    let f = Fixture::new().await;
    f.script(&[row(&["backup", "--parent"], &[summary(SECOND, 20)], 3)]);
    let result = f.run().await;
    assert_eq!(result.outcome, RunOutcome::Partial, "{result:?}");
    assert_eq!(result.partial_count, 1);
    assert_eq!(result.code.as_deref(), Some("backup.partial"));
    assert_eq!(
        result.message.as_deref(),
        Some("Partial backup: 1 file could not be read")
    );
    assert!(result.files_unread.is_empty());

    let held = f.ws.path.join("notes").join("held.psd");
    let error = json!({"message_type": "error", "error": {"message": "locked"},
                       "during": "archival", "item": held.display().to_string()})
    .to_string();
    f.script(&[row(
        &["backup", "--parent"],
        &[error.clone(), error, summary(SECOND, 20)],
        3,
    )]);
    let result = f.run().await;
    assert_eq!(result.partial_count, 1, "{result:?}");
    assert_eq!(
        result.files_unread,
        [PathBuf::from("<workspace>/notes/held.psd")]
    );
}

/// Refused before anything, with nothing recorded: an unknown destination, a tag other than
/// `manual`, and a core that doesn't hold the workspace read-write (its writers aren't behind
/// this core's write gate).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-074, OPS-078
async fn a_run_is_refused_before_anything_when_it_cant_be_made() {
    let _one = serial().await;
    let f = Fixture::new().await;
    let unknown = words(
        run::backup(f.ctx(), "dst_ffffffff", run::TAG_MANUAL)
            .await
            .unwrap(),
    );
    assert_eq!(unknown.code.as_deref(), Some("params.invalid"));
    let tagged = words(run::backup(f.ctx(), DST, "scheduled").await.unwrap());
    assert_eq!(tagged.code.as_deref(), Some("params.invalid"));
    let other = WorkspaceRef {
        id: "0123456789abcdef".into(),
        ..f.ws.clone()
    };
    let not_held = words(
        run::backup(
            RunCtx {
                workspace: other,
                ..f.ctx()
            },
            DST,
            run::TAG_MANUAL,
        )
        .await
        .unwrap(),
    );
    assert_eq!(not_held.code.as_deref(), Some("state.unavailable"));
    assert!(f.calls().is_empty());
    assert_eq!(f.learned().await, Learned::default());
}
