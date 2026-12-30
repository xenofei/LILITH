//! The runner, `lil dev notes work` (QA-095; Appendix K, "The runner"). Every run uses the
//! `fake-claude` test double, a temporary git repository and a temporary notes folder; no test
//! runs the real `claude`, a real channel or the network.
//!
//! The tests lie in `runner/`, one file per subject. This file holds the fixture and the
//! helpers that more than one of them uses.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lil_notes::land::Landed;
use lil_notes::runner::{CheckRun, Checks, Options, Runner};
use lil_notes::{
    BuildStamp, Kind, Note, NoteId, Pick, Recent, RectPx, Size, SourceLoc, State, StateRecord,
    Store, WindowShot,
};
use lil_platform::Clock;
use serde_json::{Value, json};

#[path = "runner/after_landing.rs"]
mod after_landing;
#[path = "runner/build_record.rs"]
mod build_record;
#[path = "runner/checks.rs"]
mod checks;
#[path = "runner/git_files.rs"]
mod git_files;
#[path = "runner/landing.rs"]
mod landing;
#[path = "runner/run.rs"]
mod run;

/// The `fake-claude` test double (tests/fake-claude).
const FAKE: &str = env!("CARGO_BIN_EXE_fake-claude");

// ---------------------------------------------------------------------------------------------
// The fixture.
// ---------------------------------------------------------------------------------------------

/// A clock the test moves by hand.
#[derive(Debug)]
struct FakeClock(Mutex<SystemTime>);

impl FakeClock {
    fn advance(&self, by: Duration) {
        *self.0.lock().unwrap() += by;
    }
    fn unix(&self) -> u64 {
        self.utc_now().duration_since(UNIX_EPOCH).unwrap().as_secs()
    }
}

impl Clock for FakeClock {
    fn monotonic(&self) -> Duration {
        self.utc_now().duration_since(UNIX_EPOCH).unwrap()
    }
    fn utc_now(&self) -> SystemTime {
        *self.0.lock().unwrap()
    }
    fn local_offset_secs(&self, _utc: SystemTime) -> i32 {
        0
    }
}

/// The variables a check adds to its environment.
type CheckEnv = Vec<(OsString, OsString)>;

/// The checks the runner asked for, as commands, and the environment each added; each passes
/// unless one of its words is in `fail`. A grab (`-L ^grabs$`) writes each of `pngs` into its
/// `LIL_GRAB_DIR`, holding that folder's path, so a before and an after differ.
#[derive(Clone, Default)]
struct Recorded {
    commands: Arc<Mutex<Vec<Vec<String>>>>,
    envs: Arc<Mutex<Vec<CheckEnv>>>,
    fail: Vec<String>,
    pngs: Vec<&'static str>,
}

impl Checks for Recorded {
    fn run(
        &mut self,
        _dir: &Path,
        command: &[String],
        env: &[(OsString, OsString)],
    ) -> std::io::Result<CheckRun> {
        self.commands.lock().unwrap().push(command.to_vec());
        self.envs.lock().unwrap().push(env.to_vec());
        let grab_dir = env
            .iter()
            .find(|(k, _)| k == OsStr::new("LIL_GRAB_DIR"))
            .map(|(_, v)| PathBuf::from(v));
        if command.iter().any(|w| w == "^grabs$")
            && let Some(dir) = grab_dir
        {
            std::fs::create_dir_all(&dir)?;
            for name in &self.pngs {
                std::fs::write(dir.join(name), format!("{name} from {}", dir.display()))?;
            }
        }
        let failed = self.fail.iter().find(|word| command.contains(word));
        Ok(CheckRun {
            passed: failed.is_none(),
            tail: failed.map_or_else(String::new, |word| format!("{word}: error on line 3")),
        })
    }
}

