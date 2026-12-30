//! A whole backup run with the real restic (`lil dev fetch-tools`; `#[ignore = "restic"]`), in
//! temporary folders, its password command answered by an in-process core.

use lil_testkit::files::sha256_bytes;

use super::*;

/// A copy of the test build's `lil.exe` in this test binary's folder. `lil` trusts a core only
/// when the core's executable is in its own folder (ARCH-027), as `lil.exe` and
/// `lil-core.exe` are in the install folder; the in-process core's executable is this test
/// binary, so the `lil` that restic runs is this copy. It is named for `test`: each test here is a
/// process of its own, and two that run at once can't replace a program the other has running.
#[allow(clippy::disallowed_methods)] // a copy of a test binary, beside the test binary
fn lil_beside_this_core(test: &str) -> PathBuf {
    let here = std::env::current_exe().unwrap();
    let name = format!("lil-for-backup-run-{test}.exe");
    let copy = here.parent().unwrap().join(name);
    std::fs::copy(&lil_testkit::ensure_built().lil, &copy).unwrap();
    copy
}

/// `path` as restic writes it in a snapshot (`/C/a/b`).
fn in_snapshot(path: &Path) -> String {
    let text = path.display().to_string();
    let (drive, rest) = text
        .split_once(":\\")
        .expect("an absolute path with a drive");
    format!("/{drive}/{}", rest.replace('\\', "/"))
}

/// What a test with the real restic has: the fixture, whose repository the real restic made with
/// `password`, and what its runs start.
struct Real {
    f: Fixture,
    exe: PathBuf,
    lil: PathBuf,
    restic_env: SecretEnv,
    password: Secret,
}

impl Real {
    fn ctx(&self) -> RunCtx {
        RunCtx {
            restic_exe: self.exe.clone(),
            restic_pin: lil_core::backup::pin::Pin::compiled(),
            lil_exe: self.lil.clone(),
            restic_env: self.restic_env.clone(),
            restic_within: Duration::from_secs(600),
            ..self.f.ctx()
        }
    }

    /// Makes the repository, through the same runner and password command as a run.
    async fn init(&self) {
        let operation = self.f.shared.operations.open(DST, None);
        let restic = lil_core::backup::restic::Restic::new(
            self.exe.clone(),
            lil_core::backup::pin::Pin::compiled(),
            lil_core::backup::restic::RepoAddr::Folder(self.f.repo.clone()),
            self.f.env.env.local_dir().join("cache").join("restic"),
            lil_core::backup::restic::password_command(&self.lil, DST),
            self.restic_env.clone(),
            &operation,
        )
        .within(Duration::from_secs(600));
        let init = tokio::task::spawn_blocking(move || restic.run(&["init"], |_| {}))
            .await
            .unwrap();
        assert_eq!(init, lil_core::backup::restic::Outcome::Ok);
    }

    /// restic run by hand, as without LILITH: it gets `password` and nothing else of LILITH's.
    fn restic(&self, password: &str, args: &[&str]) -> std::process::Output {
        std::process::Command::new(&self.exe)
            .args(args)
            .env_remove("RESTIC_PASSWORD_COMMAND")
            .env_remove("RESTIC_PASSWORD_FILE")
            .env_remove("RESTIC_REPOSITORY")
            .env("RESTIC_CACHE_DIR", self.f.env.root().join("reader-cache"))
            .env("RESTIC_PASSWORD", password)
            .output()
            .unwrap()
    }
}

/// Runs `test`, called `name`, on a repository the real restic made, with a core that answers its
/// password command.
fn with_the_real_restic(name: &str, test: impl AsyncFnOnce(&Real)) {
    use lil_core::{CoreConfig, start_in_thread};

    let _one = ONE.blocking_lock();
    let exe = lil_platform::env::dev_tool_path("restic").unwrap();
    assert!(
        exe.is_file(),
        "{} is missing: run lil dev fetch-tools",
        exe.display()
    );
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let f = rt.block_on(Fixture::new());
    let password = lil_core::backup::secret::new_password();
    f.shared.secrets.set(&entry(DST), &password).unwrap();
    let mut restic_env = SecretEnv::none();
    for (name, value) in f.env.child_env() {
        restic_env = restic_env.with(
            name.to_string_lossy(),
            Secret::new(value.to_string_lossy().into_owned()),
        );
    }
    let real = Real {
        f,
        exe,
        lil: lil_beside_this_core(name),
        restic_env,
        password,
    };
    // The core runs on its own thread and runtime, as `lil-core.exe` would.
    let _core = start_in_thread(CoreConfig {
        backup: real.f.shared.clone(),
        ..CoreConfig::for_env(real.f.env.env.clone()).expect("core config")
    });
    rt.block_on(async {
        real.init().await;
        test(&real).await;
    });
}

