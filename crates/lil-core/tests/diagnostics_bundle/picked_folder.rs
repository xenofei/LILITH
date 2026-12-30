//! Saving a bundle into a folder you picked (QA-121; Appendix M "Bundles and the redaction
//! preview"): what a save that fails leaves there, two saves at once, and which leftovers of
//! earlier saves the next one removes.

use std::os::windows::fs::OpenOptionsExt as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::SystemTime;

use lil_platform::names::{BAK_MARKER, LEGACY_TMP_MARKER, TMP_MARKER, WORKSPACE_FILE};

use super::*;

/// Longer than the day a leftover is kept.
const TWO_DAYS: Duration = Duration::from_secs(2 * 24 * 60 * 60);

/// Diagnostics of `t` with the fail points `fp`, and a shareable preview to save.
async fn with_preview(t: &TestEnv, fp: &Arc<FailPoints>) -> (Arc<Diagnostics>, String) {
    let clock = FakeClock::new();
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let bus = Arc::new(EventBus::new(dyn_clock));
    let sources = DiagnosticsSources {
        failpoints: Some(fp.clone()),
        ..DiagnosticsSources::default()
    };
    let d = diagnostics_with(&t.env, &clock, &bus, sources);
    let ctx = common::ctx(t, CallerKind::Cli, &bus);
    let preview = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    (d, preview.preview)
}

