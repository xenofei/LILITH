//! The README a run leaves beside the repositories (OPS-050; Appendix L "The README on the
//! drive").

use lil_core::events::{EventBus, Op, PlaceComponent, Reporter};
use lil_protocol::CodeSpec;

use super::*;

/// The word of every report and pass the run makes, by its operation.
#[derive(Default)]
struct Heard(Mutex<Vec<(&'static str, String)>>);

impl Heard {
    /// What was said of the operation `op`, in order: a report's message, or `passed`.
    fn of(&self, op: &str) -> Vec<String> {
        let heard = self.0.lock().unwrap();
        heard
            .iter()
            .filter(|(id, _)| *id == op)
            .map(|(_, said)| said.clone())
            .collect()
    }
}

impl Reporter for Heard {
    fn report(
        &self,
        code: &CodeSpec,
        _component: PlaceComponent,
        _subject: &str,
        op: Op<'_>,
        message: &str,
        _data: Value,
    ) {
        let said = format!("{}: {message}", code.code);
        self.0.lock().unwrap().push((op.id(), said));
    }

    fn pass(&self, _code: &CodeSpec, _component: PlaceComponent, _subject: &str, op: Op<'_>) {
        self.0.lock().unwrap().push((op.id(), "passed".to_string()));
    }
}

/// The names in the folder that holds the repositories.
fn beside_the_repository(f: &Fixture) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(f.repo.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A run that saved a backup leaves the README beside the repository, though its check failed
/// or its second pass did, and a run that saved none leaves none. It names the pinned restic
/// and holds no password, label or real place. A later run never replaces it, whatever it says
/// by then.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-050
async fn a_saved_backup_leaves_a_readme_that_is_never_replaced() {
    let _one = serial().await;
    let f = Fixture::new().await;
    f.script(&[row(&["backup"], &[], 1)]);
    assert_eq!(f.run().await.outcome, RunOutcome::Failed);
    assert_eq!(beside_the_repository(&f), [REPO_ID], "no backup, no README");

    f.script(&[row(&["check"], &[], 1)]);
    assert_eq!(f.run().await.failed_step, Some(Step::Check));
    assert_eq!(beside_the_repository(&f), [REPO_ID, README_FILE]);
    let readme = f.repo.with_file_name(README_FILE);
    let text = std::fs::read_to_string(&readme).unwrap();
    let version = lil_core::backup::pin::Pin::compiled().version;
    assert!(
        text.contains(&format!("These were made with restic {version}.\r\n")),
        "{text}"
    );
    for private in ["AAAA", LABEL, REPO_ID, &f.drive.display().to_string()] {
        assert!(!text.contains(private), "{private}: {text}");
    }

    write_file(&readme, b"my own notes");
    f.script(&[]);
    assert_eq!(f.run().await.failed_step, None);
    assert_eq!(std::fs::read(&readme).unwrap(), b"my own notes");

    clear(&readme);
    f.script(&[row(&["backup", "--parent"], &[], 1)]);
    assert_eq!(f.run().await.failed_step, Some(Step::SecondPass));
    assert_eq!(std::fs::read_to_string(&readme).unwrap(), text);
}

/// A README that can't be written changes nothing of the backup: the run is `ok` and old
/// backups are removed as ever. The core reports it, and the run that writes it passes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: OPS-050, QA-106
async fn a_readme_that_cant_be_written_fails_no_backup() {
    let _one = serial().await;
    let f = Fixture::new().await;
    let heard = Arc::new(Heard::default());
    let bus = EventBus::new(f.clock.clone());
    bus.set_reporter(&(heard.clone() as Arc<dyn Reporter>));
    let ctx = || RunCtx {
        diagnostics: bus
            .diagnostics_sink()
            .at(PlaceComponent::Process, "lil-core"),
        ..f.ctx()
    };
    // A folder has the name its bytes are first written under.
    let in_the_way = f.repo.with_file_name(".README.txt.tmp");
    lil_core::store::fsops::ensure_dir(&in_the_way).unwrap();
    let result = run::backup(ctx(), DST, run::TAG_MANUAL).await.unwrap();
    assert_eq!(result.outcome, RunOutcome::Ok, "{result:?}");
    assert_eq!((&result.code, result.failed_step), (&None, None));
    assert_eq!(removals(&f.calls()).len(), 3, "{:?}", f.calls());
    assert!(!f.repo.with_file_name(README_FILE).exists());
    let told = "core.upkeep_failed: The README on a backup drive couldn't be written, so the \
                drive doesn't yet explain how to restore without LILITH.";
    assert_eq!(heard.of("backup.write_readme"), [told]);
    assert_owner_words("the README's report", told.split_once(": ").unwrap().1);

    lil_core::store::fsops::remove_empty_dir(&in_the_way).unwrap();
    let result = run::backup(ctx(), DST, run::TAG_MANUAL).await.unwrap();
    assert_eq!(result.outcome, RunOutcome::Ok, "{result:?}");
    assert!(f.repo.with_file_name(README_FILE).is_file());
    assert_eq!(heard.of("backup.write_readme"), [told, "passed"]);
}