/// The real restic (`lil dev fetch-tools`), run in temporary folders: a repository made with
/// the generated password, three runs (a file changed before the third, which is a month later),
/// then the repository read with that password only: every first pass was forgotten, and
/// retention kept all three backups, which restic saw made on one day, with their tags
/// and host; the newest holds the workspace, the settings and the stage, not what OPS-071 leaves
/// out nor the staged originals; the changed file has its new bytes; the check passes; another
/// password doesn't open it.
///
/// End to end (Appendix L "The password"): every restic the run starts gets its password from
/// the real `lil backup password-command`, which asks an in-process core sharing the run's
/// operations and secret store over the channel's pipe; the core's guard checks, with the real
/// process inspector, that the command's parent is the restic the run started. No password is
/// in restic's environment or arguments.
#[test] // spec: OPS-049, OPS-050, OPS-074, OPS-080
#[ignore = "restic"]
fn the_real_restic_backs_up_retains_and_checks() {
    with_the_real_restic("runs", real_runs);
}

async fn real_runs(real: &Real) {
    let (f, password) = (&real.f, &real.password);
    let first = run::backup(real.ctx(), DST, run::TAG_MANUAL).await.unwrap();
    assert_eq!(first.outcome, RunOutcome::Ok, "{first:?}");
    assert_eq!(f.learned().await.check_round, 1, "the first run checks");
    let second = run::backup(real.ctx(), DST, run::TAG_MANUAL).await.unwrap();
    assert_eq!(second.outcome, RunOutcome::Ok, "{second:?}");
    write_file(&f.ws.path.join("notes").join("a.txt"), b"a changed note");
    f.clock.advance(31 * DAY);
    let third = run::backup(real.ctx(), DST, run::TAG_MANUAL).await.unwrap();
    assert_eq!(third.outcome, RunOutcome::Ok, "{third:?}");
    assert_eq!(third.failed_step, None);
    let learned = f.learned().await;
    assert_eq!(
        learned.check_round, 2,
        "the month-later run checks the next twelfth"
    );
    assert!(learned.size_bytes.is_some_and(|s| s > 0));

    // The repository, read with the generated password only.
    let restic = |password: &str, args: &[&str]| {
        let repo = f.repo.display().to_string();
        real.restic(password, &[&["--repo", &repo], args].concat())
    };
    let listed = restic(password.expose(), &["--json", "snapshots"]);
    assert!(listed.status.success(), "{listed:?}");
    let snapshots: Value = serde_json::from_slice(&listed.stdout).unwrap();
    let snapshots = snapshots.as_array().unwrap();
    // Every first pass was forgotten; retention kept every backup of the last 7 days (the fake
    // clock isn't restic's, so all three are of today), not only the newest of the day.
    let ids: Vec<&str> = snapshots
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            first.backup_id.as_deref().unwrap(),
            second.backup_id.as_deref().unwrap(),
            third.backup_id.as_deref().unwrap()
        ],
        "{snapshots:?}"
    );
    let ws_tag = format!("ws-{}", f.ws.id);
    for kept in snapshots {
        assert_eq!(kept["hostname"], f.env.env.machine_id());
        let mut tags: Vec<&str> = kept["tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t.as_str().unwrap())
            .collect();
        tags.sort_unstable();
        assert_eq!(tags, ["manual", ws_tag.as_str()]);
    }

    let ls = restic(password.expose(), &["ls", "latest"]);
    assert!(ls.status.success(), "{ls:?}");
    let ls = String::from_utf8(ls.stdout).unwrap();
    let has = |path: &Path| ls.lines().any(|l| l == in_snapshot(path));
    let stage = stage::folder(&f.env.env);
    assert!(has(&f.ws.path.join("notes").join("a.txt")), "{ls}");
    assert!(has(&f.env.env.data_dir().join("suite.toml")), "{ls}");
    assert!(has(&stage.join(stage::MAP_FILE)), "{ls}");
    assert!(has(&stage.join("local").join("state.db")), "{ls}");
    let local = f
        .env
        .env
        .workspace_local_dir_for(&f.ws.path, &f.ws.id)
        .unwrap();
    assert!(has(&local.join("assistant").join("c1.jsonl")), "{ls}");
    assert!(!has(&f.ws.path.join(".lilith").join("core.lock")), "{ls}");
    assert!(!has(&stage.join(run::EXCLUDES_FILE)), "{ls}");
    // Each staged file is in the backup as its copy, never as its original.
    let map = restic(
        password.expose(),
        &["dump", "latest", &in_snapshot(&stage.join(stage::MAP_FILE))],
    );
    assert!(map.status.success(), "{map:?}");
    let map: stage::StageMap = serde_json::from_slice(&map.stdout).unwrap();
    let mut staged_files = 0;
    for item in &map.items {
        let Some(copy) = &item.staged else { continue };
        staged_files += 1;
        assert!(has(&stage.join(copy.replace('/', "\\"))), "{copy}: {ls}");
        let (token, rest) = item.restores_to.split_once('/').unwrap();
        let root = match token {
            stage::WORKSPACE => f.ws.path.clone(),
            stage::LOCAL => f.env.env.local_dir(),
            stage::WORKSPACE_LOCAL => local.clone(),
            other => panic!("unexpected token {other}"),
        };
        let original = root.join(rest.replace('/', "\\"));
        assert!(!has(&original), "{} is staged: {ls}", original.display());
    }
    assert!(staged_files >= 3, "{map:?}");

    let note = restic(
        password.expose(),
        &[
            "dump",
            "latest",
            &in_snapshot(&f.ws.path.join("notes").join("a.txt")),
        ],
    );
    assert_eq!(note.stdout, b"a changed note");
    let check = restic(password.expose(), &["check"]);
    assert!(check.status.success(), "{check:?}");
    let wrong = restic("ANOTHERPASSWORDENTIRELY", &["snapshots"]);
    assert_eq!(wrong.status.code(), Some(12), "{wrong:?}");
}

