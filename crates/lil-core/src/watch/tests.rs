//! The watcher's unit tests: path mapping for `watch.notify`, the drop to no-watcher mode, and
//! what the watcher makes of a chosen order of events.

use std::sync::Arc;
use std::time::Duration;

use lil_platform::fs::{Probe, SystemProbe};
use lil_platform::watcher::DirChange;
use lil_testkit::files::write_file;
use lil_testkit::{FakeClock, SeqIds, TestEnv};
use serde_json::Value;
use tokio::sync::mpsc::unbounded_channel;

use super::*;
use crate::state::{StateDb, StateScope};
use crate::store::{Expect, FailPoints, Writer};

/// A failure deadline only.
const DEADLINE: Duration = Duration::from_secs(20);

fn p(rel: &str) -> WsPath {
    WsPath::parse(rel).unwrap()
}

#[test] // spec: ARCH-016, ARCH-073
fn notify_maps_paths_and_ignores_outside_ones() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.make_workspace("Ünïcödé space");
    write_file(&ws.join("Notes").join("A.txt"), b"a");
    let outside = env.make_workspace("other");
    write_file(&outside.join("x.txt"), b"x");
    let upper = PathBuf::from(ws.to_string_lossy().to_uppercase());
    let given: Vec<String> = [
        ws.join("Notes")
            .join("A.txt")
            .to_string_lossy()
            .into_owned(),
        // Another case of the folder; the spelling on disk is kept.
        upper.join(r"notes\a.txt").to_string_lossy().into_owned(),
        // Removed already: the name as given.
        ws.join("Notes")
            .join("gone.png")
            .to_string_lossy()
            .into_owned(),
        r"projects\sketchbook\progress.md".to_string(),
        "notes/b.txt".to_string(),
        outside.join("x.txt").to_string_lossy().into_owned(),
        ws.to_string_lossy().into_owned(),
        "../escape.txt".to_string(),
        "notes/CON".to_string(),
    ]
    .into_iter()
    .collect();
    let (paths, ignored) = notify_paths(&ws, &given);
    assert_eq!(
        paths,
        [
            p("Notes/A.txt"),
            p("Notes/A.txt"),
            p("Notes/gone.png"),
            p("projects/sketchbook/progress.md"),
            p("notes/b.txt"),
        ]
    );
    assert_eq!(ignored, given[5..].to_vec());

    // Of the workspace paths, what the watcher doesn't watch is ignored too.
    for (path, watched) in [
        ("notes/b.txt", true),
        (".lilith/staging/sh_0000000000000001/a.png", false),
        (".trash/2027-01-01/te_0000000000000001/payload/a.txt", false),
        (".git/index", false),
        (".lilith/fence/1-1", false),
    ] {
        assert_eq!(classify(&p(path)) == Class::Path, watched, "{path}");
    }
}

// The rule's place before `relative_inside` rests on reading: the mutation that swaps them would
// hand a network path to `canonicalize`, so it isn't run.
#[test] // spec: ARCH-016
fn notify_judges_an_absolute_path_s_text_first() {
    let env = TestEnv::new();
    let ws = env.make_workspace("ws");
    write_file(&ws.join("Notes").join("A.txt"), b"a");
    let inside = ws
        .join("Notes")
        .join("A.txt")
        .to_string_lossy()
        .into_owned();
    assert!(!inside.starts_with(r"\\"), "{inside}");
    let given: Vec<String> = [
        inside.clone(),
        // A real file inside, spelled with `\\?\`: ignored by its text.
        format!(r"\\?\{inside}"),
        // A network path: ignored by its text, with nothing looked up.
        r"\\server.invalid\share\ws\Notes\A.txt".to_string(),
        "//server.invalid/share/ws/Notes/A.txt".to_string(),
    ]
    .into_iter()
    .collect();
    let (paths, ignored) = notify_paths(&ws, &given);
    assert_eq!(paths, [p("Notes/A.txt")]);
    assert_eq!(ignored, given[1..].to_vec());
}

/// The events published on `topic` so far, replayed from its history.
async fn published(events: &EventBus, topic: &str) -> Vec<Value> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1000);
    let client = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    events.attach(client, tx);
    let since = [(topic.to_string(), 0)].into_iter().collect();
    let states = events.subscribe(client, &[topic.to_string()], &since).await;
    let mut out = Vec::new();
    for _ in 0..states[0].seq {
        let line = tokio::time::timeout(DEADLINE, rx.recv())
            .await
            .expect("a replayed event")
            .expect("an event line");
        let event: Value = serde_json::from_str(&line).unwrap();
        out.push(event["params"]["data"].clone());
    }
    events.drop_client(client);
    out
}

