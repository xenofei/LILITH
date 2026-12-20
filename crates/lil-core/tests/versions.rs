//! Sealed versions (ARCH-075, CORE-026, CORE-028, CORE-033, CORE-035, CORE-041): `seal` under
//! the per-asset `version_lock`, read-only sealed files and snapshot, copies of files others
//! were derived from, `source/` outside the content hash, no half-filled version after a
//! failure, post-move identities, sealed folders and manifest `locks` refused, and legacy
//! folders read as they are.
//!
//! Every test runs on tokio's paused clock and a `FakeClock`, so retry budgets pass without
//! real sleeps (QA-031). Fixture files are made with `lil_testkit::files::write_file`.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lil_core::state::{StateDb, StateScope};
use lil_core::store::{Expect, FailPoints, SealRequest, Store, StoreError, Writer, WsPath};
use lil_platform::fs::{Probe, Share, SystemProbe};
use lil_schema::{Manifest, Version, version_content_hash};
use lil_testkit::files::write_file;
use lil_testkit::{
    FakeClock, HandleHolder, SeqIds, TestEnv, sha256_bytes, version_content_hash_of,
};
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------------
// Fixture.
// ---------------------------------------------------------------------------------------------

const PROJECT: &str = "sketchbook";
const ASSET_ID: &str = "crane";
/// The fixture asset's folder.
const ASSET: &str = "projects/sketchbook/assets/crane";
/// Its manifest.
const MANIFEST: &str = "projects/sketchbook/assets/crane/crane.manifest.json";
const FILE_ATTRIBUTE_READONLY: u32 = 0x1;

/// A workspace folder and its `state.db`, both under the test's own root.
struct Ws {
    root: PathBuf,
    state: Arc<StateDb>,
    clock: Arc<FakeClock>,
    /// Last: fields drop in order, and the folder cannot go while `state` holds state.db open.
    env: TestEnv,
}

fn no_fatal() -> Arc<dyn Fn(&str) + Send + Sync> {
    Arc::new(|what: &str| panic!("unexpected fatal report: {what}"))
}

fn workspace() -> Ws {
    let env = TestEnv::with_label("Ünïcödé space");
    let root = env.make_workspace("versions");
    Ws::at(env, root)
}

impl Ws {
    /// Joins the `state.db` actor, then removes the test's folder, which nothing holds open
    /// any more, and fails the test if anything in it was left behind.
    async fn shutdown(self) {
        let Ws { state, env, .. } = self;
        state.close();
        drop(state);
        if let Err(left) = env.close() {
            panic!("the test's folder was left behind: {left:?}");
        }
    }

    fn at(env: TestEnv, root: PathBuf) -> Ws {
        let root = std::fs::canonicalize(root).unwrap();
        let text = root.to_string_lossy().into_owned();
        let root = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text));
        let db = env.root().join("local-ws").join("state.db");
        let state =
            Arc::new(StateDb::open(&db, StateScope::Workspace, no_fatal()).expect("state.db"));
        Ws {
            root,
            state,
            clock: FakeClock::new(),
            env,
        }
    }

    fn store(&self, fp: Arc<FailPoints>) -> Arc<Store> {
        Arc::new(
            Store::new(
                self.root.clone(),
                self.state.clone(),
                fp,
                self.clock.clone(),
                Arc::new(SeqIds::new()),
                Arc::new(SystemProbe),
            )
            .with_machine("testmachine"),
        )
    }

    fn plain(&self) -> Arc<Store> {
        self.store(FailPoints::none())
    }

    fn file(&self, rel: &str) -> PathBuf {
        rel.split('/').fold(self.root.clone(), |p, c| p.join(c))
    }

    fn read(&self, rel: &str) -> Vec<u8> {
        std::fs::read(self.file(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"))
    }

    fn exists(&self, rel: &str) -> bool {
        self.file(rel).exists()
    }

    fn read_only(&self, rel: &str) -> bool {
        read_only(&self.file(rel))
    }

    /// Writes the files of run `run` into `candidates/<run>/` and a manifest with that run:
    /// `files` are `(name, role, from)`; a name may hold `/` (a `source/` file, which is not
    /// a run file record).
    fn run(&self, run: &str, files: &[(&str, &str, Option<&str>)]) -> Manifest {
        let mut records = Vec::new();
        for (name, role, from) in files {
            let bytes = format!("{run}/{name}").into_bytes();
            write_file(
                &self.file(&format!("{ASSET}/candidates/{run}/{name}")),
                &bytes,
            );
            if name.starts_with("source/") {
                continue;
            }
            let mut record = json!({
                "path": format!("candidates/{run}/{name}"),
                "role": role,
                "sha256": sha256_bytes(&bytes),
            });
            if let Some(from) = from {
                record["from"] = json!(from);
            }
            records.push(record);
        }
        let mut m = self.manifest().unwrap_or_else(|| {
            Manifest::new(
                PROJECT,
                ASSET_ID,
                "image",
                "00000000-0000-4000-8000-0000000000aa",
            )
        });
        m.push(
            "candidate_runs",
            json!({
                "run_id": run,
                "path": format!("candidates/{run}/"),
                "status": "open",
                "created": "2027-01-15T08:00:00Z",
                "target_version": "1.0.0",
                "files": records,
                "pinned": false,
            }),
        )
        .unwrap();
        write_file(&self.file(MANIFEST), m.to_text().as_bytes());
        m
    }

    fn manifest(&self) -> Option<Manifest> {
        let bytes = std::fs::read(self.file(MANIFEST)).ok()?;
        Some(
            Manifest::parse(std::str::from_utf8(&bytes).unwrap())
                .unwrap()
                .0,
        )
    }

    /// The names under `rel` (recursive, `/`-separated), sorted; none when it is missing.
    fn tree(&self, rel: &str) -> Vec<String> {
        let mut out = Vec::new();
        walk(&self.file(rel), "", &mut out);
        out.sort();
        out
    }

    /// The staging folder's `seal-*` folders, workspace-relative.
    fn seal_folders(&self) -> Vec<String> {
        let staging = self.file(".lilith/staging");
        let Ok(entries) = std::fs::read_dir(&staging) else {
            return Vec::new();
        };
        entries
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("seal-"))
            .map(|n| format!(".lilith/staging/{n}"))
            .collect()
    }
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let entry = entry.unwrap();
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        if entry.file_type().unwrap().is_dir() {
            walk(&entry.path(), &format!("{name}/"), out);
        } else {
            out.push(name);
        }
    }
}