/// The real restic removes an old backup that no rule keeps, and nothing else: of three made on one
/// day long ago, a run removes the middle one. The last is that month's (the 12 monthly ones), and
/// restic keeps the first while the rules have room for more. The new backup is there, and what
/// is left passes restic's own check.
#[test] // spec: OPS-080
#[ignore = "restic"]
fn the_real_restic_removes_an_old_backup_that_no_rule_keeps() {
    with_the_real_restic("retention", async |real| {
        let (f, password) = (&real.f, real.password.expose());
        let repo = f.repo.display().to_string();
        let restic = |args: &[&str]| {
            let out = real.restic(password, &[&["--repo", &repo], args].concat());
            assert!(out.status.success(), "{args:?}: {out:?}");
            out.stdout
        };
        let ids = || -> Vec<String> {
            let listed: Value = serde_json::from_slice(&restic(&["--json", "snapshots"])).unwrap();
            let listed = listed.as_array().unwrap().iter();
            listed
                .map(|s| s["id"].as_str().unwrap().to_string())
                .collect()
        };
        let ws_tag = format!("ws-{}", f.ws.id);
        let note = f.ws.path.join("notes").join("a.txt").display().to_string();
        for hour in ["10", "11", "12"] {
            let at = format!("2024-01-10 {hour}:00:00");
            let host: &str = &f.env.env.machine_id();
            restic(&[
                "backup",
                "--time",
                &at,
                "--host",
                host,
                "--tag",
                run::TAG_MANUAL,
                "--tag",
                &ws_tag,
                &note,
            ]);
        }
        let old = ids();
        assert_eq!(old.len(), 3, "{old:?}");

        let new = run::backup(real.ctx(), DST, run::TAG_MANUAL).await.unwrap();
        assert_eq!(new.outcome, RunOutcome::Ok, "{new:?}");
        assert_eq!(new.failed_step, None);
        let new = new.backup_id.unwrap();
        assert_eq!(ids(), [old[0].clone(), old[2].clone(), new]);
        restic(&["check", "--read-data"]);
    });
}

/// The words of a command line, a part in double quotes being one.
fn command_words(line: &str) -> Vec<String> {
    line.split('"')
        .enumerate()
        .flat_map(|(i, part)| match i % 2 {
            0 => part.split_whitespace().map(str::to_string).collect(),
            _ => vec![part.to_string()],
        })
        .collect()
}

/// The folder a whole backup is restored into. restic gives a folder it restores the original's
/// permissions, so the copy of `C:\Users` may be one its owner can't delete from: dropping this
/// gives the folder's content its plain permissions back, so that the [`TestEnv`] can remove it.
struct Restored(PathBuf);

impl Drop for Restored {
    fn drop(&mut self) {
        if !self.0.is_dir() {
            return;
        }
        let out = std::process::Command::new("icacls")
            .arg(&self.0)
            .args(["/reset", "/T", "/Q"])
            .output();
        if !out.as_ref().is_ok_and(|out| out.status.success()) {
            eprintln!("{} keeps its permissions: {out:?}", self.0.display());
        }
    }
}