struct Fixture {
    _tmp: tempfile::TempDir,
    checkout: PathBuf,
    worktree: PathBuf,
    store: Store,
    /// fake-claude's folder: what it was given and how often it ran.
    fake: PathBuf,
    clock: Arc<FakeClock>,
    checks: Recorded,
    commit: String,
    /// Added to the runner's children's environment.
    env: Vec<(OsString, OsString)>,
    /// Where a git hook writes its name when it runs; it never should.
    marker: PathBuf,
    /// Notes made so far: each is a second younger than the one before, so they run in order.
    made: std::cell::Cell<u32>,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

impl Fixture {
    fn new() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let checkout = tmp.path().join("LILITH");
        let files = [
            ("apps/lil-ui-kit/qml/A.qml", "Item {}\n"),
            ("apps/lil-ui-kit/qml/B.qml", "Item {}\n"),
            ("apps/lil-ui-kit/qml/C.qml", "Item {}\n"),
            ("apps/lil-ui-kit/qml/D.qml", "Item {}\n"),
            ("apps/lil-ui-kit/tests/tst_a.qml", "TestCase {}\n"),
            // A grab whose QML names the component A: "Run checks" takes A.qml's pictures with
            // it. B, C and D have none.
            ("apps/lil-ui-kit/tests/grab_a.qml", "A {}\n"),
            ("crates/foo/src/lib.rs", "pub fn foo() {}\n"),
            (".claude/settings.json", "{}\n"),
            ("README.md", "test repo\n"),
            ("tools/dev-shell.ps1", "# the developer shell\n"),
        ];
        for (path, text) in files {
            let path = checkout.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        git(&checkout, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "Test"),
            ("user.email", "test@example.invalid"),
            ("core.autocrlf", "false"),
            ("commit.gpgsign", "false"),
        ] {
            git(&checkout, &["config", k, v]);
        }
        git(&checkout, &["add", "-A"]);
        // A tracked hook, as the owner's checkout has, run on every ref change by a git that
        // reads the repository's hooks path.
        let marker = tmp.path().join("hook-ran");
        let hook = checkout.join("tools/git-hooks/reference-transaction");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        let script = format!(
            "#!/bin/sh\necho reference-transaction >> \"{}\"\n",
            marker.to_string_lossy().replace('\\', "/")
        );
        std::fs::write(&hook, script).unwrap();
        git(&checkout, &["add", "-A"]);
        git(&checkout, &["commit", "-q", "-m", "start"]);
        // The plan branch the notes were built on, made before the hooks path is set.
        git(&checkout, &["branch", "plan-4e"]);
        git(&checkout, &["config", "core.hooksPath", "tools/git-hooks"]);
        let commit = git(&checkout, &["rev-parse", "HEAD"]);
        let fake = tmp.path().join("fake");
        std::fs::create_dir_all(&fake).unwrap();
        let start = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        Fixture {
            worktree: tmp.path().join("lilith-notes-runner"),
            store: Store::open(tmp.path().join("local").join("dev-notes")),
            checkout,
            fake,
            clock: Arc::new(FakeClock(Mutex::new(start))),
            checks: Recorded::default(),
            commit,
            env: Vec::new(),
            marker,
            made: std::cell::Cell::new(0),
            _tmp: tmp,
        }
    }

    /// A sent small note of kind `change` with one pointed part, its pictures and `text`.
    fn note(&self, text: &str) -> NoteId {
        self.note_with(text, "Save")
    }

    fn note_with(&self, text: &str, visible_text: &str) -> NoteId {
        self.note_on(text, visible_text, Some("plan-4e"))
    }

    /// [`Fixture::note_with`], built on `plan_branch` (none when the build wasn't on a plan
    /// branch).
    fn note_on(&self, text: &str, visible_text: &str, plan_branch: Option<&str>) -> NoteId {
        self.note_built_on(text, visible_text, plan_branch, &self.commit)
    }

