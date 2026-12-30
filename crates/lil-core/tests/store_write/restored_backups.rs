//! What recovery tells the index about a backup it puts back (Appendix E, recovery rules).

use super::*;

/// A replace that stopped between its two renames, and a backup that no record accounts for: both
/// go back to the name of their file, and the index hears of that file, not of the backup's name,
/// which is gone. So the files show at once.
#[tokio::test(start_paused = true)] // spec: ARCH-074, ARCH-079, QA-011
async fn recovery_tells_the_index_of_the_restored_files() {
    let ws = workspace();
    put(&ws.plain(), "notes/a.txt", "v1", Expect::New).await;
    let fp = Arc::new(FailPoints::parse("store.replace=unsupported").unwrap());
    fp.on(
        "store.between_renames",
        Box::new(|| Err(io::Error::other("the process stops here"))),
    );
    let stopped = ws
        .store(fp)
        .write(
            &p("notes/a.txt"),
            b"v2".to_vec(),
            Expect::Generated,
            Writer::Other,
        )
        .await;
    assert!(matches!(stopped, Err(StoreError::Io { .. })), "{stopped:?}");
    write_file(&ws.file("notes/.plain.txt.lil-bak-1-1"), b"plain");

    let store = ws.plain();
    let told = Arc::new(Told::default());
    store.set_sink(told.clone());
    let report = store.recover().await.expect("recover");
    assert_eq!(report.backups_restored.len(), 2, "{report:?}");
    assert_eq!(ws.names("notes"), ["a.txt", "plain.txt"]);
    let mut paths = told.0.lock().unwrap().clone();
    paths.sort();
    assert_eq!(paths, ["notes/a.txt", "notes/plain.txt"]);
}