/// Whether a whole restore of folders under `root` ended as it may: with exit code 0, or, for a
/// user who isn't an administrator, with 1 and no error but on folders above `root`, whose
/// permissions and times such a user can't set on their copies.
fn restored_whole(out: &std::process::Output, root: &Path) -> bool {
    if out.status.success() {
        return true;
    }
    let text = String::from_utf8_lossy(&out.stderr);
    let failed: Vec<&str> = text
        .lines()
        .filter_map(|l| l.strip_prefix("ignoring error for "))
        .collect();
    let above = |line: &&str| {
        root.ancestors().skip(1).any(|folder| {
            let copy = folder.display().to_string().replacen(":\\", "\\", 1);
            line.starts_with(&format!("\\{copy}: "))
        })
    };
    let total = format!("Fatal: There were {} errors", failed.len());
    out.status.code() == Some(1)
        && !failed.is_empty()
        && failed.iter().all(above)
        && text.lines().any(|l| l.trim() == total)
}

/// Following the README's steps as they stand on the drive, with restic and the password alone,
/// gives the work back: the backup is listed, restored into an empty folder with the old
/// folders under the drive's letter, and each staged file, copied where `stage-map.json` says,
/// has the hash the map gives it; a manifest and the state databases are among them. When restic
/// ends the restore with errors, they are the ones the README names.
#[test] // spec: OPS-050, OPS-075
#[ignore = "restic"]
fn the_readmes_steps_restore_without_lilith() {
    with_the_real_restic("readme", restored_by_the_readme);
}

async fn restored_by_the_readme(real: &Real) {
    let f = &real.f;
    let manifest =
        f.ws.path
            .join("projects")
            .join("p")
            .join("assets")
            .join("a")
            .join("a.manifest.json");
    write_file(&manifest, b"{\"asset\": \"a\"}");
    let saved = run::backup(real.ctx(), DST, run::TAG_MANUAL).await.unwrap();
    assert_eq!(saved.outcome, RunOutcome::Ok, "{saved:?}");
    let id = saved.backup_id.unwrap();

    // Steps 1 and 2: the README's own commands, with their stand-ins filled in.
    let readme = std::fs::read_to_string(f.repo.with_file_name(README_FILE)).unwrap();
    let restored = f.env.root().join("restored");
    let _plain_again = Restored(restored.clone());
    let steps: Vec<Vec<String>> = readme
        .lines()
        .filter_map(|line| line.trim().strip_prefix("restic -r "))
        .map(|rest| {
            command_words(&format!("-r {rest}"))
                .iter()
                .map(|word| {
                    word.replace(r"E:\LILITH-Backups\<folder>", &f.repo.display().to_string())
                        .replace("<id>", &id)
                        .replace(r"C:\restored", &restored.display().to_string())
                })
                .collect()
        })
        .collect();
    assert_eq!(steps.len(), 2, "{readme}");
    for (step, says) in steps.iter().zip([&id[..8], ""]) {
        let args: Vec<&str> = step.iter().map(String::as_str).collect();
        let out = real.restic(real.password.expose(), &args);
        let ended = match says {
            "" => restored_whole(&out, f.env.root()),
            _ => out.status.success(),
        };
        assert!(ended, "{step:?}: {out:?}");
        // The errors a restore ends with without administrator rights, as the README quotes them.
        if !out.status.success() {
            let said = String::from_utf8_lossy(&out.stderr);
            for words in ["Access is denied", r"C\Users", "There were 1 errors"] {
                assert!(said.contains(words), "{words}: {said}");
                assert!(readme.contains(words), "{words}: {readme}");
            }
        }
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains(says), "{step:?}: {text}");
    }

    // Step 3: a file is where it was, under its drive's letter.
    let back = |path: &Path| {
        let old = path.display().to_string();
        lil_platform::fs::long_path(&restored.join(old.replacen(":\\", "\\", 1)))
    };
    let note = f.ws.path.join("notes").join("a.txt");
    assert_eq!(std::fs::read(back(&note)).unwrap(), b"a note");

    // The staged files, put where the map says.
    let stage = stage::folder(&f.env.env);
    let map = std::fs::read(back(&stage.join(stage::MAP_FILE))).unwrap();
    let map: stage::StageMap = serde_json::from_slice(&map).unwrap();
    let mut databases = 0;
    for item in &map.items {
        let (token, rest) = item
            .restores_to
            .split_once('/')
            .unwrap_or((&item.restores_to, ""));
        let place = back(&Path::new(&map.roots[token]).join(rest.replace('/', "\\")));
        let Some(staged) = &item.staged else {
            assert!(place.exists(), "{item:?}");
            continue;
        };
        assert!(!place.exists(), "{item:?}");
        let copy = std::fs::read(back(&stage.join(staged.replace('/', "\\")))).unwrap();
        assert_eq!(
            Some(sha256_bytes(&copy)),
            item.sha256,
            "{}",
            item.restores_to
        );
        write_file(&place, &copy);
        databases += usize::from(item.kind == stage::ItemKind::Sqlite);
    }
    assert!(databases >= 2, "{map:?}");
    assert_eq!(
        std::fs::read(back(&manifest)).unwrap(),
        std::fs::read(&manifest).unwrap()
    );
}