    /// [`Fixture::note_on`], with the build made from `commit`.
    fn note_built_on(
        &self,
        text: &str,
        visible_text: &str,
        plan_branch: Option<&str>,
        commit: &str,
    ) -> NoteId {
        let id = NoteId::new();
        self.made.set(self.made.get() + 1);
        let source = SourceLoc {
            file: "apps/lil-ui-kit/qml/A.qml".into(),
            line: Some(1),
            column: Some(1),
            qml_type: "Item".into(),
            unmapped: false,
        };
        let note = Note {
            schema: 1,
            id: id.clone(),
            created_utc: format!("2026-12-14T10:00:{:02}Z", self.made.get()),
            sent_utc: None,
            app: "lil-image".into(),
            kind: Kind::Change,
            size: Size::Small,
            size_reason: "One pointed part on a change.".into(),
            text: text.into(),
            picks: vec![Pick {
                label_path: vec!["Shell".into(), "saveButton".into()],
                qml_type: "Item".into(),
                object_name: Some("saveButton".into()),
                note_name: None,
                source: Some(source.clone()),
                chain: vec![source],
                rect: RectPx {
                    x: 1,
                    y: 2,
                    width: 30,
                    height: 40,
                },
                window: 1,
                visible_text: Some(visible_text.into()),
                selected_text: None,
                props: serde_json::Map::new(),
                crop: Some("pick-1.png".into()),
            }],
            windows: vec![WindowShot {
                file: "window-1.png".into(),
                picture_rects: Vec::new(),
            }],
            context: json!({"theme": "dark"}),
            recent: Recent {
                events: Vec::new(),
                diagnostics: Vec::new(),
                log: None,
            },
            build: BuildStamp {
                commit: Some(commit.to_string()),
                dirty: false,
                channel: "test-notes".into(),
                plan_branch: plan_branch.map(str::to_string),
            },
            capture_failed: false,
        };
        self.store.save_draft(&note).unwrap();
        let folder = self.store.dir().join(id.as_str());
        std::fs::write(folder.join("pick-1.png"), b"pick picture").unwrap();
        std::fs::write(folder.join("window-1.png"), b"window picture").unwrap();
        self.store.send(&id).unwrap();
        id
    }

    fn options(&self, mode: &str) -> Options {
        let mut env: Vec<(OsString, OsString)> = vec![
            ("FAKE_CLAUDE_DIR".into(), self.fake.clone().into()),
            ("FAKE_CLAUDE_MODE".into(), mode.into()),
            ("FAKE_HOOK_MARKER".into(), self.marker.clone().into()),
            ("FAKE_GITDIR".into(), self.checkout.join(".git").into()),
            (
                "FAKE_OBJECTS".into(),
                self.checkout.join(".git/objects").into(),
            ),
            ("FAKE_COMMIT".into(), self.commit.clone().into()),
            (
                "FAKE_RUNNER_DIR".into(),
                self.store.dir().join("runner").into(),
            ),
            ("FAKE_CHECKOUT".into(), self.checkout.clone().into()),
            (
                "FAKE_NOTES_DIR".into(),
                self.store.dir().to_path_buf().into(),
            ),
        ];
        env.extend(self.env.iter().cloned());
        Options {
            clock: self.clock.clone(),
            env,
            checks: Box::new(self.checks.clone()),
            ..Options::default()
        }
    }

    fn runner(&self, mode: &str) -> lil_notes::Result<Runner> {
        self.runner_with(self.options(mode))
    }

    fn runner_with(&self, options: Options) -> lil_notes::Result<Runner> {
        // The owner's acceptance of `--restricted`'s text, as after the canary; a help the
        // runner can't use has none to accept.
        let _ = lil_notes::runner::accept_claude_help(&self.store, Path::new(FAKE), &options.env);
        Runner::with_options(
            self.store.clone(),
            self.checkout.clone(),
            self.worktree.clone(),
            Some(PathBuf::from(FAKE)),
            options,
        )
    }

    fn state(&self, id: &NoteId) -> StateRecord {
        self.store.get(id).unwrap().1
    }