/// A new folder `name` in `t`'s root.
#[allow(clippy::disallowed_methods)] // a test's own folder
fn folder(t: &TestEnv, name: &str) -> PathBuf {
    let dir = t.root().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The names in `dir`.
fn names_in(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect()
}

/// Sets the last write of `path` itself, a file, a folder or a link, to `at`.
#[allow(clippy::disallowed_methods)] // it only sets a test file's time
fn written_at(path: &Path, at: SystemTime) {
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    const BACKUP_SEMANTICS_AND_THE_LINK_ITSELF: u32 = 0x0200_0000 | 0x0020_0000;
    std::fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(BACKUP_SEMANTICS_AND_THE_LINK_ITSELF)
        .open(path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

/// A save whose write fails is `store.io`, and leaves neither the zip nor its temporary file;
/// until the zip is whole, nothing has the name you picked.
#[tokio::test] // spec: QA-121, QA-011
async fn a_bundle_save_that_fails_leaves_nothing() {
    let t = TestEnv::new();
    let picked = folder(&t, "picked");
    let to = picked.join("my bundle.zip");
    let fp = FailPoints::none();
    let during = Arc::new(Mutex::new(Vec::new()));
    let (seen, dir) = (during.clone(), picked.clone());
    fp.on(
        "store.write_temp",
        Box::new(move || {
            *seen.lock().unwrap() = names_in(&dir).into_iter().collect();
            Err(std::io::Error::other("the drive went away"))
        }),
    );
    let (d, preview) = with_preview(&t, &fp).await;

    let failed = d
        .bundle_save("t_fail", &preview, None, to.to_str())
        .await
        .unwrap_err();
    assert_eq!(failed.code, "store.io", "{failed:?}");
    let during = during.lock().unwrap().clone();
    let form = format!(".my bundle.zip{TMP_MARKER}{}-", std::process::id());
    assert!(
        during.len() == 1 && during[0].starts_with(&form),
        "only the temporary file while it is written: {during:?}"
    );
    assert_eq!(names_in(&picked), BTreeSet::new());
}

/// Two saves to one name at the same time have a temporary file each: the first to finish has
/// the name, and only the other is told that a file is already there.
#[tokio::test] // spec: QA-121
async fn two_saves_to_one_name_at_once_dont_share_a_temporary_file() {
    let t = TestEnv::new();
    let picked = folder(&t, "picked");
    let to = picked.join("my bundle.zip");
    let fp = FailPoints::none();
    let (reached_tx, reached_rx) = tokio::sync::oneshot::channel();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let (reached_tx, go_rx) = (Mutex::new(Some(reached_tx)), Mutex::new(go_rx));
    let first = AtomicBool::new(true);
    fp.on(
        "store.write_temp",
        Box::new(move || {
            if first.swap(false, Ordering::SeqCst) {
                let _ = reached_tx.lock().unwrap().take().unwrap().send(());
                // Released by the test, or by its end; the time is a failure deadline only.
                let _ = go_rx.lock().unwrap().recv_timeout(Duration::from_secs(30));
            }
            Ok(())
        }),
    );
    let (d, preview) = with_preview(&t, &fp).await;

    let slow = tokio::spawn({
        let (d, preview, to) = (d.clone(), preview.clone(), to.clone());
        async move { d.bundle_save("t_slow", &preview, None, to.to_str()).await }
    });
    reached_rx.await.unwrap();
    let quick = d.bundle_save("t_quick", &preview, None, to.to_str()).await;
    go_tx.send(()).unwrap();
    let slow = slow.await.unwrap();
    assert_eq!(quick.map(|r| r.path), Ok(to.display().to_string()));
    assert_eq!(slow.unwrap_err().code, "params.invalid");
    assert_eq!(names_in(&picked), BTreeSet::from(["my bundle.zip".into()]));
}

/// A save removes what a dead process left in the folder more than a day ago under exactly the
/// name of a save's temporary file, and nothing else: not a fresh one or one from the future,
/// not another file's than a zip's, no other form of name, no folder and no link. One that can't
/// be removed doesn't fail the save. An id that now belongs to a process that started later, here
/// this one, is a dead process's too (a running writer's file is kept: `store::writer`'s tests).
#[tokio::test] // spec: QA-121
#[allow(clippy::disallowed_methods)] // the test's own folder, link and open file
async fn a_save_sweeps_only_its_own_old_leftovers() {
    let t = TestEnv::new();
    let picked = folder(&t, "picked");
    let to = picked.join("my bundle.zip");
    let (dead, _child) = common::exited_pid();
    let live = std::process::id();
    let now = SystemTime::now();
    let put = |name: String, at: SystemTime| {
        write_file(&picked.join(&name), b"half");
        written_at(&picked.join(&name), at);
        name
    };
    let old = now - TWO_DAYS;

    let gone = [
        put(format!(".my bundle.zip{TMP_MARKER}{dead}-1"), old),
        put(format!(".another.zip{TMP_MARKER}{dead}-2"), old),
        put(format!(".given again.zip{TMP_MARKER}{live}-5"), old),
    ];
    let mut kept = BTreeSet::from([
        put(
            format!(".fresh.zip{TMP_MARKER}{dead}-3"),
            now - TWO_DAYS / 4,
        ),
        put(format!(".future.zip{TMP_MARKER}{dead}-4"), now + TWO_DAYS),
        put(format!(".x.zip{LEGACY_TMP_MARKER}{dead}-6"), old),
        put(format!(".x.zip{BAK_MARKER}{dead}-7"), old),
        put(format!(".x.zip{}{dead}-8", TMP_MARKER.to_uppercase()), old),
        put(format!(".x.zip{TMP_MARKER}0{dead}-9"), old),
        put(format!(".x.zip{TMP_MARKER}{dead}-10.zip"), old),
        put(format!("x.zip{TMP_MARKER}{dead}-11"), old),
        put(format!(".x.zip.{dead}.tmp"), old),
        put(format!(".notes.md{TMP_MARKER}{dead}-15"), old),
        put(format!(".suite.toml{TMP_MARKER}{dead}-16"), old),
        put("notes.txt".into(), old),
    ]);
    let sub = format!(".folder.zip{TMP_MARKER}{dead}-12");
    written_at(&folder(&t, &format!("picked/{sub}")), old);
    kept.insert(sub);
    let link = format!(".link.zip{TMP_MARKER}{dead}-13");
    match std::os::windows::fs::symlink_file(picked.join("notes.txt"), picked.join(&link)) {
        Ok(()) => {
            written_at(&picked.join(&link), old);
            kept.insert(link);
        }
        Err(e) => eprintln!("no link is tested, Windows refuses to make one: {e}"),
    }
    // One that another program holds open can't be removed.
    let held = put(format!(".held.zip{TMP_MARKER}{dead}-14"), old);
    let _open = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(picked.join(&held))
        .unwrap();
    kept.insert(held);

    let (d, preview) = with_preview(&t, &FailPoints::none()).await;
    d.bundle_save("t_sweep", &preview, None, to.to_str())
        .await
        .unwrap();

    kept.insert("my bundle.zip".into());
    let left = names_in(&picked);
    assert_eq!(left, kept, "{gone:?} go, the rest stays");
}

/// In a workspace a save removes no temporary file: there it can hold the only copy of finished
/// work, and recovery decides about it (Appendix E).
#[tokio::test] // spec: QA-121, QA-011
async fn a_save_into_a_workspace_leaves_its_temporary_files_to_recovery() {
    let t = TestEnv::new();
    let picked = folder(&t, "ws/work/shared");
    write_file(&t.root().join("ws").join(WORKSPACE_FILE), b"");
    let (dead, _child) = common::exited_pid();
    let leftover = format!(".pack.zip{TMP_MARKER}{dead}-1");
    write_file(&picked.join(&leftover), b"the only copy");
    written_at(&picked.join(&leftover), SystemTime::now() - TWO_DAYS);

    let (d, preview) = with_preview(&t, &FailPoints::none()).await;
    let to = picked.join("my bundle.zip");
    d.bundle_save("t_ws", &preview, None, to.to_str())
        .await
        .unwrap();
    assert_eq!(
        names_in(&picked),
        BTreeSet::from([leftover, "my bundle.zip".into()])
    );
}