fn read_only(path: &Path) -> bool {
    std::fs::metadata(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .permissions()
        .readonly()
}

fn p(rel: &str) -> WsPath {
    WsPath::parse(rel).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn v(text: &str) -> Version {
    text.parse().unwrap()
}

fn request(run: &str, version: &str, files: &[&str], snapshot: Manifest) -> SealRequest {
    SealRequest {
        project: PROJECT.to_string(),
        asset_id: ASSET_ID.to_string(),
        version: v(version),
        run_id: run.to_string(),
        files: files.iter().map(|f| (*f).to_string()).collect(),
        snapshot,
        expected: Default::default(),
    }
}

/// Seals under the asset's version lock, as `asset.signoff` does.
async fn seal(store: &Store, req: SealRequest) -> Result<lil_core::store::Sealed, StoreError> {
    let guard = store
        .version_lock(&req.project, &req.asset_id)
        .lock_owned()
        .await;
    store.seal(&guard, req, Writer::Other).await
}

fn bytes_of(run: &str, name: &str) -> Vec<u8> {
    format!("{run}/{name}").into_bytes()
}

// ---------------------------------------------------------------------------------------------
// Sealing.
// ---------------------------------------------------------------------------------------------

#[tokio::test(start_paused = true)] // spec: CORE-026
async fn seal_moves_files_and_writes_a_read_only_snapshot() {
    let ws = workspace();
    let m = ws.run(
        "r_1",
        &[("a.png", "candidate", None), ("b.png", "candidate", None)],
    );
    let store = ws.plain();
    let sealed = seal(&store, request("r_1", "1.0.0", &["a.png"], m.clone()))
        .await
        .expect("the seal");

    let a = sha256_bytes(&bytes_of("r_1", "a.png"));
    assert_eq!(sealed.dir.as_str(), format!("{ASSET}/v1.0.0"));
    assert_eq!(sealed.files, [("v1.0.0/a.png".to_string(), a.clone())]);
    assert_eq!(
        sealed.content_hash,
        version_content_hash(&[("a.png".to_string(), a.clone())])
    );
    assert_eq!(
        sealed.content_hash,
        version_content_hash_of(&ws.file(&format!("{ASSET}/v1.0.0")))
    );

    assert_eq!(
        ws.tree(&format!("{ASSET}/v1.0.0")),
        ["a.png", "manifest.snapshot.json"]
    );
    assert_eq!(
        ws.read(&format!("{ASSET}/v1.0.0/a.png")),
        bytes_of("r_1", "a.png")
    );
    assert_eq!(
        ws.read(&format!("{ASSET}/v1.0.0/manifest.snapshot.json")),
        m.to_text().into_bytes()
    );
    for name in ["a.png", "manifest.snapshot.json"] {
        assert!(
            ws.read_only(&format!("{ASSET}/v1.0.0/{name}")),
            "{name} is not read-only"
        );
    }
    // Moved, not copied; the run's other file stays.
    assert_eq!(ws.tree(&format!("{ASSET}/candidates/r_1")), ["b.png"]);
    assert!(ws.seal_folders().is_empty(), "{:?}", ws.seal_folders());
    // The sealed files are the core's own (the watcher never takes them for human edits).
    assert!(
        store
            .accepts_as_own(&p(&format!("{ASSET}/v1.0.0/a.png")), &a)
            .await
            .unwrap()
    );
    let snapshot = sha256_bytes(m.to_text().as_bytes());
    assert!(
        store
            .accepts_as_own(
                &p(&format!("{ASSET}/v1.0.0/manifest.snapshot.json")),
                &snapshot
            )
            .await
            .unwrap()
    );
    // Sealing records no version in the manifest (the Record stage does): until then the
    // version is an orphan, and nothing in it is lost.
    let orphans = store.orphans().await.unwrap();
    assert_eq!(
        orphans.iter().map(WsPath::as_str).collect::<Vec<_>>(),
        [format!("{ASSET}/v1.0.0").as_str()]
    );
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-026
async fn derived_from_files_are_copied_not_moved() {
    let ws = workspace();
    let m = ws.run(
        "r_1",
        &[
            ("c.png", "candidate", None),
            ("c_cut.png", "derived", Some("c.png")),
            ("c_big.png", "derived", Some("candidates/r_1/c_cut.png")),
            ("d.png", "candidate", None),
            ("d_fix.png", "repair", Some("d.png")),
        ],
    );
    let store = ws.plain();
    let sealed = seal(&store, request("r_1", "1.0.0", &["c.png"], m))
        .await
        .expect("the seal");

    // The chosen file and the files derived from it (directly or not) are sealed.
    assert_eq!(
        ws.tree(&format!("{ASSET}/v1.0.0")),
        ["c.png", "c_big.png", "c_cut.png", "manifest.snapshot.json"]
    );
    let names: Vec<&str> = sealed.files.iter().map(|(rel, _)| rel.as_str()).collect();
    assert_eq!(
        names,
        ["v1.0.0/c.png", "v1.0.0/c_big.png", "v1.0.0/c_cut.png"]
    );
    // Files other run files were derived from are copied; the rest are moved. A repair is
    // not a derived file, so `d.png` and its fix stay where they are.
    assert_eq!(
        ws.tree(&format!("{ASSET}/candidates/r_1")),
        ["c.png", "c_cut.png", "d.png", "d_fix.png"]
    );
    assert!(!ws.read_only(&format!("{ASSET}/candidates/r_1/c.png")));
    assert!(ws.read_only(&format!("{ASSET}/v1.0.0/c.png")));
    assert_eq!(
        ws.read(&format!("{ASSET}/v1.0.0/c.png")),
        ws.read(&format!("{ASSET}/candidates/r_1/c.png"))
    );
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-028
async fn source_moves_with_the_version_and_is_outside_the_content_hash() {
    let ws = workspace();
    let m = ws.run(
        "r_1",
        &[
            ("a.png", "candidate", None),
            ("source/a.psd", "", None),
            ("source/sub/notes.txt", "", None),
        ],
    );
    let store = ws.plain();
    let sealed = seal(&store, request("r_1", "1.0.0", &["a.png"], m))
        .await
        .expect("the seal");

    assert_eq!(
        ws.tree(&format!("{ASSET}/v1.0.0")),
        [
            "a.png",
            "manifest.snapshot.json",
            "source/a.psd",
            "source/sub/notes.txt"
        ]
    );
    assert!(
        ws.tree(&format!("{ASSET}/candidates/r_1")).is_empty(),
        "{:?}",
        ws.tree(&format!("{ASSET}/candidates/r_1"))
    );
    for name in ["source/a.psd", "source/sub/notes.txt"] {
        assert!(ws.read_only(&format!("{ASSET}/v1.0.0/{name}")), "{name}");
    }
    let a = sha256_bytes(&bytes_of("r_1", "a.png"));
    assert_eq!(
        sealed.content_hash,
        version_content_hash(&[("a.png".to_string(), a)]),
        "source/** is outside the content hash"
    );
    assert_eq!(
        sealed.content_hash,
        version_content_hash_of(&ws.file(&format!("{ASSET}/v1.0.0")))
    );
    let names: Vec<&str> = sealed.files.iter().map(|(rel, _)| rel.as_str()).collect();
    assert_eq!(
        names,
        [
            "v1.0.0/a.png",
            "v1.0.0/source/a.psd",
            "v1.0.0/source/sub/notes.txt"
        ]
    );
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-026
async fn seals_of_one_asset_are_serialised() {
    let ws = workspace();
    ws.run("r_1", &[("x.png", "candidate", None)]);
    ws.run("r_2", &[("y.png", "candidate", None)]);
    let m = ws.run("r_3", &[("z.png", "candidate", None)]);
    let store = ws.plain();

    // One lock per asset, whatever the spelling; another asset has its own.
    assert!(Arc::ptr_eq(
        &store.version_lock(PROJECT, ASSET_ID),
        &store.version_lock("SKETCHBOOK", "Crane")
    ));
    assert!(!Arc::ptr_eq(
        &store.version_lock(PROJECT, ASSET_ID),
        &store.version_lock(PROJECT, "kite")
    ));

    let log: Arc<Mutex<Vec<String>>> = Arc::default();
    let task = |run: &'static str, version: &'static str, file: &'static str| {
        let (store, log, m) = (store.clone(), log.clone(), m.clone());
        tokio::spawn(async move {
            let guard = store.version_lock(PROJECT, ASSET_ID).lock_owned().await;
            log.lock().unwrap().push(format!("start {version}"));
            tokio::task::yield_now().await;
            let sealed = store
                .seal(&guard, request(run, version, &[file], m), Writer::Other)
                .await;
            tokio::task::yield_now().await;
            log.lock().unwrap().push(format!("end {version}"));
            drop(guard);
            sealed
        })
    };
    let first = task("r_1", "1.1.0", "x.png");
    let second = task("r_2", "1.2.0", "y.png");
    first.await.unwrap().expect("1.1.0");
    second.await.unwrap().expect("1.2.0");
    let log = log.lock().unwrap().clone();
    assert!(
        log == ["start 1.1.0", "end 1.1.0", "start 1.2.0", "end 1.2.0"]
            || log == ["start 1.2.0", "end 1.2.0", "start 1.1.0", "end 1.1.0"],
        "the seals interleaved: {log:?}"
    );
    assert_eq!(
        ws.tree(&format!("{ASSET}/v1.1.0"))[0],
        "manifest.snapshot.json"
    );
    assert!(ws.exists(&format!("{ASSET}/v1.1.0/x.png")));
    assert!(ws.exists(&format!("{ASSET}/v1.2.0/y.png")));

    // A second 1.1.0 is refused before anything moves.
    let again = seal(&store, request("r_3", "1.1.0", &["z.png"], m)).await;
    assert_eq!(again, Err(StoreError::VersionExists("1.1.0".to_string())));
    assert_eq!(again.unwrap_err().to_error("t").code, "version.exists");
    assert_eq!(ws.tree(&format!("{ASSET}/candidates/r_3")), ["z.png"]);
    assert!(ws.seal_folders().is_empty(), "{:?}", ws.seal_folders());
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-026, ARCH-074
async fn held_file_during_seal_is_retried() {
    let ws = workspace();
    let m = ws.run("r_1", &[("a.png", "candidate", None)]);
    let held = ws.file(&format!("{ASSET}/candidates/r_1/a.png"));
    let holder = HandleHolder::hold(&held, Share::Read);
    let (attempts_tx, mut attempts) = tokio::sync::mpsc::unbounded_channel();
    let fp = FailPoints::none();
    fp.on(
        "store.replace",
        Box::new(move || {
            let _ = attempts_tx.send(());
            Ok(())
        }),
    );
    let store = ws.store(fp);
    let start = tokio::time::Instant::now();
    let mut sealing = {
        let store = store.clone();
        tokio::spawn(async move { seal(&store, request("r_1", "1.0.0", &["a.png"], m)).await })
    };
    let mut tries = 0;
    while start.elapsed() < Duration::from_secs(3) {
        tokio::select! {
            got = attempts.recv() => {
                got.expect("the seal keeps trying");
                tries += 1;
            }
            done = &mut sealing => panic!("the seal ended while the file was held: {done:?}"),
        }
    }
    assert!(tries >= 5, "{tries} attempts in 3 s");
    assert!(!ws.exists(&format!("{ASSET}/v1.0.0")));
    holder.release();
    let sealed = sealing.await.unwrap().expect("the seal after the release");
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(sealed.files.len(), 1);
    assert!(ws.read_only(&format!("{ASSET}/v1.0.0/a.png")));
    ws.shutdown().await;
}

/// Plan 2b carry (final review 102): the seal's look for links and cloud-only files in
/// `source/` opens each file there inside the store's `fs_retry`. A `source/` file held without
/// sharing past the budget ends the seal with `store.busy` before anything moves; one released
/// within it is retried, and the seal goes on.
#[tokio::test(start_paused = true)] // spec: CORE-026, CORE-028, ARCH-074
async fn unsafe_entry_opens_source_files_inside_fs_retry() {
    let ws = workspace();
    let m = ws.run(
        "r_1",
        &[("a.png", "candidate", None), ("source/a.psd", "", None)],
    );
    let run = format!("{ASSET}/candidates/r_1");
    let held = ws.file(&format!("{run}/source/a.psd"));
    let before = ws.tree(&run);
    let store = ws.plain();

    // Held past the budget: `store.busy`, and nothing has moved.
    let holder = HandleHolder::hold(&held, Share::None);
    let start = tokio::time::Instant::now();
    let busy = seal(&store, request("r_1", "1.0.0", &["a.png"], m.clone())).await;
    assert!(matches!(&busy, Err(StoreError::Busy(_))), "{busy:?}");
    assert!(
        start.elapsed() >= Duration::from_secs(5),
        "store.busy after {:?}, without retrying",
        start.elapsed()
    );
    assert_eq!(ws.tree(&run), before);
    assert!(!ws.exists(&format!("{ASSET}/v1.0.0")));
    assert!(ws.seal_folders().is_empty(), "{:?}", ws.seal_folders());

    // Released within the budget: the seal goes on.
    let start = tokio::time::Instant::now();
    let mut sealing = {
        let store = store.clone();
        tokio::spawn(async move { seal(&store, request("r_1", "1.0.0", &["a.png"], m)).await })
    };
    tokio::select! {
        done = &mut sealing => panic!("the seal ended while a source file was held: {done:?}"),
        () = tokio::time::sleep(Duration::from_secs(3)) => {}
    }
    assert!(!ws.exists(&format!("{ASSET}/v1.0.0")));
    holder.release();
    let sealed = sealing.await.unwrap().expect("the seal after the release");
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(
        ws.tree(&format!("{ASSET}/v1.0.0")),
        ["a.png", "manifest.snapshot.json", "source/a.psd"]
    );
    assert_eq!(sealed.files.len(), 2);
    ws.shutdown().await;
}

/// Final review A (Task 21 L-2): a `source/` file held with read sharing lets the seal's look
/// open it, but its folder's move is refused with error 5 past the budget: `store.busy`, as a
/// held file is, and the run's tree is as it was.
#[tokio::test(start_paused = true)] // spec: CORE-026, CORE-028, ARCH-074
async fn a_held_source_folder_makes_the_seal_busy() {
    let ws = workspace();
    let m = ws.run(
        "r_1",
        &[("a.png", "candidate", None), ("source/a.psd", "", None)],
    );
    let run = format!("{ASSET}/candidates/r_1");
    let before = ws.tree(&run);
    let store = ws.plain();
    let holder = HandleHolder::hold(&ws.file(&format!("{run}/source/a.psd")), Share::Read);
    let busy = seal(&store, request("r_1", "1.0.0", &["a.png"], m)).await;
    assert!(matches!(&busy, Err(StoreError::Busy(_))), "{busy:?}");
    holder.release();
    assert_eq!(ws.tree(&run), before);
    assert!(!ws.exists(&format!("{ASSET}/v1.0.0")));
    assert!(ws.seal_folders().is_empty(), "{:?}", ws.seal_folders());
    ws.shutdown().await;
}

/// Plan 2b carry (final review 148): a chosen file whose run record has no `sha256` (a pre-2b
/// run) and no `expected` entry is hashed before the seal moves anything, from the hash the
/// seal's plan takes. It is checked in the sealing folder like any other, so an outside save
/// after that hash is never sealed, and the snapshot records the hash in the run's file record.
/// A record that has a hash keeps it, and a file that isn't chosen gets none.
#[tokio::test(start_paused = true)] // spec: CORE-026, ARCH-079
async fn chosen_names_without_a_recorded_sha256_are_hashed_before_seal() {
    let ws = workspace();
    let mut m = ws.run(
        "r_1",
        &[
            ("a.png", "candidate", None),
            ("b.png", "candidate", None),
            ("c.png", "candidate", None),
        ],
    );
    // A pre-2b run: only `c.png` has a recorded hash.
    for run in m.runs_mut() {
        for file in run["files"].as_array_mut().unwrap() {
            if file["path"] != "candidates/r_1/c.png" {
                file.as_object_mut().unwrap().shift_remove("sha256");
            }
        }
    }
    write_file(&ws.file(MANIFEST), m.to_text().as_bytes());
    let a = format!("{ASSET}/candidates/r_1/a.png");

    // An outside save lands after the plan's hash, just before the file moves.
    let fp = FailPoints::none();
    let (file, saved) = (ws.file(&a), Arc::new(AtomicUsize::new(0)));
    let once = saved.clone();
    fp.on(
        "store.replace",
        Box::new(move || {
            if once.fetch_add(1, Ordering::SeqCst) == 0 {
                write_file(&file, b"saved outside");
            }
            Ok(())
        }),
    );
    let refused = seal(
        &ws.store(fp),
        request("r_1", "1.0.0", &["a.png", "c.png"], m.clone()),
    )
    .await;
    assert!(
        matches!(&refused, Err(StoreError::Changed { path, .. }) if path.as_str() == a),
        "{refused:?}"
    );
    assert!(saved.load(Ordering::SeqCst) >= 1);
    assert!(!ws.exists(&format!("{ASSET}/v1.0.0")));
    assert_eq!(ws.read(&a), b"saved outside");
    assert!(ws.seal_folders().is_empty(), "{:?}", ws.seal_folders());

    // Sealed: the snapshot records the hash of each chosen file.
    let sealed = seal(&ws.plain(), request("r_1", "1.0.0", &["a.png", "c.png"], m))
        .await
        .expect("the seal");
    let a_sha = sha256_bytes(b"saved outside");
    let c_sha = sha256_bytes(&bytes_of("r_1", "c.png"));
    assert_eq!(
        sealed.files,
        [
            ("v1.0.0/a.png".to_string(), a_sha.clone()),
            ("v1.0.0/c.png".to_string(), c_sha.clone())
        ]
    );
    let text = ws.read(&format!("{ASSET}/v1.0.0/manifest.snapshot.json"));
    let (snapshot, _) = Manifest::parse(std::str::from_utf8(&text).unwrap()).unwrap();
    let view = snapshot.view();
    let run = view
        .candidate_runs
        .iter()
        .find(|r| r.run_id == "r_1")
        .unwrap();
    let recorded = |name: &str| {
        run.files
            .iter()
            .find(|f| f.path == format!("candidates/r_1/{name}"))
            .unwrap()
            .sha256
            .clone()
    };
    assert_eq!(recorded("a.png"), Some(a_sha));
    assert_eq!(recorded("c.png"), Some(c_sha));
    assert_eq!(recorded("b.png"), None, "b.png isn't chosen");
    ws.shutdown().await;
}

/// Where each name of `names` is now: the number of copies in the run folder and in any
/// sealing folder.
fn copies(ws: &Ws, run: &str, names: &[&str]) -> HashMap<String, usize> {
    let mut found: HashMap<String, usize> = names.iter().map(|n| ((*n).to_string(), 0)).collect();
    let mut folders = vec![format!("{ASSET}/candidates/{run}")];
    folders.extend(ws.seal_folders());
    for folder in folders {
        for name in ws.tree(&folder) {
            if let Some(n) = found.get_mut(&name) {
                *n += 1;
            }
        }
    }
    found
}

#[tokio::test(start_paused = true)] // spec: CORE-026, QA-066
async fn failed_seal_leaves_no_half_version() {
    let names = ["a.png", "b.png", "c.png", "a_cut.png"];
    // The seal makes these file calls at `store.replace`: a.png copied, a_cut.png moved,
    // b.png moved, then the folder moved into place. Fail each in turn.
    for fail_at in 1..=4 {
        let ws = workspace();
        let m = ws.run(
            "r_1",
            &[
                ("a.png", "candidate", None),
                ("a_cut.png", "derived", Some("a.png")),
                ("b.png", "candidate", None),
                ("c.png", "candidate", None),
            ],
        );
        let calls = Arc::new(AtomicUsize::new(0));
        let fp = FailPoints::none();
        let seen = calls.clone();
        fp.on(
            "store.replace",
            Box::new(move || {
                if seen.fetch_add(1, Ordering::SeqCst) + 1 == fail_at {
                    Err(io::Error::other("fail point store.replace: io"))
                } else {
                    Ok(())
                }
            }),
        );
        let store = ws.store(fp);
        let result = seal(&store, request("r_1", "1.0.0", &["a.png", "b.png"], m)).await;
        assert!(
            matches!(result, Err(StoreError::Io { .. })),
            "call {fail_at}: {result:?}"
        );
        assert_eq!(calls.load(Ordering::SeqCst), fail_at, "call {fail_at}");
        assert!(
            !ws.exists(&format!("{ASSET}/v1.0.0")),
            "call {fail_at}: a half version exists"
        );
        let found = copies(&ws, "r_1", &names);
        for name in names {
            assert_eq!(found[name], 1, "call {fail_at}: {name} is in {found:?}");
            assert!(
                !ws.read_only(&format!("{ASSET}/candidates/r_1/{name}")),
                "call {fail_at}: {name} came back read-only"
            );
        }
        assert!(
            ws.seal_folders().is_empty(),
            "call {fail_at}: {:?}",
            ws.seal_folders()
        );
        // A later seal of the same version works.
        let m = ws.manifest().unwrap();
        seal(&ws.plain(), request("r_1", "1.0.0", &["a.png", "b.png"], m))
            .await
            .unwrap_or_else(|e| panic!("call {fail_at}: the retry: {e}"));
    }
}

/// A failed seal whose undo can't take everything back says so in its error, naming the
/// `seal-*` folder that stays as an orphan; the error keeps the failure's own code.
#[tokio::test(start_paused = true)] // spec: CORE-026, CORE-038
async fn a_failed_seal_that_leaves_its_folder_names_it() {
    let ws = workspace();
    let m = ws.run(
        "r_1",
        &[("a.png", "candidate", None), ("b.png", "candidate", None)],
    );
    let fp = FailPoints::none();
    let calls = Arc::new(AtomicUsize::new(0));
    let (seen, staging) = (calls.clone(), ws.file(".lilith/staging"));
    // The third call moves the sealing folder into place: before failing it, someone drops a
    // file into that folder, so the undo can't remove it.
    fp.on(
        "store.replace",
        Box::new(move || {
            if seen.fetch_add(1, Ordering::SeqCst) + 1 < 3 {
                return Ok(());
            }
            let folder = std::fs::read_dir(&staging)?
                .map(|e| e.unwrap().path())
                .find(|p| {
                    p.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with("seal-")
                })
                .expect("the sealing folder");
            write_file(&folder.join("dropped.txt"), b"someone else's file");
            Err(io::Error::other("fail point store.replace: io"))
        }),
    );
    let result = seal(
        &ws.store(fp),
        request("r_1", "1.0.0", &["a.png", "b.png"], m),
    )
    .await;
    let Err(e @ StoreError::LeftOrphan { folder, .. }) = &result else {
        panic!("expected the folder left as an orphan, got {result:?}");
    };
    assert_eq!(ws.seal_folders(), [folder.as_str()]);
    let body = e.to_error("t");
    assert_eq!(body.code, "store.io", "{body:?}");
    assert!(
        body.message.contains(folder.as_str()) && body.message.contains("orphan"),
        "{body:?}"
    );
    assert_eq!(body.data.as_ref().unwrap()["orphan"], folder.as_str());
    for name in ["a.png", "b.png"] {
        assert!(
            ws.exists(&format!("{ASSET}/candidates/r_1/{name}")),
            "{name}"
        );
    }
}

#[tokio::test(start_paused = true)] // spec: CORE-041
async fn seal_reports_post_move_identities() {
    let ws = workspace();
    let m = ws.run(
        "r_1",
        &[
            ("a.png", "candidate", None),
            ("a_cut.png", "derived", Some("a.png")),
            ("source/a.psd", "", None),
        ],
    );
    let store = ws.plain();
    let sealed = seal(&store, request("r_1", "1.0.0", &["a.png"], m))
        .await
        .expect("the seal");
    let mut paths: Vec<&str> = sealed.identities.iter().map(|(p, _)| p.as_str()).collect();
    paths.sort_unstable();
    let want: Vec<String> = [
        "a.png",
        "a_cut.png",
        "manifest.snapshot.json",
        "source/a.psd",
    ]
    .iter()
    .map(|n| format!("{ASSET}/v1.0.0/{n}"))
    .collect();
    assert_eq!(paths, want);
    for (path, identity) in &sealed.identities {
        let fresh = SystemProbe.identity(&ws.file(path.as_str())).unwrap();
        assert_eq!(*identity, fresh, "{path}");
        assert_ne!(identity.attributes & FILE_ATTRIBUTE_READONLY, 0, "{path}");
    }
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-026
async fn writes_into_sealed_folders_are_refused() {
    let ws = workspace();
    let m = ws.run("r_1", &[("a.png", "candidate", None)]);
    let store = ws.plain();
    seal(&store, request("r_1", "1.0.0", &["a.png"], m))
        .await
        .expect("the seal");
    let sealed = format!("{ASSET}/v1.0.0/a.png");
    let before = ws.read(&sealed);
    for (rel, expect) in [
        (sealed.clone(), Expect::Generated),
        (format!("{ASSET}/V1.0.0/a.png"), Expect::Generated),
        (format!("{ASSET}/v1.0.0/new.txt"), Expect::New),
        (format!("{ASSET}/v1.0.0/sub/new.txt"), Expect::New),
    ] {
        let result = store
            .write(&p(&rel), b"over".to_vec(), expect, Writer::Other)
            .await;
        let Err(e) = result else {
            panic!("{rel} was written");
        };
        assert_eq!(e.to_error("t").code, "store.path_invalid", "{rel}: {e}");
    }
    let edit = store
        .edit_text(
            &p(&format!("{ASSET}/v1.0.0/notes.txt")),
            &|t| Ok(format!("{t}x")),
            Writer::Other,
        )
        .await;
    assert!(
        matches!(edit, Err(StoreError::PathInvalid { .. })),
        "{edit:?}"
    );
    assert_eq!(ws.read(&sealed), before);
    assert_eq!(
        ws.tree(&format!("{ASSET}/v1.0.0")),
        ["a.png", "manifest.snapshot.json"]
    );
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-035
async fn locked_paths_are_refused_with_store_locked() {
    let ws = workspace();
    let mut m = Manifest::new(
        PROJECT,
        ASSET_ID,
        "image",
        "00000000-0000-4000-8000-0000000000aa",
    );
    m.set("locks", json!(["prompts/crane.txt", "work/held"]));
    write_file(&ws.file(MANIFEST), m.to_text().as_bytes());
    write_file(&ws.file(&format!("{ASSET}/prompts/crane.txt")), b"a crane");
    let store = ws.plain();

    for rel in [
        format!("{ASSET}/prompts/crane.txt"),
        format!("{ASSET}/Prompts/CRANE.txt"),
        format!("{ASSET}/work/held/a.txt"),
        format!("{ASSET}/work/held"),
    ] {
        let result = store
            .write(&p(&rel), b"over".to_vec(), Expect::Generated, Writer::Other)
            .await;
        let Err(e) = result else {
            panic!("{rel} was written");
        };
        assert!(
            matches!(&e, StoreError::Locked(path) if path.as_str() == rel),
            "{rel}: {e:?}"
        );
        assert_eq!(e.to_error("t").code, "store.locked", "{rel}");
    }
    let edit = store
        .edit_text(
            &p(&format!("{ASSET}/prompts/crane.txt")),
            &|t| Ok(format!("{t}!")),
            Writer::Other,
        )
        .await;
    assert!(matches!(edit, Err(StoreError::Locked(_))), "{edit:?}");
    assert_eq!(ws.read(&format!("{ASSET}/prompts/crane.txt")), b"a crane");

    // Paths that aren't locked are written: a sibling, a name that only starts like a lock,
    // and the same path in another asset.
    for rel in [
        format!("{ASSET}/prompts/other.txt"),
        format!("{ASSET}/work/held2/a.txt"),
        "projects/sketchbook/assets/kite/prompts/crane.txt".to_string(),
    ] {
        store
            .write(&p(&rel), b"fine".to_vec(), Expect::New, Writer::Other)
            .await
            .unwrap_or_else(|e| panic!("{rel}: {e}"));
    }
    // The manifest itself stays editable.
    store
        .edit_manifest(
            &p(MANIFEST),
            &|m| {
                m.set("notes", Value::from("edited"));
                Ok(())
            },
            Writer::Other,
        )
        .await
        .expect("the manifest edit");
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-033
async fn legacy_folder_is_listed_as_legacy() {
    let env = TestEnv::with_label("Ünïcödé space");
    let root = env.copy_fixture_workspace("legacy");
    let ws = Ws::at(env, root);
    let lamp = "projects/sketchbook/assets/prop_signal_lamp";
    let before = ws.tree(&format!("{lamp}/v1.0.0"));
    let store = ws.plain();

    let versions = store.versions(PROJECT, "prop_signal_lamp").await.unwrap();
    assert_eq!(versions.len(), 1, "{versions:?}");
    let legacy = &versions[0];
    assert_eq!(legacy.version, v("1.0.0"));
    assert!(legacy.legacy, "{legacy:?}");
    assert_eq!(legacy.dir.as_str(), format!("{lamp}/v1.0.0"));
    assert_eq!(
        legacy.content_hash,
        Some(version_content_hash_of(&ws.file(&format!("{lamp}/v1.0.0"))))
    );
    // Read as it is: nothing moved, nothing made read-only.
    assert_eq!(ws.tree(&format!("{lamp}/v1.0.0")), before);
    for name in &before {
        assert!(!ws.read_only(&format!("{lamp}/v1.0.0/{name}")), "{name}");
    }

    // A sealed version with its snapshot and run is not legacy.
    let crane = store.versions(PROJECT, "chr_paper_crane").await.unwrap();
    assert_eq!(crane.len(), 1, "{crane:?}");
    assert!(!crane[0].legacy, "{crane:?}");
    assert_eq!(crane[0].version, v("1.0.0"));
    assert!(
        store
            .versions(PROJECT, "no_such_asset")
            .await
            .unwrap()
            .is_empty()
    );
    assert!(ws.env.root().exists());
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-026
async fn seal_refuses_a_guard_that_isnt_the_assets_version_lock() {
    let ws = workspace();
    let m = ws.run("r_1", &[("a.png", "candidate", None)]);
    let store = ws.plain();
    let other_asset = store.version_lock(PROJECT, "kite").lock_owned().await;
    let stray = Arc::new(tokio::sync::Mutex::new(())).lock_owned().await;
    for guard in [&other_asset, &stray] {
        let refused = store
            .seal(
                guard,
                request("r_1", "1.0.0", &["a.png"], m.clone()),
                Writer::Other,
            )
            .await;
        let Err(StoreError::Io { why, .. }) = &refused else {
            panic!("a seal under another lock ran: {refused:?}");
        };
        assert!(why.contains("version lock"), "{why}");
    }
    assert!(!ws.exists(&format!("{ASSET}/v1.0.0")));
    assert_eq!(ws.tree(&format!("{ASSET}/candidates/r_1")), ["a.png"]);
    assert!(ws.seal_folders().is_empty(), "{:?}", ws.seal_folders());
    // The asset's own lock, spelled another way, is the same lock.
    let own = store.version_lock("Sketchbook", "CRANE").lock_owned().await;
    store
        .seal(&own, request("r_1", "1.0.0", &["a.png"], m), Writer::Other)
        .await
        .expect("the seal under the asset's lock");
    ws.shutdown().await;
}

/// The real probe, except that it reports the files named `link_name` as symbolic links and
/// those named `cloud_name` as cloud-only placeholders, which it refuses to open.
#[derive(Debug)]
struct FakeEntries {
    link_name: &'static str,
    cloud_name: &'static str,
}

impl FakeEntries {
    fn named(&self, path: &Path) -> (bool, bool) {
        let name = path.file_name().unwrap().to_string_lossy();
        (name == self.link_name, name == self.cloud_name)
    }
}

impl Probe for FakeEntries {
    fn identity(&self, path: &Path) -> io::Result<lil_platform::fs::FileIdentity> {
        let mut id = SystemProbe.identity(path)?;
        let (link, cloud) = self.named(path);
        if link {
            id.attributes |= 0x400; // FILE_ATTRIBUTE_REPARSE_POINT
        }
        if cloud {
            id.attributes |= lil_platform::fs::PLACEHOLDER_ATTRIBUTES;
        }
        Ok(id)
    }

    fn volume_info(&self, path: &Path) -> io::Result<lil_platform::fs::VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> io::Result<std::fs::File> {
        assert!(
            !self.named(path).1,
            "a placeholder was opened: {}",
            path.display()
        );
        SystemProbe.open_read(path)
    }

    fn reparse_tag(&self, path: &Path) -> io::Result<Option<u32>> {
        if self.named(path).0 {
            return Ok(Some(0xA000_000C)); // IO_REPARSE_TAG_SYMLINK
        }
        SystemProbe.reparse_tag(path)
    }
}

#[tokio::test(start_paused = true)] // spec: CORE-026, CORE-028
async fn links_and_placeholders_inside_source_are_refused() {
    for (link_name, cloud_name, want) in [
        ("inner.psd", "", "store.path_invalid"),
        ("", "inner.psd", "store.hash_conflict"),
    ] {
        let ws = workspace();
        let m = ws.run(
            "r_1",
            &[
                ("a.png", "candidate", None),
                ("source/top.txt", "", None),
                ("source/sub/inner.psd", "", None),
            ],
        );
        let store = Arc::new(
            Store::new(
                ws.root.clone(),
                ws.state.clone(),
                FailPoints::none(),
                ws.clock.clone(),
                Arc::new(SeqIds::new()),
                Arc::new(FakeEntries {
                    link_name,
                    cloud_name,
                }),
            )
            .with_machine("testmachine"),
        );
        let refused = seal(&store, request("r_1", "1.0.0", &["a.png"], m)).await;
        let Err(e) = refused else {
            panic!("{want}: the seal went ahead");
        };
        assert_eq!(e.to_error("t").code, want, "{e}");
        assert!(
            e.to_string()
                .contains(&format!("{ASSET}/candidates/r_1/source/sub/inner.psd")),
            "{e}"
        );
        // Refused before anything moved.
        assert!(!ws.exists(&format!("{ASSET}/v1.0.0")));
        assert_eq!(
            ws.tree(&format!("{ASSET}/candidates/r_1")),
            ["a.png", "source/sub/inner.psd", "source/top.txt"]
        );
        assert!(ws.seal_folders().is_empty(), "{:?}", ws.seal_folders());
    }
}

#[tokio::test(start_paused = true)] // spec: CORE-026, CORE-038, QA-066
async fn crash_after_seal_leaves_the_version_as_an_orphan() {
    let ws = workspace();
    let m = ws.run("r_1", &[("a.png", "candidate", None)]);
    let fp = Arc::new(FailPoints::parse("store.after_seal=io").unwrap());
    let store = ws.store(fp);
    let result = seal(&store, request("r_1", "1.0.0", &["a.png"], m)).await;
    assert!(matches!(result, Err(StoreError::Io { .. })), "{result:?}");

    // The version stays whole, sealed and read-only; nothing went back to the run.
    assert_eq!(
        ws.tree(&format!("{ASSET}/v1.0.0")),
        ["a.png", "manifest.snapshot.json"]
    );
    for name in ["a.png", "manifest.snapshot.json"] {
        assert!(ws.read_only(&format!("{ASSET}/v1.0.0/{name}")), "{name}");
    }
    assert!(ws.tree(&format!("{ASSET}/candidates/r_1")).is_empty());
    assert!(ws.seal_folders().is_empty(), "{:?}", ws.seal_folders());
    // No manifest records it: it is an orphan, listed and kept.
    let orphans = store.orphans().await.unwrap();
    assert_eq!(
        orphans.iter().map(WsPath::as_str).collect::<Vec<_>>(),
        [format!("{ASSET}/v1.0.0").as_str()]
    );
    assert!(ws.exists(&format!("{ASSET}/v1.0.0/a.png")));
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: ARCH-083, CORE-026
async fn seal_waits_at_the_git_gate_before_its_final_move() {
    let ws = workspace();
    let m = ws.run("r_1", &[("a.png", "candidate", None)]);
    let store = ws.plain();
    write_file(&ws.file(".git/index.lock"), b"");
    let sealing = {
        let store = store.clone();
        tokio::spawn(async move { seal(&store, request("r_1", "1.0.0", &["a.png"], m)).await })
    };
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert!(!sealing.is_finished(), "the seal waits while git works");
    assert!(
        !ws.exists(&format!("{ASSET}/v1.0.0")),
        "no version folder appears in the middle of a checkout"
    );
    // Git still works after 60 s: `store.git_busy`, and the seal is undone.
    let result = sealing.await.unwrap();
    assert!(matches!(result, Err(StoreError::GitBusy)), "{result:?}");
    assert!(!ws.exists(&format!("{ASSET}/v1.0.0")));
    assert_eq!(
        ws.read(&format!("{ASSET}/candidates/r_1/a.png")),
        bytes_of("r_1", "a.png")
    );
    assert!(!ws.read_only(&format!("{ASSET}/candidates/r_1/a.png")));
    assert!(ws.seal_folders().is_empty(), "{:?}", ws.seal_folders());
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-026, ARCH-079
async fn a_derived_file_edited_outside_is_never_sealed() {
    // Before anything moves.
    let ws = workspace();
    let m = ws.run(
        "r_1",
        &[
            ("a.png", "candidate", None),
            ("a_cut.png", "derived", Some("a.png")),
        ],
    );
    let cut = format!("{ASSET}/candidates/r_1/a_cut.png");
    write_file(&ws.file(&cut), b"cut again outside the suite");
    let result = seal(&ws.plain(), request("r_1", "1.0.0", &["a.png"], m)).await;
    let Err(StoreError::Changed {
        path,
        expected,
        found,
    }) = result
    else {
        panic!("{result:?}");
    };
    assert_eq!(path.as_str(), cut);
    assert_eq!(expected, sha256_bytes(&bytes_of("r_1", "a_cut.png")));
    assert_eq!(found, sha256_bytes(b"cut again outside the suite"));
    assert!(!ws.exists(&format!("{ASSET}/v1.0.0")));
    assert_eq!(
        ws.tree(&format!("{ASSET}/candidates/r_1")),
        ["a.png", "a_cut.png"]
    );

    // During the seal: the derived file is saved just before its move into the sealing
    // folder (the second `store.replace`; the first copies a.png), so the check there finds
    // it and the seal is undone.
    ws.shutdown().await;
    let ws = workspace();
    let m = ws.run(
        "r_1",
        &[
            ("a.png", "candidate", None),
            ("a_cut.png", "derived", Some("a.png")),
        ],
    );
    let fp = FailPoints::none();
    let calls = Arc::new(AtomicUsize::new(0));
    let (seen, target) = (calls.clone(), ws.file(&cut));
    fp.on(
        "store.replace",
        Box::new(move || {
            if seen.fetch_add(1, Ordering::SeqCst) == 1 {
                write_file(&target, b"saved outside mid-seal");
            }
            Ok(())
        }),
    );
    let result = seal(&ws.store(fp), request("r_1", "1.0.0", &["a.png"], m)).await;
    assert!(
        matches!(&result, Err(StoreError::Changed { path, .. }) if path.as_str() == cut),
        "{result:?}"
    );
    assert!(calls.load(Ordering::SeqCst) >= 2);
    assert!(!ws.exists(&format!("{ASSET}/v1.0.0")));
    assert_eq!(ws.read(&cut), b"saved outside mid-seal");
    assert!(!ws.read_only(&cut));
    assert!(ws.seal_folders().is_empty(), "{:?}", ws.seal_folders());
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-047, CORE-026 (ruling Q32)
async fn version_content_hashes_come_from_the_manifest() {
    let ws = workspace();
    let m = ws.run("r_1", &[("a.png", "candidate", None)]);
    let store = ws.plain();
    let sealed = seal(&store, request("r_1", "1.0.0", &["a.png"], m))
        .await
        .expect("the seal");
    // Record the version as the Record stage would.
    let a = sha256_bytes(&bytes_of("r_1", "a.png"));
    let mut m = ws.manifest().unwrap();
    m.set("approved_version", json!("1.0.0"));
    m.set("hashes", json!({"v1.0.0/a.png": format!("sha256:{a}")}));
    write_file(&ws.file(MANIFEST), m.to_text().as_bytes());
    // An OS metadata file and a file dropped in by hand change nothing.
    write_file(&ws.file(&format!("{ASSET}/v1.0.0/Thumbs.db")), b"thumbs");
    write_file(
        &ws.file(&format!("{ASSET}/v1.0.0/extra.png")),
        b"dropped in",
    );
    let versions = store.versions(PROJECT, ASSET_ID).await.unwrap();
    assert_eq!(versions.len(), 1, "{versions:?}");
    assert_eq!(versions[0].content_hash, Some(sealed.content_hash.clone()));
    assert!(!versions[0].cloud_only);
    assert!(!versions[0].legacy);
    ws.shutdown().await;
}

// ---------------------------------------------------------------------------------------------
// Ruling Q34: adoption of an unrecorded seal is exact and never follows a link.
// ---------------------------------------------------------------------------------------------

/// `m` as the sign-off of `run` as `version` with `files` chosen leaves it: the snapshot a
/// real sign-off seals.
fn signed(mut m: Manifest, run: &str, version: &str, files: &[&str]) -> Manifest {
    for r in m.runs_mut() {
        if r.get("run_id").and_then(Value::as_str) == Some(run) {
            r.insert("status".into(), json!("selected"));
            r.insert("selected".into(), json!(files));
            r.insert(
                "signed_off".into(),
                json!({"by": "user", "date": "2027-01-15", "version": version}),
            );
        }
    }
    m
}

/// Seals `files` of `r_1` as v1.0.0 with a signed-off snapshot and leaves it unrecorded, as
/// a sign-off whose Record stage failed would; returns the request to retry with.
async fn unrecorded_seal(
    ws: &Ws,
    run: &[(&str, &str, Option<&str>)],
    files: &[&str],
) -> SealRequest {
    let m = ws.run("r_1", run);
    let req = request("r_1", "1.0.0", files, signed(m, "r_1", "1.0.0", files));
    seal(&ws.plain(), req.clone())
        .await
        .expect("the first seal");
    req
}

/// Moves a file or folder as an outside program would.
#[allow(clippy::disallowed_methods)]
fn move_outside(from: &Path, to: &Path) {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::rename(from, to).unwrap();
}

/// Clears the read-only bit as an outside program would.
#[allow(clippy::disallowed_methods)]
fn clear_read_only(path: &Path) {
    lil_platform::fs::set_readonly(path, false).unwrap();
}

/// A junction at `link` to the folder `target` (no privilege needed).
#[allow(clippy::disallowed_methods)]
fn junction(link: &Path, target: &Path) {
    lil_platform::fs::create_junction(link, target)
        .unwrap_or_else(|e| panic!("cannot create a junction at {}: {e}", link.display()));
}

#[tokio::test(start_paused = true)] // spec: CORE-026 (ruling Q34)
async fn a_linked_version_folder_is_never_adopted_or_followed() {
    let ws = workspace();
    let req = unrecorded_seal(&ws, &[("a.png", "candidate", None)], &["a.png"]).await;
    // The sealed folder now lives outside the workspace, and `v1.0.0` is a junction to it.
    let outside = ws.env.root().join("outside-v1");
    move_outside(&ws.file(&format!("{ASSET}/v1.0.0")), &outside);
    junction(&ws.file(&format!("{ASSET}/v1.0.0")), &outside);
    let before = {
        let mut out = Vec::new();
        walk(&outside, "", &mut out);
        out.sort();
        out
    };
    let result = seal(&ws.plain(), req).await;
    assert!(
        matches!(result, Err(StoreError::VersionExists(ref v)) if v == "1.0.0"),
        "{result:?}"
    );
    let mut after = Vec::new();
    walk(&outside, "", &mut after);
    after.sort();
    assert_eq!(after, before);
    assert_eq!(
        lil_platform::fs::reparse_tag(&ws.file(&format!("{ASSET}/v1.0.0"))).unwrap(),
        Some(lil_platform::fs::IO_REPARSE_TAG_MOUNT_POINT),
        "the junction is still there"
    );
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-026 (ruling Q34)
async fn a_file_named_like_the_version_folder_is_version_exists() {
    let ws = workspace();
    let m = ws.run("r_1", &[("a.png", "candidate", None)]);
    write_file(
        &ws.file(&format!("{ASSET}/v1.0.0")),
        b"a file, not a folder",
    );
    let req = request(
        "r_1",
        "1.0.0",
        &["a.png"],
        signed(m, "r_1", "1.0.0", &["a.png"]),
    );
    let result = seal(&ws.plain(), req).await;
    assert!(
        matches!(result, Err(StoreError::VersionExists(ref v)) if v == "1.0.0"),
        "{result:?}"
    );
    assert_eq!(ws.read(&format!("{ASSET}/v1.0.0")), b"a file, not a folder");
    assert_eq!(
        ws.read(&format!("{ASSET}/candidates/r_1/a.png")),
        bytes_of("r_1", "a.png")
    );
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-026 (ruling Q34)
async fn a_version_without_a_derived_file_still_in_the_run_is_not_adopted() {
    let ws = workspace();
    let req = unrecorded_seal(
        &ws,
        &[
            ("a.png", "candidate", None),
            ("a_cut.png", "derived", Some("a.png")),
        ],
        &["a.png"],
    )
    .await;
    // The derived file went back to the run: the folder isn't what the seal made.
    move_outside(
        &ws.file(&format!("{ASSET}/v1.0.0/a_cut.png")),
        &ws.file(&format!("{ASSET}/candidates/r_1/a_cut.png")),
    );
    let result = seal(&ws.plain(), req).await;
    assert!(
        matches!(result, Err(StoreError::VersionExists(_))),
        "{result:?}"
    );
    assert_eq!(
        ws.tree(&format!("{ASSET}/v1.0.0")),
        ["a.png", "manifest.snapshot.json"]
    );
    assert!(ws.exists(&format!("{ASSET}/candidates/r_1/a_cut.png")));
    ws.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-026 (ruling Q34)
async fn adoption_makes_writable_sealed_files_read_only_again() {
    let ws = workspace();
    let req = unrecorded_seal(&ws, &[("a.png", "candidate", None)], &["a.png"]).await;
    let a = format!("{ASSET}/v1.0.0/a.png");
    clear_read_only(&ws.file(&a));
    assert!(!ws.read_only(&a));
    let sealed = seal(&ws.plain(), req).await.expect("the retry adopts");
    assert!(sealed.adopted);
    for name in ["a.png", "manifest.snapshot.json"] {
        assert!(
            ws.read_only(&format!("{ASSET}/v1.0.0/{name}")),
            "{name} is writable after adoption"
        );
    }
    assert_eq!(ws.read(&a), bytes_of("r_1", "a.png"));
    assert_eq!(sealed.signed_off_date.as_deref(), Some("2027-01-15"));
    ws.shutdown().await;
}

/// Task 21 fix 1 (M-2): adoption opens the unrecorded seal's files inside `fs_retry` too. A
/// sealed file held with no sharing past the retry budget ends the retry in `store.busy`, and
/// after the release the retry adopts the seal.
#[tokio::test(start_paused = true)] // spec: CORE-026, ARCH-079 (ruling Q34)
async fn adoption_opens_sealed_files_inside_fs_retry() {
    let ws = workspace();
    let req = unrecorded_seal(&ws, &[("a.png", "candidate", None)], &["a.png"]).await;
    let held = ws.file(&format!("{ASSET}/v1.0.0/a.png"));
    let store = ws.plain();

    let holder = HandleHolder::hold(&held, Share::None);
    let start = tokio::time::Instant::now();
    let busy = seal(&store, req.clone()).await;
    assert!(matches!(&busy, Err(StoreError::Busy(_))), "{busy:?}");
    assert!(
        start.elapsed() >= Duration::from_secs(5),
        "store.busy after {:?}, without retrying",
        start.elapsed()
    );
    holder.release();

    let sealed = seal(&store, req)
        .await
        .expect("the retry after the release adopts");
    assert!(sealed.adopted);
    assert_eq!(
        ws.read(&format!("{ASSET}/v1.0.0/a.png")),
        bytes_of("r_1", "a.png")
    );
    ws.shutdown().await;
}

/// The real probe, except that `identity` of the path `fail_at` is access denied (error 5).
#[derive(Debug)]
struct FailingAt {
    fail_at: PathBuf,
}

impl Probe for FailingAt {
    fn identity(&self, path: &Path) -> io::Result<lil_platform::fs::FileIdentity> {
        if path == self.fail_at {
            return Err(io::Error::from_raw_os_error(5));
        }
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> io::Result<lil_platform::fs::VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> io::Result<std::fs::File> {
        SystemProbe.open_read(path)
    }
}

/// Ledger Q34 carry: when the probe can't tell whether a path the seal checks is there, the
/// seal fails with `store.io` instead of taking it as absent, and nothing moves. Both checks:
/// step 1's version folder, and adoption's "a file the seal would have sealed is still in the
/// run".
#[tokio::test(start_paused = true)] // spec: CORE-026 (ruling Q34)
async fn exists_now_fails_closed_on_a_probe_error() {
    let store_failing_at = |ws: &Ws, rel: &str| {
        Arc::new(
            Store::new(
                ws.root.clone(),
                ws.state.clone(),
                FailPoints::none(),
                ws.clock.clone(),
                Arc::new(SeqIds::new()),
                Arc::new(FailingAt {
                    fail_at: ws.file(rel),
                }),
            )
            .with_machine("testmachine"),
        )
    };

    // Step 1: the version folder can't be checked.
    let ws = workspace();
    let m = ws.run("r_1", &[("a.png", "candidate", None)]);
    let req = request(
        "r_1",
        "1.0.0",
        &["a.png"],
        signed(m, "r_1", "1.0.0", &["a.png"]),
    );
    let store = store_failing_at(&ws, &format!("{ASSET}/v1.0.0"));
    let result = seal(&store, req).await;
    assert!(matches!(result, Err(StoreError::Io { .. })), "{result:?}");
    assert!(!ws.exists(&format!("{ASSET}/v1.0.0")));
    assert_eq!(
        ws.read(&format!("{ASSET}/candidates/r_1/a.png")),
        bytes_of("r_1", "a.png")
    );

    // Adoption: the version folder lacks a derived file, and whether the run still holds it
    // can't be checked.
    ws.shutdown().await;
    let ws = workspace();
    let req = unrecorded_seal(
        &ws,
        &[
            ("a.png", "candidate", None),
            ("a_cut.png", "derived", Some("a.png")),
        ],
        &["a.png"],
    )
    .await;
    move_outside(
        &ws.file(&format!("{ASSET}/v1.0.0/a_cut.png")),
        &ws.env.root().join("away").join("a_cut.png"),
    );
    let before = ws.tree(&format!("{ASSET}/v1.0.0"));
    let store = store_failing_at(&ws, &format!("{ASSET}/candidates/r_1/a_cut.png"));
    let result = seal(&store, req).await;
    assert!(matches!(result, Err(StoreError::Io { .. })), "{result:?}");
    assert_eq!(ws.tree(&format!("{ASSET}/v1.0.0")), before);
    ws.shutdown().await;
}