    fn run_dir(&self, id: &NoteId) -> PathBuf {
        self.store.dir().join(id.as_str()).join("run")
    }

    fn report(&self, id: &NoteId) -> Value {
        let text = std::fs::read_to_string(self.run_dir(id).join("report.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    /// fake-claude's runs (not counting `--version` and `--help`).
    fn runs(&self) -> usize {
        std::fs::read_to_string(self.fake.join("runs"))
            .map(|s| s.trim().parse().unwrap())
            .unwrap_or(0)
    }

    fn commands(&self) -> Vec<Vec<String>> {
        self.checks.commands.lock().unwrap().clone()
    }
}

/// Lands `id` as `lil dev notes land <id> [--onto <onto>]` does, with recorded checks that pass.
fn land_note(fx: &Fixture, id: &NoteId, onto: Option<&str>) -> Result<Landed, String> {
    land_with(fx, id, onto, &mut Recorded::default())
}

/// [`land_note`] with the checks `checks`.
fn land_with(
    fx: &Fixture,
    id: &NoteId,
    onto: Option<&str>,
    checks: &mut Recorded,
) -> Result<Landed, String> {
    lil_notes::land::land(&fx.store, id, onto, &fx.checkout, &fx.worktree, checks)
}

/// Runs the next note and expects it to be `id`.
fn run_one(runner: &mut Runner, id: &NoteId) {
    assert_eq!(runner.run_next().unwrap().as_ref(), Some(id));
}

// ---------------------------------------------------------------------------------------------
// Helpers that more than one part uses.
// ---------------------------------------------------------------------------------------------

/// Approves `id` as the owner would.
fn approve(fx: &Fixture, id: &NoteId) {
    fx.store
        .set_state(id, State::Approved, "app", None)
        .unwrap();
}

/// The runner worktree's git dir in the fixture's checkout.
fn worktree_git_dir(fx: &Fixture) -> PathBuf {
    fx.checkout
        .join(".git")
        .join("worktrees")
        .join("lilith-notes-runner")
}

fn bash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// `git <args>` in the checkout with no hooks at all, as the owner's own tools move a ref in a
/// test: the tracked reference-transaction hook never runs.
fn git_nohooks(fx: &Fixture, args: &[&str]) -> String {
    let none = fx._tmp.path().join("no-hooks");
    std::fs::create_dir_all(&none).unwrap();
    let mut all = vec!["-c".to_string(), format!("core.hooksPath={}", bash(&none))];
    all.extend(args.iter().map(|a| a.to_string()));
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    git(&fx.checkout, &all)
}

/// A commit on the ref `full` (a branch, or `refs/remotes/origin/main`) that writes `text` to
/// `path`, made with no hooks and without touching the checkout's index or files; its id.
fn commit_on(fx: &Fixture, full: &str, path: &str, text: &str) -> String {
    let parent = git_nohooks(fx, &["rev-parse", full]);
    let file = fx._tmp.path().join("blob.txt");
    std::fs::write(&file, text).unwrap();
    let blob = git_nohooks(fx, &["hash-object", "-w", &bash(&file)]);
    let tree = git_nohooks(fx, &["rev-parse", &format!("{parent}^{{tree}}")]);
    // The tree with `path` replaced, through an index of its own.
    let index = fx._tmp.path().join("other-index");
    let with_index = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&fx.checkout)
            .env("GIT_INDEX_FILE", &index)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    with_index(&["read-tree", &tree]);
    with_index(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("100644,{blob},{path}"),
    ]);
    let tree = with_index(&["write-tree"]);
    let _ = std::fs::remove_file(&index);
    let commit = git_nohooks(fx, &["commit-tree", &tree, "-p", &parent, "-m", "moved on"]);
    git_nohooks(fx, &["update-ref", full, &commit]);
    commit
}

/// A bare repository as the checkout's `origin`, holding `main` and `plan-4e`, set up before any
/// run so the runner's copies of the git files include it.
fn add_origin(fx: &Fixture) -> PathBuf {
    let remote = fx._tmp.path().join("origin.git");
    git(fx._tmp.path(), &["init", "-q", "--bare", &bash(&remote)]);
    git_nohooks(fx, &["remote", "add", "origin", &bash(&remote)]);
    git_nohooks(fx, &["push", "-q", "origin", "main", "plan-4e"]);
    remote
}

/// Everything `land` could move: every ref, the checkout's HEAD and the runner worktree's
/// `HEAD` file.
fn refs_and_heads(fx: &Fixture) -> (String, String, Option<Vec<u8>>) {
    (
        git(
            &fx.checkout,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        ),
        git(&fx.checkout, &["rev-parse", "HEAD"]),
        std::fs::read(worktree_git_dir(fx).join("HEAD")).ok(),
    )
}

/// A note proposed by a run and approved, with the runner gone: what `land` takes.
fn approved_note(fx: &Fixture) -> NoteId {
    let b = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    approve(fx, &b);
    b
}

/// Rewrites `id`'s `note.json` (read-only once sent) with `edit`.
fn rewrite_note(fx: &Fixture, id: &NoteId, edit: impl FnOnce(&mut Value)) {
    let path = fx.store.dir().join(id.as_str()).join("note.json");
    let mut note: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    edit(&mut note);
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    std::fs::set_permissions(&path, perms).unwrap();
    std::fs::write(&path, serde_json::to_vec(&note).unwrap()).unwrap();
    lil_platform::fs::set_readonly(&path, true).unwrap();
}

/// Checks that pass and record their commands, and do `during` once, while the first command
/// holding the word `on` (`ctest` unless said otherwise) runs: what the suites could do to the
/// repository while `land` waits for them; or `after` once, right after `land`'s fast-forward
/// ([`Checks::after_fast_forward`]).
struct During {
    commands: Arc<Mutex<Vec<Vec<String>>>>,
    on: &'static str,
    during: Option<Box<dyn FnOnce() + Send>>,
    after: Option<Box<dyn FnOnce() + Send>>,
}

impl During {
    fn new(during: impl FnOnce() + Send + 'static) -> During {
        During::on("ctest", during)
    }