#[tokio::test] // spec: ARCH-079, ARCH-083
async fn watcher_failure_drops_to_no_watcher_mode() {
    let env = TestEnv::new();
    let root = std::fs::canonicalize(env.make_workspace("lost")).unwrap();
    let root = lil_platform::paths::strip_verbatim(&root);
    let state = Arc::new(
        StateDb::open(
            &env.root().join("local").join("state.db"),
            StateScope::Workspace,
            Arc::new(|what: &str| panic!("unexpected fatal report: {what}")),
        )
        .unwrap(),
    );
    let store = Arc::new(Store::new(
        root.clone(),
        state,
        FailPoints::none(),
        FakeClock::new(),
        Arc::new(SeqIds::new()),
        Arc::new(SystemProbe),
    ));
    let index = Arc::new(Index::open_in_memory(&root, Arc::new(SystemProbe)).unwrap());
    store.set_sink(index.clone());
    index.start_first();
    let events = Arc::new(EventBus::new(FakeClock::new()));
    let (tx, rx) = unbounded_channel();
    let watcher = Watcher::start_from(
        store.clone(),
        index.clone(),
        events.clone(),
        "0123456789abcdef".to_string(),
        WatchConfig::default(),
        rx,
    );
    assert!(watcher.watching());

    tx.send(DirChange::Failed(21)).unwrap();
    // The fence stops waiting for events once the watch is lost: it returns although no fence
    // file was ever seen.
    tokio::time::timeout(DEADLINE, watcher.fence("never-written"))
        .await
        .expect("a fence returns without a watcher");
    assert!(!watcher.watching());
    // The watcher let go of its source; it ending publishes nothing more.
    assert!(
        tx.send(DirChange::Failed(21)).is_err(),
        "the source is dropped after a failure"
    );
    drop(tx);
    let first = published(&events, "workspace").await;
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(first[0]["kind"], "watcher_unavailable");
    assert_eq!(first[0]["code"], 21);
    assert!(first[0]["reason"].as_str().is_some_and(|r| !r.is_empty()));

    // Writes keep working, and `lil notify` still decides.
    let written = store
        .write(
            &p("notes/a.txt"),
            b"still served".to_vec(),
            Expect::New,
            Writer::Other,
        )
        .await
        .expect("a write without a watcher");
    assert_eq!(written.path, p("notes/a.txt"));
    let report = watcher
        .notify(vec![p("notes/a.txt"), p(".git/HEAD")], None)
        .await;
    assert_eq!(report.reconciled, ["notes/a.txt"]);
    assert_eq!(report.ignored, [".git/HEAD"]);
    let all = published(&events, "workspace").await;
    assert_eq!(all.len(), 1, "{all:?}");
    watcher.stop();
    // The watcher's loop task holds the store, and with it state.db, until it sees the stop.
    // Wait for that here: this runtime never polls the task again once the test returns, and
    // the TestEnv cannot remove its folder while the file is open.
    let weak = Arc::downgrade(&store);
    drop((store, index, watcher));
    tokio::time::timeout(DEADLINE, async {
        while weak.strong_count() > 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the watcher's loop lets go of the store");
}

/// A watcher over a folder of its own, fed by the events a test sends.
struct Rig {
    store: Arc<Store>,
    index: Arc<Index>,
    events: Arc<EventBus>,
    changes: tokio::sync::mpsc::UnboundedSender<DirChange>,
    watcher: Arc<Watcher>,
    root: PathBuf,
    /// Last: its folder can't go while the databases are open.
    _env: TestEnv,
}

/// The workspace id of a [`Rig`].
const RIG_WS: &str = "0123456789abcdef";

impl Rig {
    /// `files` written and indexed, the store's fail points `fp`, the index reading through
    /// `probe`.
    async fn new(files: &[(&str, &[u8])], fp: Arc<FailPoints>, probe: Arc<dyn Probe>) -> Rig {
        let env = TestEnv::new();
        let root = std::fs::canonicalize(env.make_workspace("rig")).unwrap();
        let root = lil_platform::paths::strip_verbatim(&root);
        for (rel, bytes) in files {
            write_file(&p(rel).abs(&root), bytes);
        }
        let state = StateDb::open(
            &env.root().join("local").join("state.db"),
            StateScope::Workspace,
            Arc::new(|what: &str| panic!("unexpected fatal report: {what}")),
        )
        .unwrap();
        let store = Arc::new(Store::new(
            root.clone(),
            Arc::new(state),
            fp,
            FakeClock::new(),
            Arc::new(SeqIds::new()),
            Arc::new(SystemProbe),
        ));
        let index = Arc::new(Index::open_in_memory(&root, probe).unwrap());
        store.set_sink(index.clone());
        index.rebuild().await.unwrap();
        let events = Arc::new(EventBus::new(FakeClock::new()));
        let (changes, rx) = unbounded_channel();
        let watcher = Watcher::start_from(
            store.clone(),
            index.clone(),
            events.clone(),
            RIG_WS.to_string(),
            WatchConfig::default(),
            rx,
        );
        Rig {
            store,
            index,
            events,
            changes,
            watcher,
            root,
            _env: env,
        }
    }

    /// Sends `change`, and returns once the batch that holds it has been handled.
    async fn handled(&self, change: DirChange) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let fence = format!("rig-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let file = Path::new(WORKSPACE_DIR).join("fence").join(&fence);
        self.changes.send(change).unwrap();
        self.changes.send(DirChange::Added(file)).unwrap();
        tokio::time::timeout(DEADLINE, self.watcher.fence(&fence))
            .await
            .expect("the fence returns");
    }

    /// The kinds published for the asset `p/a` so far.
    async fn asset_kinds(&self) -> Vec<String> {
        published(&self.events, &format!("asset:{SCHEME}{RIG_WS}/p/a"))
            .await
            .iter()
            .map(|e| e["kind"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    /// The `instruction_file` events published so far, as `(path, change)`.
    async fn instruction_events(&self) -> Vec<(String, String)> {
        let text = |e: &Value, key: &str| e[key].as_str().unwrap_or_default().to_string();
        published(&self.events, "workspace")
            .await
            .iter()
            .filter(|e| e["kind"] == "instruction_file")
            .map(|e| (text(e, "path"), text(e, "change")))
            .collect()
    }

    /// Stops the watcher and waits until its loop has let go of the databases.
    async fn close(self) {
        self.watcher.stop();
        let weak = Arc::downgrade(&self.store);
        let Rig {
            store,
            index,
            watcher,
            _env,
            ..
        } = self;
        drop((store, index, watcher));
        tokio::time::timeout(DEADLINE, async {
            while weak.strong_count() > 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the watcher's loop lets go of the store");
    }
}

/// The manifest of the asset `p/a`, and its content.
const MANIFEST: &str = "projects/p/assets/a/a.manifest.json";
const MANIFEST_BYTES: &[u8] = br#"{"schema_version": 1, "asset_id": "a", "project": "p"}"#;

/// The event of the first of a replace's two renames comes while the name is free. The watcher
/// publishes no `missing` for the record, and the record stays as it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-038
async fn a_record_being_replaced_is_never_reported_missing() {
    let fp = Arc::new(FailPoints::parse("store.replace=unsupported").unwrap());
    let (free, mut name_is_free) = unbounded_channel();
    let (go, goes_on) = std::sync::mpsc::channel::<()>();
    let goes_on = Mutex::new(goes_on);
    fp.on(
        "store.between_renames",
        Box::new(move || {
            free.send(()).unwrap();
            lock(&goes_on)
                .recv_timeout(DEADLINE)
                .map_err(io::Error::other)
        }),
    );
    let rig = Rig::new(&[(MANIFEST, MANIFEST_BYTES)], fp, Arc::new(SystemProbe)).await;
    let write = tokio::spawn({
        let store = rig.store.clone();
        async move {
            let edit = |m: &mut Manifest| {
                m.set("status", json!("candidate"));
                Ok(())
            };
            store
                .edit_manifest(&p(MANIFEST), &edit, Writer::Other)
                .await
        }
    });
    tokio::time::timeout(DEADLINE, name_is_free.recv())
        .await
        .expect("the write reaches the point between the renames");
    let path = PathBuf::from(MANIFEST);
    rig.handled(DirChange::RenamedFrom(path.clone())).await;
    assert!(rig.asset_kinds().await.is_empty());
    let row = rig.index.files_of_path(&p(MANIFEST)).await.unwrap();
    assert_eq!(row.unwrap().state, FileState::Ok);
    assert!(rig.index.parked_keys().contains(&path_key(MANIFEST)));

    go.send(()).unwrap();
    write.await.unwrap().expect("the write finishes");
    rig.handled(DirChange::RenamedTo(path.clone())).await;
    assert!(rig.asset_kinds().await.is_empty());
    assert!(rig.index.parked_keys().is_empty());

    // Deleted for good: that is `missing`, and published.
    let abs = p(MANIFEST).abs(&rig.root);
    crate::store::fsops::remove_file(&abs).unwrap();
    rig.handled(DirChange::Removed(path)).await;
    assert_eq!(rig.asset_kinds().await, ["missing"]);
    rig.close().await;
}

/// Between the scan that found a file gone and the watcher's action on it, the store may have
/// written the file: the row says so, and is neither set back to `missing` nor announced.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-038
async fn a_missing_decision_looks_at_the_row_again() {
    let files = [(MANIFEST, MANIFEST_BYTES)];
    let rig = Rig::new(&files, FailPoints::none(), Arc::new(SystemProbe)).await;
    rig.watcher
        .shared
        .apply(Decided {
            action: Action::Missing(p(MANIFEST)),
            obs: Observed::Removed(p(MANIFEST)),
            rec: None,
            verify: false,
            actor: None,
        })
        .await;
    let row = rig.index.files_of_path(&p(MANIFEST)).await.unwrap();
    assert_eq!(row.unwrap().state, FileState::Ok);
    assert!(rig.asset_kinds().await.is_empty());
    rig.close().await;
}

/// A probe under which reading a file named in `held` fails as while another program holds it.
#[derive(Debug, Default)]
struct HeldProbe {
    held: Mutex<HashSet<String>>,
}

impl Probe for HeldProbe {
    fn identity(&self, path: &Path) -> io::Result<lil_platform::fs::FileIdentity> {
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> io::Result<lil_platform::fs::VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> io::Result<std::fs::File> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if lock(&self.held).contains(name.as_ref()) {
            // ERROR_SHARING_VIOLATION.
            return Err(io::Error::from_raw_os_error(32));
        }
        SystemProbe.open_read(path)
    }
}

/// A folder that is new with files in it comes as one event, the folder's own. The instruction
/// file found through it takes the folder's word: it was created, not modified.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-040
async fn a_file_found_through_its_new_folder_is_created() {
    let rig = Rig::new(&[], FailPoints::none(), Arc::new(SystemProbe)).await;
    write_file(&p("notes/new/deep/CLAUDE.md").abs(&rig.root), b"# new\n");
    rig.handled(DirChange::Added(PathBuf::from("notes/new")))
        .await;
    let created = (
        "notes/new/deep/CLAUDE.md".to_string(),
        "created".to_string(),
    );
    assert_eq!(rig.instruction_events().await, [created]);

    // The word is the batch's alone: a later change in the folder is one of its own.
    write_file(&p("notes/new/AGENTS.md").abs(&rig.root), b"# later\n");
    rig.handled(DirChange::Modified(PathBuf::from("notes/new/AGENTS.md")))
        .await;
    let events = rig.instruction_events().await;
    let modified = ("notes/new/AGENTS.md".to_string(), "modified".to_string());
    assert_eq!(events.last(), Some(&modified), "{events:?}");
    rig.close().await;
}

/// An instruction file that can't be read when its event comes is announced once it can be,
/// batches later, and with the word of that event, or of the folder it was found through.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-040, ARCH-079
async fn a_parked_instruction_file_keeps_its_word() {
    let probe = Arc::new(HeldProbe::default());
    lock(&probe.held).extend(["CLAUDE.md".to_string(), "AGENTS.md".to_string()]);
    let rig = Rig::new(&[], FailPoints::none(), probe.clone()).await;
    write_file(&p("CLAUDE.md").abs(&rig.root), b"# new\n");
    write_file(&p("notes/new/AGENTS.md").abs(&rig.root), b"# new\n");
    rig.handled(DirChange::Added(PathBuf::from("CLAUDE.md")))
        .await;
    rig.handled(DirChange::Added(PathBuf::from("notes/new")))
        .await;
    // Batches of other changes re-check the parked files, which are still held.
    for _ in 0..2 {
        rig.handled(DirChange::Modified(PathBuf::from("CLAUDE.md")))
            .await;
        rig.handled(DirChange::Added(PathBuf::from("notes/other.md")))
            .await;
    }
    assert!(rig.instruction_events().await.is_empty());
    assert_eq!(rig.index.parked_keys().len(), 2);

    lock(&probe.held).clear();
    rig.handled(DirChange::Added(PathBuf::from("notes/other.md")))
        .await;
    let mut events = rig.instruction_events().await;
    events.sort();
    let created = |path: &str| (path.to_string(), "created".to_string());
    assert_eq!(
        events,
        [created("CLAUDE.md"), created("notes/new/AGENTS.md")]
    );

    // Announced, the word is spent.
    write_file(&p("CLAUDE.md").abs(&rig.root), b"# edited\n");
    rig.handled(DirChange::Modified(PathBuf::from("CLAUDE.md")))
        .await;
    let events = rig.instruction_events().await;
    let modified = ("CLAUDE.md".to_string(), "modified".to_string());
    assert_eq!(events.last(), Some(&modified), "{events:?}");
    rig.close().await;
}
