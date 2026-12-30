//! What closes the findings the reporting route opens (QA-114; Appendix M "Codes' diagnostics
//! metadata"): every operation that reports a code also passes it, and the passes of a
//! workspace's open and of a manifest's readers close the findings they opened.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lil_core::diagnostics::{
    Component, Diagnostics, DiagnosticsSources, GOOD_RUNS, Place, STORE_FILE, State,
    Store as DiagnosticsStore, VERIFIED_AT_ONCE, detectors, finding_id,
};
use lil_core::events::{EventBus, PlaceComponent, Reporter};
use lil_core::state::{StateDb, StateRegistry, StateScope};
use lil_core::store::{FailPoints, Store};
use lil_core::workspace::{Access, WorkspaceHub, WorkspaceRef};
use lil_platform::fs::SystemProbe;
use lil_platform::{Clock, Env};
use lil_protocol::{CodeSpec, codes};
use lil_testkit::files::write_file;
use lil_testkit::{FakeClock, SeqIds, TestEnv, diagnostics_allow};

const ASSET: &str = "projects/sketchbook/assets/chr_paper_crane";
const STRAY: &str = "projects/sketchbook/assets/chr_paper_crane/candidates/r_stray";

/// The codes that close another way than by a pass of the operation that reported them.
const CLOSED_ANOTHER_WAY: &[(&str, &str)] = &[(
    "DIAGNOSTICS_STORE_UNAVAILABLE",
    "its finding is of this run only: a start that opens the store has none",
)];

/// The arguments of the call whose `(` ends at `from` in `text`, split at the top level.
fn arguments(text: &str, from: usize) -> Vec<String> {
    let mut args = vec![String::new()];
    let mut depth = 0;
    let mut in_string = false;
    let mut chars = text[from..].chars();
    while let Some(c) = chars.next() {
        let last = args.last_mut().unwrap();
        last.push(c);
        if in_string {
            match c {
                '\\' => last.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '(' | '[' | '{' => depth += 1,
            ')' if depth == 0 => {
                last.pop();
                break;
            }
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                last.pop();
                args.push(String::new());
            }
            _ => {}
        }
    }
    args.iter().map(|a| a.trim().to_string()).collect()
}

/// The constant `arg` names when it is a code (`&codes::CORE_BUG`, `&CORE_BUG`).
fn code_of(arg: &str) -> Option<&'static CodeSpec> {
    let name = arg.strip_prefix('&')?.rsplit("::").next()?;
    let constant = |s: &&'static CodeSpec| s.code.replace('.', "_").to_uppercase() == name;
    codes::ALL.iter().copied().find(constant)
}

/// Each code given to one of `calls` in the core's sources, with the ids of the operations given
/// with it and where; an operation that isn't written there (a variable) has no id, and a call
/// that names no code goes under "".
fn calls_of(calls: &[&str]) -> BTreeMap<&'static str, BTreeMap<Option<String>, String>> {
    let mut found: BTreeMap<&'static str, BTreeMap<Option<String>, String>> = BTreeMap::new();
    for (file, text) in diagnostics_allow::production_sources("crates/lil-core/src") {
        for call in calls {
            for (at, _) in text.match_indices(call) {
                let args = arguments(&text, at + call.len());
                let code = code_of(&args[0]).map_or("", |c| c.code);
                let op = args.iter().find_map(|a| {
                    let of = a
                        .strip_prefix("Op::of(\"")
                        .or(a.strip_prefix("Op::new(\""))?;
                    Some(of.split_once('"')?.0.to_string())
                });
                let line = text[..at].lines().count();
                found
                    .entry(code)
                    .or_default()
                    .insert(op, format!("{file}:{line}"));
            }
        }
    }
    found
}

/// No code reported through the route stays open for want of a pass: each has a detector or a
/// check that verifies it, or each operation that reports it passes it too.
#[test] // spec: QA-114, QA-122
fn every_operation_that_reports_a_code_passes_it() {
    let reported = calls_of(&[".report("]);
    let passed = calls_of(&[
        ".passed(",
        ".settled(",
        ".pass(",
        ".settle(",
        ".pass_tested(",
    ]);
    // A helper that names the code itself is given the operation alone.
    let by_helper = passed.get("").cloned().unwrap_or_default();
    assert!(
        reported.len() > 20,
        "the scan reads the sources: {reported:?}"
    );
    let another_way: BTreeSet<&str> = CLOSED_ANOTHER_WAY
        .iter()
        .map(|(name, _)| code_of(&format!("&{name}")).expect("a code").code)
        .collect();
    let mut never = Vec::new();
    for (code, ops) in &reported {
        if code.is_empty()
            || detectors::raises(code)
            || code.starts_with("check.")
            || another_way.contains(code)
        {
            continue;
        }
        let none = BTreeMap::new();
        let passes = passed.get(code).unwrap_or(&none);
        for (op, place) in ops {
            // At once, whichever operation passes; else by the same operation, when both name it.
            let any = op.is_none()
                || passes.contains_key(&None)
                || VERIFIED_AT_ONCE.iter().any(|c| c.code == *code);
            let ok = passes.contains_key(op)
                || (any && !passes.is_empty())
                || (op.is_some() && by_helper.contains_key(op));
            if !ok {
                never.push(format!("{code} by {op:?} ({place})"));
            }
        }
    }
    assert!(
        never.is_empty(),
        "reported, never passed:\n{}",
        never.join("\n")
    );
}

/// Diagnostics over `env`'s store, with its bus's reporting route ending there.
fn diagnostics(env: &TestEnv, clock: &Arc<dyn Clock>) -> (Arc<Diagnostics>, Arc<EventBus>) {
    let bus = Arc::new(EventBus::new(clock.clone()));
    let d = Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        bus.clone(),
        DiagnosticsSources::default(),
        DiagnosticsStore::open(&env.env.local_dir().join(STORE_FILE), clock.clone()),
    );
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    (d, bus)
}