    /// `during` once, while the first command holding the word `on` runs.
    fn on(on: &'static str, during: impl FnOnce() + Send + 'static) -> During {
        During {
            commands: Arc::default(),
            on,
            during: Some(Box::new(during)),
            after: None,
        }
    }

    fn after_fast_forward(after: impl FnOnce() + Send + 'static) -> During {
        During {
            commands: Arc::default(),
            on: "ctest",
            during: None,
            after: Some(Box::new(after)),
        }
    }
}

impl Checks for During {
    fn run(
        &mut self,
        _dir: &Path,
        command: &[String],
        _env: &[(OsString, OsString)],
    ) -> std::io::Result<CheckRun> {
        self.commands.lock().unwrap().push(command.to_vec());
        if command.iter().any(|word| word == self.on)
            && let Some(during) = self.during.take()
        {
            during();
        }
        Ok(CheckRun {
            passed: true,
            tail: String::new(),
        })
    }

    fn after_fast_forward(&mut self) {
        if let Some(after) = self.after.take() {
            after();
        }
    }
}

/// `land` of `id` onto plan-4e with the checks `checks`.
fn land_during(fx: &Fixture, id: &NoteId, checks: &mut During) -> Result<Landed, String> {
    lil_notes::land::land(
        &fx.store,
        id,
        Some("plan-4e"),
        &fx.checkout,
        &fx.worktree,
        checks,
    )
}

/// The proposed note `id`'s commit, after a run of mode `small`.
fn proposed(fx: &Fixture, runner: &mut Runner, id: &NoteId) -> String {
    run_one(runner, id);
    assert_eq!(fx.state(id).state, State::Proposed);
    fx.store.commit(id).unwrap()
}
