//! A manifest that can't be read when the cycle reaches it, as one that is just being replaced, is
//! looked at once more at the cycle's end.

use super::*;

/// Asset `a`, whose manifest is out of its place from the start, as in the middle of a replace,
/// and whose files are `files`; asset `b`; and a database that is checked after them.
struct Replaced {
    ws: Ws,
    target: Target,
    manifest: PathBuf,
    aside: PathBuf,
}

impl Replaced {
    fn new(files: &[(&str, &[u8])]) -> Replaced {
        let mut all: Vec<(&str, &str, &[u8])> =
            files.iter().map(|(inner, b)| ("a", *inner, *b)).collect();
        all.push(("b", "v1.0.0/b.png", b"fine"));
        let ws = workspace(&all);
        let db = ws.root.with_file_name("good.db");
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch("CREATE TABLE t (a);")
            .unwrap();
        let target = target(
            &ws,
            vec![Database {
                path: WORKSPACE_DB_PATH.into(),
                file: db,
            }],
        );
        let manifest = ws.root.join(relative(&ws.manifests[0]).unwrap());
        let aside = ws.root.with_file_name("the manifest");
        crate::store::fsops::move_new(&manifest, &aside).unwrap();
        Replaced {
            ws,
            target,
            manifest,
            aside,
        }
    }

    /// Ends the replace once the cycle has gone past the files, as it checks the database.
    fn ends_after_the_files(&self, fp: &FailPoints) {
        let (from, to) = (self.aside.clone(), self.manifest.clone());
        fp.on(
            "integrity.mid_check",
            Box::new(move || {
                if from.exists() {
                    crate::store::fsops::move_new(&from, &to)?;
                }
                Ok(())
            }),
        );
    }
}

/// The replace has ended by the end of the cycle: the asset's files are checked in it, and one
/// that doesn't match is found, not 30 days later.
#[tokio::test] // spec: OPS-109
async fn an_asset_whose_manifest_was_being_replaced_is_checked_in_the_same_cycle() {
    let fx = fx();
    let r = Replaced::new(&[("v1.0.0/x.png", b"before")]);
    put(
        &r.ws.root.join("projects/p/assets/a/v1.0.0/x.png"),
        b"after",
    );
    r.ends_after_the_files(&fx.fp);
    let pass = fx.pass(Arc::new(SystemProbe));
    let report = run_cycle(&pass, &r.target, Start::Begin).await;
    assert_eq!(report.found, [Kind::Changed], "{report:?}");
    assert_eq!((report.checked_files, report.cycle_done), (2, true));
    assert!(!pass.due(&r.target.scope, Start::Continue).await.unwrap());
    fx.states.close();
}

/// The second look goes in steps like the first: each has its limits, and a file read partway is
/// gone on with. Every byte of the cycle is read once, and a new cycle starts afresh.
#[tokio::test] // spec: OPS-109
async fn the_second_look_goes_on_from_step_to_step() {
    let fx = fx();
    let (x, y) = (pattern(50, 1), pattern(30, 2));
    let r = Replaced::new(&[("v1.0.0/x.png", &x), ("v1.0.0/y.png", &y)]);
    r.ends_after_the_files(&fx.fp);
    let size = std::fs::metadata(&r.target.databases[0].file)
        .unwrap()
        .len();
    let pass = fx.pass(Arc::new(SystemProbe));
    for _ in 0..2 {
        let (mut files, mut read, mut start) = (0, 0, Start::Begin);
        for step in 0.. {
            assert!(step < 30, "the cycle doesn't end");
            let report = pass
                .step(&r.target, start, bytes(20), never())
                .await
                .unwrap();
            start = Start::Continue;
            assert!(report.found.is_empty(), "{report:?}");
            files += report.checked_files;
            read += report.checked_bytes;
            if report.cycle_done {
                assert!(report.clean, "{report:?}");
                break;
            }
        }
        assert_eq!((files, read), (3, 50 + 30 + 4 + size));
    }
    fx.states.close();
}

/// A manifest that never comes back is looked at twice in a cycle, and no more: the cycle ends,
/// its finding stays, and the next cycle does the same.
#[tokio::test] // spec: OPS-109
async fn a_manifest_that_stays_away_ends_the_cycle_after_one_more_look() {
    let fx = fx();
    let r = Replaced::new(&[("v1.0.0/x.png", b"before")]);
    let file = r.ws.root.join("projects/p/assets/a/v1.0.0/x.png");
    put(&file, b"after");
    let looks = Arc::new(Looks {
        at: r.manifest.clone(),
        seen: AtomicUsize::new(0),
    });
    let pass = fx.pass(looks.clone());
    // One cycle with the manifest in its place makes the finding.
    crate::store::fsops::move_new(&r.aside, &r.manifest).unwrap();
    let found = run_cycle(&pass, &r.target, Start::Begin).await.found;
    assert_eq!(found, [Kind::Changed]);
    crate::store::fsops::move_new(&r.manifest, &r.aside).unwrap();
    for _ in 0..2 {
        looks.seen.store(0, Ordering::SeqCst);
        let report = run_cycle(&pass, &r.target, Start::Begin).await;
        assert!(report.cycle_done && !report.clean, "{report:?}");
        assert_eq!(looks.seen.load(Ordering::SeqCst), 2);
        let scope = &r.target.scope;
        let scopes = std::slice::from_ref(scope);
        let status = pass.status(scope, scopes, true, DB_OVERDUE).await.unwrap();
        assert_eq!(status.findings_total, 1, "{status:?}");
    }
    fx.states.close();
}

/// The real files, counting the looks at one path.
#[derive(Debug)]
struct Looks {
    at: PathBuf,
    seen: AtomicUsize,
}

impl Probe for Looks {
    fn identity(&self, path: &Path) -> io::Result<FileIdentity> {
        if path == self.at {
            self.seen.fetch_add(1, Ordering::SeqCst);
        }
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> io::Result<std::fs::File> {
        SystemProbe.open_read(path)
    }
}