fn no_fatal() -> Arc<dyn Fn(&str) + Send + Sync> {
    Arc::new(|what: &str| panic!("unexpected fatal report: {what}"))
}

/// `rel` under `root`.
fn at(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, c| p.join(c))
}

/// A copy of the fixture workspace.
fn fixture(env: &TestEnv, name: &str) -> WorkspaceRef {
    let path = std::fs::canonicalize(env.copy_fixture_workspace(name)).unwrap();
    let text = path.to_string_lossy().into_owned();
    let path = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text));
    WorkspaceRef {
        id: Env::workspace_hash(&path),
        path,
    }
}

/// A manifest that is repaired is read well by each operation that couldn't: its claimed
/// finding is verified once each has read it 5 times.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-114
async fn a_repaired_manifest_closes_its_finding() {
    let env = TestEnv::new();
    let clock: Arc<dyn Clock> = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    let ws = fixture(&env, "manifest");
    let db = env.root().join("local-ws").join("state.db");
    let state = Arc::new(StateDb::open(&db, StateScope::Workspace, no_fatal()).unwrap());
    let sink = bus.diagnostics_sink().at(PlaceComponent::Workspace, &ws.id);
    let store = Store::new(
        ws.path.clone(),
        state,
        FailPoints::none(),
        clock,
        Arc::new(SeqIds::new()),
        Arc::new(SystemProbe),
    )
    .with_machine("testmachine")
    .with_diagnostics(sink);
    let manifest = at(&ws.path, &format!("{ASSET}/chr_paper_crane.manifest.json"));
    let good = std::fs::read(&manifest).unwrap();
    write_file(&manifest, b"{ not json");
    store.orphans().await.unwrap();
    let place = Place::new(Component::Workspace, &ws.id);
    let id = finding_id(codes::MANIFEST_NEEDS_REPAIR.code, &place);
    d.mark_fixed(&id).unwrap();

    write_file(&manifest, &good);
    for _ in 1..GOOD_RUNS {
        store.orphans().await.unwrap();
        // Another reader's good runs aren't the scan's.
        store
            .versions("sketchbook", "chr_paper_crane")
            .await
            .unwrap();
    }
    assert_eq!(d.finding(&id).unwrap().finding.state, State::Verifying);
    store.orphans().await.unwrap();
    assert_eq!(d.finding(&id).unwrap().finding.state, State::VerifiedFixed);
}

/// Opens `path` the way another program can: with `DELETE` access and every share mode.
#[allow(clippy::disallowed_methods)]
fn open_with_delete_access(path: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    std::fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(0x7) // read, write and delete
        .open(path)
        .expect("the outside handle")
}

/// Removes the folder `dir`, as a person would in Explorer.
#[allow(clippy::disallowed_methods)]
fn remove_outside(dir: &Path) {
    std::fs::remove_dir_all(dir).unwrap();
}

/// A workspace's next open tells what the one before it couldn't, claimed or not: its lock
/// taken closes `workspace.read_only`, and a read-write open that lists no orphan closes its
/// `store.orphan`, but only when it looked at every asset.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-114, CORE-038
async fn a_healthy_open_closes_the_opens_findings() {
    let env = TestEnv::new();
    let clock: Arc<dyn Clock> = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    let hub = WorkspaceHub::new(
        env.env.clone(),
        Arc::new(StateRegistry::open(&env.env, no_fatal()).unwrap()),
        bus,
        clock,
        Arc::new(SeqIds::new()),
        FailPoints::none(),
        Arc::new(SystemProbe),
        lil_core::watch::WatchConfig::default(),
    );
    let ws = fixture(&env, "open");
    let place = Place::new(Component::Workspace, &ws.id);
    let id = |code: &CodeSpec| finding_id(code.code, &place);
    let state = |code: &CodeSpec| d.finding(&id(code)).map(|f| f.finding.state);
    let open = async || {
        let open = tokio::time::timeout(Duration::from_secs(30), hub.open(&ws))
            .await
            .expect("the open")
            .expect("the open");
        let access = open.access;
        drop(open);
        hub.close(&ws.id).await;
        access
    };

    write_file(
        &at(&ws.path, &format!("{STRAY}/left.png")),
        b"left by a crash",
    );
    assert_eq!(open().await, Access::ReadWrite);
    assert_eq!(state(&codes::STORE_ORPHAN), Some(State::New));

    let outside = open_with_delete_access(&at(&ws.path, ".lilith/core.lock"));
    assert_eq!(open().await, Access::ReadOnly);
    drop(outside);
    assert_eq!(state(&codes::STORE_ORPHAN), Some(State::New), "still there");

    // The asset's manifest can't be read: the open can't say whether its folder is an orphan.
    let manifest = at(&ws.path, &format!("{ASSET}/chr_paper_crane.manifest.json"));
    let good = std::fs::read(&manifest).unwrap();
    write_file(&manifest, b"{ not json");
    assert_eq!(open().await, Access::ReadWrite);
    assert_eq!(
        state(&codes::WORKSPACE_READ_ONLY),
        Some(State::VerifiedFixed)
    );
    assert_eq!(
        state(&codes::STORE_ORPHAN),
        Some(State::New),
        "not looked at"
    );

    write_file(&manifest, &good);
    remove_outside(&at(&ws.path, STRAY));
    assert_eq!(open().await, Access::ReadWrite);
    assert_eq!(state(&codes::STORE_ORPHAN), Some(State::VerifiedFixed));
}
