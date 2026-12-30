//! What a scan can't read (ARCH-079): the file or the manifest is parked, and read again later.

use lil_core::index::PARKED_RETRIES;

use super::*;

#[tokio::test] // spec: ARCH-079
async fn unstable_read_is_parked_not_hashed() {
    let fx = fx();
    fx.write("notes/busy.txt", b"old");
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();

    fx.write("notes/busy.txt", b"new bytes");
    probe.set(|b| {
        b.unstable.insert("busy.txt".into());
    });
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.parked, [p("notes/busy.txt")], "{report:?}");
    assert_eq!(report.hashed, 0, "{report:?}");
    assert!(report.removed.is_empty() && report.missing.is_empty());
    let row = index
        .files_of_path(&p("notes/busy.txt"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.sha256,
        Some(sha256_bytes(b"old")),
        "the old row is kept"
    );

    probe.set(|b| {
        b.unstable.clear();
    });
    let retried = index.retry_parked().await.unwrap();
    assert_eq!(retried.changed, [p("notes/busy.txt")], "{retried:?}");
    assert!(retried.parked.is_empty());
    let row = index
        .files_of_path(&p("notes/busy.txt"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.sha256, Some(sha256_bytes(b"new bytes")));
}

#[tokio::test] // spec: ARCH-079
async fn locked_read_is_parked_not_removed() {
    let fx = fx();
    fx.write("notes/held.txt", b"old");
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();
    fx.write("notes/held.txt", b"rewritten");
    probe.set(|b| {
        b.locked.insert("held.txt".into());
    });
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.parked, [p("notes/held.txt")], "{report:?}");
    assert!(report.removed.is_empty(), "{report:?}");
    let row = index
        .files_of_path(&p("notes/held.txt"))
        .await
        .unwrap()
        .expect("never removed");
    assert_eq!(row.sha256, Some(sha256_bytes(b"old")));
    assert_eq!(row.state, FileState::Ok);

    probe.set(|b| {
        b.locked.clear();
    });
    index.retry_parked().await.unwrap();
    let row = index
        .files_of_path(&p("notes/held.txt"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.sha256, Some(sha256_bytes(b"rewritten")));
}

/// The manifest of [`held_after_a_write`].
const HELD: &str = "projects/p/assets/held/held.manifest.json";

/// `held`, with 1.0.0 sealed and no notes, reconciled; then a store write of its manifest with
/// a counted open note, reported while the index's read of the file fails with error 32 (an
/// antivirus scan or a sync client holding the new file). The index, the probe and the
/// manifest's bytes before the write.
async fn held_after_a_write(fx: &Fx) -> (Arc<Index>, Arc<FakeProbe>, Vec<u8>) {
    let before = manifest_json("p", "held", json!({"approved_version": "1.0.0"}));
    fx.write(HELD, &before);
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();
    assert_eq!(
        index.asset("p", "held").await.unwrap().unwrap().open_notes,
        0
    );

    let after = manifest_json(
        "p",
        "held",
        json!({"approved_version": "1.0.0",
               "notes": [stored_note(1, json!({"version": "1.0.0"}), "open")], "notes_seq": 1}),
    );
    fx.write(HELD, &after);
    probe.set(|b| {
        b.locked.insert("held.manifest.json".into());
    });
    let identity = probe.identity(&fx.file(HELD)).unwrap();
    index
        .applied(&[StoreEvent {
            path: p(HELD),
            kind: ChangeKind::Written,
            sha256: Some(sha256_bytes(&after)),
            identity: Some(identity),
        }])
        .await;
    (index, probe, before)
}

fn open_notes_query() -> AssetQuery {
    AssetQuery {
        notes: Some(NotesFilter::Open),
        ..query()
    }
}

/// A manifest the index can't read again right after a store write isn't recorded as indexed; the
/// write's own scoped rescan parks it, and once the read works, the retry of the parked paths
/// parses it (no full reconcile).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-180
async fn a_manifest_the_index_cannot_reread_after_a_write_is_parsed_once_it_can() {
    let fx = fx();
    let (index, probe, _) = held_after_a_write(&fx).await;
    probe.set(|b| {
        b.locked.clear();
    });
    index.retry_parked().await.unwrap();
    assert_eq!(
        index.asset("p", "held").await.unwrap().unwrap().open_notes,
        1
    );
    assert_eq!(ids_of(&index, open_notes_query()).await, ["p/held"]);
}

/// The same with the file held for good: the asset keeps its old row, the files row keeps the
/// old bytes' identity, and the manifest stays parked for a retry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-180
async fn a_manifest_the_index_cannot_reread_stays_parked() {
    let fx = fx();
    let (index, _probe, before) = held_after_a_write(&fx).await;
    // The write's own scoped rescan parked it, before any full reconcile.
    let report = index.retry_parked().await.unwrap();
    assert_eq!(report.parked, [p(HELD)], "{report:?}");
    index.reconcile(Scope::All).await.unwrap();
    let row = index.asset("p", "held").await.unwrap().unwrap();
    assert_eq!(row.open_notes, 0);
    assert!(!row.needs_repair);
    assert!(ids_of(&index, open_notes_query()).await.is_empty());
    let file = index.files_of_path(&p(HELD)).await.unwrap().unwrap();
    assert_eq!(file.sha256, Some(sha256_bytes(&before)));
    let report = index.retry_parked().await.unwrap();
    assert_eq!(report.parked, [p(HELD)], "{report:?}");
}

/// The workspace's background tick re-checks parked paths, so a manifest held at the write is
/// parsed once the hold ends with no further file event, no watcher and no full reconcile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-180
async fn the_background_tick_retries_a_parked_manifest() {
    let fx = fx();
    let (index, probe, _) = held_after_a_write(&fx).await;
    probe.set(|b| {
        b.locked.clear();
    });
    // The first tick re-check is due 1 s after parking (the index's clock is the fake one).
    fx.clock.advance(Duration::from_secs(1));
    let shut = Arc::new(AtomicBool::new(false));
    lil_core::workspace::spawn_index_ticks(
        &index,
        None,
        shut.clone(),
        fx.root.clone(),
        lil_core::events::PlacedSink::default(),
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let row = index.asset("p", "held").await.unwrap().unwrap();
        if row.open_notes == 1 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the tick never re-read the parked manifest: {row:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(ids_of(&index, open_notes_query()).await, ["p/held"]);
    shut.store(true, Ordering::SeqCst);
}

/// The held manifest's `open_notes` in the index.
async fn held_open_notes(index: &Index) -> u32 {
    index.asset("p", "held").await.unwrap().unwrap().open_notes
}

/// The tick re-checks a parked path when due, 1, 2, 4, 8 and 16 s apart, and a batch's re-check
/// costs nothing of that budget and doesn't move the due time. A manifest held through four tick
/// re-checks (and many batch re-checks) and released before the fifth is read by the fifth.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-180
async fn a_parked_manifest_held_through_four_tick_rechecks_is_read_by_the_fifth() {
    let fx = fx();
    let (index, probe, _) = held_after_a_write(&fx).await;
    let parked = index.now();
    // Due 1, 3, 7, 15 and 31 s after parking.
    for at in [1, 3, 7, 15] {
        let due = parked + Duration::from_secs(at);
        let early = index
            .retry_parked_due(due - Duration::from_millis(1))
            .await
            .unwrap();
        assert!(early.parked.is_empty(), "not due yet at {at} s: {early:?}");
        let report = index.retry_parked_due(due).await.unwrap();
        assert_eq!(report.parked, [p(HELD)], "{at} s: {report:?}");
        for _ in 0..PARKED_RETRIES {
            let batch = index.retry_parked().await.unwrap();
            assert_eq!(batch.parked, [p(HELD)], "{at} s: {batch:?}");
        }
        assert_eq!(held_open_notes(&index).await, 0);
    }
    probe.set(|b| {
        b.locked.clear();
    });
    let report = index
        .retry_parked_due(parked + Duration::from_secs(31))
        .await
        .unwrap();
    assert!(report.parked.is_empty(), "{report:?}");
    assert_eq!(held_open_notes(&index).await, 1);
}

/// A path still held at the fifth tick re-check leaves the list (no later tick or batch reads it),
/// and a full reconcile then reads it by its changed identity.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-180
async fn a_parked_manifest_held_past_the_fifth_tick_recheck_is_left_for_the_rescan() {
    let fx = fx();
    let (index, probe, _) = held_after_a_write(&fx).await;
    let parked = index.now();
    for at in [1, 3, 7, 15, 31] {
        let report = index
            .retry_parked_due(parked + Duration::from_secs(at))
            .await
            .unwrap();
        assert_eq!(report.parked, [p(HELD)], "{at} s: {report:?}");
    }
    probe.set(|b| {
        b.locked.clear();
    });
    index
        .retry_parked_due(parked + Duration::from_secs(3600))
        .await
        .unwrap();
    index.retry_parked().await.unwrap();
    assert_eq!(held_open_notes(&index).await, 0, "gone from the list");
    index.reconcile(Scope::All).await.unwrap();
    assert_eq!(held_open_notes(&index).await, 1);
}

/// A manifest the store wrote that is read but doesn't parse is told apart from one that can't
/// be read: it isn't parked, its files row takes the new bytes, and the asset keeps its last
/// indexed values, marked as needing repair.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-180
async fn a_manifest_that_stops_parsing_after_a_write_keeps_its_last_values() {
    let fx = fx();
    let before = manifest_json(
        "p",
        "held",
        json!({"approved_version": "1.0.0",
               "notes": [stored_note(1, json!({"version": "1.0.0"}), "open")], "notes_seq": 1}),
    );
    fx.write(HELD, &before);
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();
    assert_eq!(
        index.asset("p", "held").await.unwrap().unwrap().open_notes,
        1
    );

    let after = b"{ not json".to_vec();
    fx.write(HELD, &after);
    let identity = probe.identity(&fx.file(HELD)).unwrap();
    index
        .applied(&[StoreEvent {
            path: p(HELD),
            kind: ChangeKind::Written,
            sha256: Some(sha256_bytes(&after)),
            identity: Some(identity),
        }])
        .await;
    let row = index.asset("p", "held").await.unwrap().unwrap();
    assert_eq!(row.open_notes, 1);
    assert!(row.needs_repair);
    let file = index.files_of_path(&p(HELD)).await.unwrap().unwrap();
    assert_eq!(file.sha256, Some(sha256_bytes(&after)));
    assert!(index.retry_parked().await.unwrap().parked.is_empty());
}
