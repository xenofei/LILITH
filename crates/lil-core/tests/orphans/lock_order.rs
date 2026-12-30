//! A put-back and its undo next to a sign-off of the same asset and a backup (ARCH-084,
//! CORE-026): the three take the asset's version lock and the write gate in one order, so none
//! waits for another that waits for it; and what a put-back or an undo looked at before the pause
//! isn't trusted after it. The write gate is one per process, so these tests rely
//! on nextest running each test in its own.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};

use lil_core::store::SealRequest;
use lil_core::write_gate::{DRAIN_WITHIN, gate};
use lil_schema::Manifest;
use tokio::sync::{OwnedMutexGuard, oneshot};

use super::*;

/// Waits until `seen`, which another task brings about (never a proof by time; QA-031).
async fn until(what: &str, seen: impl Fn() -> bool) {
    tokio::time::timeout(DEADLINE, async {
        while !seen() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting until {what}"));
}

/// How many hold or wait for the lock `guard` holds.
fn takers(guard: &OwnedMutexGuard<()>) -> usize {
    Arc::strong_count(OwnedMutexGuard::mutex(guard))
}

/// A sign-off of the crane holds its version lock, `waiting` (work on the same asset) waits for
/// that lock, a backup pauses the writes, and then the sign-off seals: all three finish. When
/// `waiting` holds a write permit meanwhile, each of the three waits for the next; that is told
/// from what the gate holds, without waiting for the backup's deadline.
async fn beside_a_signoff_and_a_backup<T: Send + 'static>(
    ws: &Ws,
    waiting: impl Future<Output = Result<T, String>> + Send + 'static,
) -> T {
    let manifest = at(&ws.root, &format!("{ASSET}/chr_paper_crane.manifest.json"));
    let (snapshot, _) = Manifest::parse(&std::fs::read_to_string(manifest).unwrap()).unwrap();
    let request = SealRequest {
        project: "sketchbook".to_string(),
        asset_id: "chr_paper_crane".to_string(),
        version: "2.0.0".parse().unwrap(),
        run_id: "r_20261002_0915".to_string(),
        files: vec!["crane_a.png".to_string()],
        snapshot,
        expected: BTreeMap::new(),
    };
    let lock = ws.store.version_lock("sketchbook", "chr_paper_crane");
    let guard = lock.lock_owned().await;

    let alone = takers(&guard);
    let waiting = tokio::spawn(waiting);
    until("the other work waits for the version lock", || {
        takers(&guard) > alone
    })
    .await;

    let (resume, resumed) = oneshot::channel::<()>();
    let writes_ended = Arc::new(AtomicBool::new(false));
    let backup = tokio::spawn({
        let writes_ended = writes_ended.clone();
        async move {
            let paused = gate().pause(DRAIN_WITHIN).await;
            writes_ended.store(true, Ordering::SeqCst);
            resumed.await.unwrap();
            paused.is_ok()
        }
    });
    until("the backup pauses the writes", || gate().is_paused()).await;
    let signoff = tokio::spawn({
        let store = ws.store.clone();
        async move {
            let sealed = store.seal(&guard, request, Writer::Other).await;
            drop(guard);
            sealed
        }
    });
    // At the gate: the seal, and the backup while a write is still out.
    until("the seal waits for the backup", || {
        let backup_waits = !writes_ended.load(Ordering::SeqCst);
        gate().waiting() == 1 + usize::from(backup_waits)
    })
    .await;
    assert_eq!(
        gate().in_flight(),
        0,
        "the work that waits for the version lock holds a write permit: the backup waits for it, \
         the sign-off's seal waits for the backup, and the work waits for the sign-off"
    );
    resume.send(()).unwrap();

    let ends = async { (backup.await, signoff.await, waiting.await) };
    let (backup, signoff, waiting) = tokio::time::timeout(DEADLINE, ends).await.unwrap();
    assert!(backup.unwrap(), "the backup got its pause");
    let sealed = signoff.unwrap().unwrap();
    assert_eq!(sealed.dir.as_str(), format!("{ASSET}/v2.0.0"));
    waiting.unwrap().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-084, CORE-026
async fn a_put_back_that_waits_for_a_signoff_holds_up_no_backup() {
    let ws = workspace("put-back-order");
    move_dir(&ws.root, RUN, MOVED);
    let listed = ws.store.orphans().await.unwrap();
    let store = ws.store.clone();
    let put_back = async move { store.put_back_orphan(&p(MOVED), &listed).await };
    let done = beside_a_signoff_and_a_backup(&ws, put_back).await;
    assert_eq!(done.moved.len(), 2, "{done:?}");
    assert!(at(&ws.root, &format!("{RUN}/{}", FILES[0])).is_file());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-084, CORE-026
async fn an_undo_that_waits_for_a_signoff_holds_up_no_backup() {
    let ws = workspace("undo-order");
    move_dir(&ws.root, RUN, MOVED);
    let listed = ws.store.orphans().await.unwrap();
    let done = ws.store.put_back_orphan(&p(MOVED), &listed).await.unwrap();
    let store = ws.store.clone();
    let undo = async move { store.undo_put_back(&done).await };
    beside_a_signoff_and_a_backup(&ws, undo).await;
    assert!(at(&ws.root, &format!("{MOVED}/{}", FILES[0])).is_file());
    assert!(!at(&ws.root, RUN).exists());
}

/// A backup pauses the writes, the undo waits for it, and another program changes a file meanwhile:
/// the undo looks at the files after the pause, so the changed one is left as it is, and nothing
/// moves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-084, CORE-038
async fn a_file_changed_while_the_undo_waits_for_a_backup_is_left_as_it_is() {
    let ws = workspace("undo-changed");
    move_dir(&ws.root, RUN, MOVED);
    let listed = ws.store.orphans().await.unwrap();
    let done = ws.store.put_back_orphan(&p(MOVED), &listed).await.unwrap();

    let paused = gate().pause(DRAIN_WITHIN).await.unwrap();
    let store = ws.store.clone();
    let undo = tokio::spawn(async move { store.undo_put_back(&done).await });
    until("the undo waits for the backup", || gate().waiting() == 1).await;
    let changed = at(&ws.root, &format!("{RUN}/{}", FILES[0]));
    write_file(&changed, b"another program's");
    let before = files_of(&ws.root);
    drop(paused);

    let undone = tokio::time::timeout(DEADLINE, undo).await.unwrap();
    let why = undone.unwrap().unwrap_err();
    assert!(why.contains("so it is left as it is"), "{why}");
    assert_eq!(files_of(&ws.root), before, "nothing moved");
}
