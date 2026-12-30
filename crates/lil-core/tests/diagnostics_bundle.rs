//! The better bundle (QA-084, QA-117, QA-120, ARCH-121; PDF-R17; Appendix M "Bundles and the
//! redaction preview"): Diagnostics' health first, a bundle made from a finding (its
//! occurrences one by one, each with its environment record, what changed and the known issue
//! it matches, and every process's logs of their time across day files), the shareable and
//! full forms of a job, and the preview that writes nothing outside the diagnostics folder until
//! it is saved, and that discard removes.
//!
//! The shareable bundle's privacy: every source the bundle reads holds a fixture profile path
//! (`…\Users\Fake\Fake User`, a real folder under the test root so Windows gives it an 8.3
//! short form) and none of it reaches the bundle; a confirmation and an event-log row holding
//! the stale git lock's outside paths never enter it. `Diagnostics` runs in process with a fake
//! clock for the content tests, and the tools through a real test-channel core for the job,
//! preview, save and discard tests. Wall-clock durations are failure deadlines only (QA-031).

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use futures_util::future::BoxFuture;
use lil_core::confirm::{
    Confirm, ConfirmRequest, ListState, McpConfirmation, NoNotificationPath, UiPresence,
};
use lil_core::diagnostics::envrecord::{EnvInputs, EnvRecord};
use lil_core::diagnostics::{
    Component, Diagnostics, DiagnosticsSources, FULL_WARNING, Form, LOG_TAIL_BYTES, PREVIEW_KEEP,
    Place, STORE_FILE, Store, finding_id,
};
use lil_core::engines::Engines;
use lil_core::engines::tools::EnginesSlot;
use lil_core::events::span::Span;
use lil_core::events::{EventBus, Op, PlaceComponent, Reporter};
use lil_core::jobs::Jobs;
use lil_core::meter::{UsageCtx, UsageDraft, UsageSink};
use lil_core::session::Session;
use lil_core::state::StateRegistry;
use lil_core::store::FailPoints;
use lil_core::telemetry::{HwSources, PowerSettings, Telemetry, TickMode};
use lil_core::transport::ConnObserver;
use lil_core::workspace::WorkspaceHub;
use lil_platform::fs::SystemProbe;
use lil_platform::hw::{SysSample, SysSource};
use lil_platform::sockets::OsSockets;
use lil_platform::{Channel, Clock, Env, IdSource, Roots};
use lil_protocol::{CallerKind, Cover, SpanKind, codes};
use lil_testkit::files::write_file;
use lil_testkit::{CoreFixture, FakeClock, RawPipe, SeqIds, TestEnv};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

/// A failure deadline only, never a measurement (QA-031).
const DEADLINE: Duration = Duration::from_secs(60);

/// The fake clock's start, 2027-01-15T08:00:00Z, and the next midnight (UTC).
const START_SECS: i64 = 1_800_000_000;
const MIDNIGHT_SECS: i64 = 1_800_057_600;

/// The stale git lock's outside paths, which only its confirmation holds (Appendix M
/// `remove_stale_lock`).
const UNC_LOCK: &str = r"\\srv\home$\someone\repo.git\index.lock";
const DRIVE_LOCK: &str = r"D:\Projects\Secret.git\index.lock";

// ---------------------------------------------------------------------------------------------
// Helpers.
// ---------------------------------------------------------------------------------------------

/// Diagnostics over `env`'s store, its bus's events kept there too.
fn diagnostics_on(env: &Env, clock: &Arc<FakeClock>) -> (Arc<Diagnostics>, Arc<EventBus>) {
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let bus = Arc::new(EventBus::new(dyn_clock.clone()));
    let d = Diagnostics::new(
        env.clone(),
        dyn_clock.clone(),
        bus.clone(),
        DiagnosticsSources::default(),
        Store::open(&env.local_dir().join(STORE_FILE), dyn_clock),
    );
    bus.set_sink(d.store().event_sink());
    (d, bus)
}

/// Every entry of the zip at `path`, in order, as text.
fn entries(path: &Path) -> Vec<(String, String)> {
    let file = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut zip = zip::ZipArchive::new(file).unwrap_or_else(|e| panic!("not a zip: {e}"));
    let mut found = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).unwrap();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        found.push((
            entry.name().expect("a UTF-8 entry name").into_owned(),
            String::from_utf8_lossy(&bytes).into_owned(),
        ));
    }
    found
}

/// [`entries`] by name.
fn by_name(path: &Path) -> BTreeMap<String, String> {
    entries(path).into_iter().collect()
}

/// `date`'s log line at `time` (UTC) saying `message`, as `tracing` writes it.
fn log_line(date: &str, time: &str, message: &str) -> String {
    format!(
        "{}\n",
        json!({"timestamp": format!("{date}T{time}.000000Z"), "level": "INFO",
               "fields": {"message": message}})
    )
}

/// Opens run `key` of `kind` now, in a span of its own, and takes its record; the span.
async fn open_run(d: &Diagnostics, bus: &EventBus, kind: &str, key: &str) -> Arc<Span> {
    let span = bus.open_span(SpanKind::Internal, Vec::new());
    span.clone()
        .scope(async {
            d.run_opened(kind, key);
            d.run_recorded(kind, key, None).await;
        })
        .await;
    span
}

/// A `cli` session of `env`'s core.
fn session(env: &TestEnv) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({ "workspace": "none" }));
    assert_eq!(hello["result"]["status"], "ok", "hello: {hello}");
    pipe
}

/// Waits until job `id` has finished; returns its summary.
fn wait_done(pipe: &mut RawPipe, id: &str) -> Value {
    let until = Instant::now() + DEADLINE;
    loop {
        let waited = pipe.tool_ok("job.wait", json!({"job_id": id, "timeout_s": 5}), None);
        if waited["done"] == true {
            return waited["job"].clone();
        }
        assert!(Instant::now() < until, "job {id} did not finish: {waited}");
    }
}

/// A failed `test.job` whose arguments hold `canary`; its id.
fn failed_job(pipe: &mut RawPipe, canary: &str, key: &str) -> String {
    let submitted = pipe.tool_ok(
        "test.job",
        json!({"lane": "cpu", "fail": "final", "phases": [canary]}),
        Some(key),
    );
    let id = submitted["job"]["job_id"].as_str().unwrap().to_string();
    assert_eq!(wait_done(pipe, &id)["status"], "failed");
    id
}

/// A result's `path`.
fn path_of(result: &Value) -> PathBuf {
    PathBuf::from(
        result["path"]
            .as_str()
            .unwrap_or_else(|| panic!("no path: {result}")),
    )
}

/// Every file under `dir` with its length and modification time.
fn tree(dir: &Path) -> BTreeMap<PathBuf, (u64, SystemTime)> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            found.extend(tree(&path));
        } else {
            found.insert(path, (meta.len(), meta.modified().unwrap()));
        }
    }
    found
}

/// Whether `path` is under `dir`, whatever the case or a `\\?\` prefix.
fn is_under(path: &Path, dir: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_start_matches(r"\\?\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    norm(path).starts_with(&format!("{}\\", norm(dir)))
}

// ---------------------------------------------------------------------------------------------
// The content of a bundle, in process.
// ---------------------------------------------------------------------------------------------

/// QA-117, Appendix M "Diagnostics watches itself": Diagnostics' own health is the first file
/// of every bundle, the written one and the preview's.
#[tokio::test] // spec: QA-117, QA-120
async fn health_is_first_in_the_bundle() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, events) = diagnostics_on(&env.env, &clock);
    let ctx = common::ctx(&env, CallerKind::Cli, &events);

    let written = d.bundle(&ctx, None, None).await.unwrap();
    assert_eq!(written.files[0], "health.json", "{:?}", written.files);
    let found = entries(Path::new(&written.path));
    assert_eq!(found[0].0, "health.json");
    let health: Value = serde_json::from_str(&found[0].1).unwrap();
    for key in [
        "dropped",
        "unknown_kinds",
        "store_write_failures",
        "store_bytes",
        "heartbeats",
        "clock_jumps",
        "store",
    ] {
        assert!(health.get(key).is_some(), "{key}: {health}");
    }

    let preview = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    assert_eq!(preview.files[0].name, "health.json", "{preview:?}");
}

/// QA-105: the log lines of an open finding's time outlast the logs' own day files, for every
/// process, and the finding's bundle reads them, redacted as the logs are. Once no such finding
/// needs them they go. A bundle whose finding's logs are gone says of which occurrences.
#[tokio::test] // spec: QA-105, QA-120
async fn an_incidents_log_lines_outlast_the_day_files() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, events) = diagnostics_on(&env.env, &clock);
    let ctx = common::ctx(&env, CallerKind::Cli, &events);
    let code = &codes::COMFYUI_UNREACHABLE;
    let place = |subject: &str| Place::new(Component::Engine, subject);
    let id = |subject: &str| finding_id(code.code, &place(subject));
    // At 08:00 of the first day, and at 08:00 of the next.
    d.report(code, place("comfyui"), "first", Value::Null);
    clock.advance(Duration::from_secs(24 * 3600));
    d.report(code, place("other"), "second", Value::Null);
    d.store().flush();

    let logs = env.env.logs_dir();
    let write = |process: &str, day: &str, text: &str| {
        write_file(&logs.join(format!("{process}.{day}.log")), text.as_bytes());
    };
    let day = "2027-01-15";
    let lines = |name: &str| {
        format!(
            "{}{}{}",
            log_line(day, "07:49:00", &format!("early-{name}")),
            log_line(
                day,
                "08:05:00",
                &format!(r"in-{name} at C:\Users\Fake\a.txt")
            ),
            log_line(day, "08:11:00", &format!("late-{name}")),
        )
    };
    for process in ["lil-core", "lil-image"] {
        write(process, day, &lines(process));
        // The seven newer days each has written since; the second finding's day is among them.
        for n in 16..=22 {
            write(process, &format!("2027-01-{n}"), "");
        }
    }
    // As the core does by itself; then the day files go, as after 14 newer ones.
    clock.advance(Duration::from_secs(2 * 24 * 3600));
    d.keep_incident_logs();
    #[allow(clippy::disallowed_methods)]
    std::fs::remove_dir_all(&logs).unwrap();

    let kept = d.bundle(&ctx, None, Some(&id("comfyui"))).await.unwrap();
    let found = by_name(Path::new(&kept.path));
    for process in ["lil-core", "lil-image"] {
        let text = &found[&format!("logs/{process}.{day}.log")];
        assert!(text.contains(&format!("in-{process} at")), "{text}");
        assert!(!text.contains("early") && !text.contains("late"), "{text}");
        assert!(!text.contains("Fake"), "redacted: {text}");
    }
    let entry: Value = serde_json::from_str(&found["finding.json"]).unwrap();
    assert!(entry.get("logs_not_kept").is_none(), "{entry}");

    let gone = d.bundle(&ctx, None, Some(&id("other"))).await.unwrap();
    let found = by_name(Path::new(&gone.path));
    let entry: Value = serde_json::from_str(&found["finding.json"]).unwrap();
    assert_eq!(
        entry["logs_not_kept"],
        json!([entry["occurrences"][0]["at"]])
    );

    // Neither finding is open any more: nothing is kept for them.
    for subject in ["comfyui", "other"] {
        d.dismiss(&id(subject)).unwrap();
    }
    d.store().flush();
    d.keep_incident_logs();
    let folder = env.env.local_dir().join("diagnostics-logs");
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 0);
}

/// QA-105, QA-120: a day already kept for one finding gets the lines of another that comes back
/// while the day's log is still there. One that comes back later says its lines are gone, though
/// the day is kept for the others and an app that is seldom used still has its own log of it.
#[tokio::test] // spec: QA-105, QA-120
async fn a_kept_day_gets_the_lines_of_a_finding_that_comes_back() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, events) = diagnostics_on(&env.env, &clock);
    let ctx = common::ctx(&env, CallerKind::Cli, &events);
    let report = |subject: &str| {
        let place = Place::new(Component::Engine, subject);
        d.report(&codes::COMFYUI_UNREACHABLE, place, "it failed", Value::Null);
        d.store().flush();
    };
    let id = |subject: &str| {
        let place = Place::new(Component::Engine, subject);
        finding_id(codes::COMFYUI_UNREACHABLE.code, &place)
    };
    // One at 08:00, one at 10:00 and one at 12:00; only the first stays open.
    for subject in ["stays", "back", "late"] {
        report(subject);
        clock.advance(Duration::from_secs(2 * 3600));
    }
    d.dismiss(&id("back")).unwrap();
    d.dismiss(&id("late")).unwrap();
    d.store().flush();
    let day = "2027-01-15";
    let log = |process: &str, day: &str| env.env.logs_dir().join(format!("{process}.{day}.log"));
    let lines = [("08", "stays"), ("10", "back"), ("12", "late")]
        .map(|(hour, name)| log_line(day, &format!("{hour}:05:00"), &format!("in-{name}")));
    write_file(&log("lil-core", day), lines.concat().as_bytes());
    write_file(&log("lil-image", day), b"");
    for n in 16..=22 {
        write_file(&log("lil-core", &format!("2027-01-{n}")), b"");
    }
    clock.advance(Duration::from_secs(2 * 24 * 3600));
    d.keep_incident_logs();
    report("back");
    d.keep_incident_logs();
    #[allow(clippy::disallowed_methods)]
    std::fs::remove_file(log("lil-core", day)).unwrap();
    report("late");
    d.keep_incident_logs();

    for (subject, there) in [("stays", true), ("back", true), ("late", false)] {
        let made = d.bundle(&ctx, None, Some(&id(subject))).await.unwrap();
        let found = by_name(Path::new(&made.path));
        let text = &found[&format!("logs/lil-core.{day}.log")];
        assert_eq!(
            text.contains(&format!("in-{subject}")),
            there,
            "{subject}: {text}"
        );
        let entry: Value = serde_json::from_str(&found["finding.json"]).unwrap();
        let gone = entry["logs_not_kept"].as_array().cloned();
        let first_gone = gone.unwrap_or_default().iter().any(|at| {
            let at = at.as_str().unwrap_or_default();
            at.starts_with(day)
        });
        assert_eq!(first_gone, !there, "{subject}: {entry}");
    }
}

/// QA-120 "The incident's time": a bundle made from a finding holds every process's log lines
/// within 10 minutes of one of its occurrences, from every day file that time covers (here
/// two, across midnight), and no other line or file: not the day before, not the newest file
/// when its time is past. A line without a time goes with the line before it.
#[tokio::test] // spec: QA-120
async fn bundle_from_a_finding_holds_logs_of_its_time_across_day_files() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, events) = diagnostics_on(&env.env, &clock);
    let ctx = common::ctx(&env, CallerKind::Cli, &events);
    let place = Place::new(Component::Engine, "comfyui");
    let id = finding_id(codes::COMFYUI_UNREACHABLE.code, &place);

    // Occurrences at 23:55 and, the next day, 00:03.
    clock.advance(Duration::from_secs(
        (MIDNIGHT_SECS - 5 * 60 - START_SECS) as u64,
    ));
    d.report(
        &codes::COMFYUI_UNREACHABLE,
        place.clone(),
        "first",
        Value::Null,
    );
    clock.advance(Duration::from_secs(8 * 60));
    d.report(&codes::COMFYUI_UNREACHABLE, place, "second", Value::Null);

    let logs = env.env.logs_dir();
    let (day1, day2) = ("2027-01-15", "2027-01-16");
    write_file(
        &logs.join(format!("lil-core.{day1}.log")),
        format!(
            "{}{}a continuation without a time\n",
            log_line(day1, "23:40:00", "out-early"),
            log_line(day1, "23:50:00", "in-core-1"),
        )
        .as_bytes(),
    );
    write_file(
        &logs.join(format!("lil-core.{day2}.log")),
        format!(
            "{}{}",
            log_line(day2, "00:05:00", "in-core-2"),
            log_line(day2, "00:30:00", "out-late"),
        )
        .as_bytes(),
    );
    write_file(
        &logs.join(format!("lil.{day2}.log")),
        format!(
            "{}{}",
            log_line(day2, "00:12:59", "in-app"),
            log_line(day2, "00:13:30", "out-app"),
        )
        .as_bytes(),
    );
    write_file(
        &logs.join("lil-core.2027-01-14.log"),
        log_line("2027-01-14", "23:58:00", "out-day-before").as_bytes(),
    );
    write_file(
        &logs.join("lil.2027-01-17.log"),
        log_line("2027-01-17", "09:00:00", "out-newest").as_bytes(),
    );

    let result = d.bundle(&ctx, None, Some(&id)).await.unwrap();
    let logs: Vec<&String> = result
        .files
        .iter()
        .filter(|f| f.starts_with("logs/"))
        .collect();
    assert_eq!(
        logs,
        [
            "logs/lil-core.2027-01-15.log",
            "logs/lil-core.2027-01-16.log",
            "logs/lil.2027-01-16.log",
        ],
        "{:?}",
        result.files
    );
    let found = by_name(Path::new(&result.path));
    let text: String = logs.iter().map(|l| found[*l].as_str()).collect();
    for kept in [
        "in-core-1",
        "a continuation without a time",
        "in-core-2",
        "in-app",
    ] {
        assert!(text.contains(kept), "{kept} is missing:\n{text}");
    }
    for left in [
        "out-early",
        "out-late",
        "out-app",
        "out-day-before",
        "out-newest",
    ] {
        assert!(!text.contains(left), "{left} is in:\n{text}");
    }

    // Without a finding, the newest file of each process, whatever its time.
    let plain = d.bundle(&ctx, None, None).await.unwrap();
    let plain_logs: Vec<&String> = plain
        .files
        .iter()
        .filter(|f| f.starts_with("logs/"))
        .collect();
    assert_eq!(
        plain_logs,
        ["logs/lil-core.2027-01-16.log", "logs/lil.2027-01-17.log"]
    );

    // A finding Diagnostics doesn't hold is diagnostics.finding_unknown.
    let unknown = d.bundle(&ctx, None, Some("F-000000")).await.unwrap_err();
    assert_eq!(unknown.code, "diagnostics.finding_unknown", "{unknown:?}");
}

/// An environment record whose ComfyUI's PyTorch is `pytorch`.
fn record_with_torch(pytorch: &str) -> EnvRecord {
    EnvRecord::of(&EnvInputs {
        suite_version: "0.1.0".into(),
        capture: Some(json!({
            "system_stats": {"system": {"pytorch_version": pytorch}},
            "driver": "581.57",
            "comfyui": "0.3.60",
            "nodes": [],
            "captured": "2027-01-15T08:00:00Z",
        })),
        suite_toml: Some("[caps]\nmonthly = 40\n".into()),
        hash_key: [1; 32],
        ..EnvInputs::default()
    })
}

/// QA-120 "Each occurrence": `finding.json` holds the finding's occurrences one by one, each
/// with its environment record, its "what changed" (its record against the record of the run
/// the finding's comparison names) and the known issue its record matches; here the first
/// happened in a job's run whose setting changed and matches none, the second under a record
/// with a PyTorch built for CUDA 12.8 that matches KI-1.
#[tokio::test] // spec: QA-120, QA-110, QA-119
async fn bundle_holds_each_occurrence_with_env_record_diff_and_known_issue() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&env.env, &clock);
    let ctx = common::ctx(&env, CallerKind::Cli, &bus);
    let place = Place::new(Component::Engine, "comfyui");
    let id = finding_id(codes::CHECK_TORCH_BUILD.code, &place);
    let job = "job:test.job";

    env.suite_toml_set("[caps]\nmonthly = 10\n");
    clock.advance(Duration::from_secs(60));
    open_run(&d, &bus, job, "j1").await;
    d.run_closed(job, "j1", true);
    env.suite_toml_set("[caps]\nmonthly = 20\n");
    clock.advance(Duration::from_secs(60));
    let run = open_run(&d, &bus, job, "j2").await;
    run.enter(|| {
        d.report(
            &codes::CHECK_TORCH_BUILD,
            place.clone(),
            "first",
            Value::Null,
        );
    });
    d.run_closed(job, "j2", false);
    clock.advance(Duration::from_secs(60));
    let cuda12 = record_with_torch("2.7.0+cu128");
    d.keep_record(&cuda12);
    d.report(&codes::CHECK_TORCH_BUILD, place, "second", Value::Null);

    let result = d.bundle(&ctx, None, Some(&id)).await.unwrap();
    let found = by_name(Path::new(&result.path));
    let entry: Value = serde_json::from_str(
        found
            .get("finding.json")
            .unwrap_or_else(|| panic!("{:?}", result.files)),
    )
    .unwrap();
    assert_eq!(entry["finding"]["id"], id.as_str(), "{entry}");
    // The run compared against is named by a short hash of its key, which survives the
    // redaction and names nothing: no `key`, no job id.
    let against = &entry["what_changed"]["against"];
    let mut keys: Vec<&str> = against
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["ended", "kind", "run"], "{entry}");
    assert_eq!(against["kind"], job, "{entry}");
    let digest = Sha256::digest(b"j1");
    let run: String = digest[..6].iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(against["run"], run.as_str(), "{entry}");
    let shown = against.to_string();
    assert!(
        !shown.contains("<redacted>") && !shown.contains("j1"),
        "{shown}"
    );
    assert_eq!(entry["known_issue"]["id"], "KI-1", "{entry}");
    let occurrences = entry["occurrences"].as_array().unwrap();
    assert_eq!(occurrences.len(), 2, "{entry}");
    let (first, second) = (&occurrences[0], &occurrences[1]);
    assert_eq!(first["message"], "first", "{first}");
    assert_eq!(second["message"], "second", "{second}");

    // The first: the job's record, its setting changed against j1's, no known issue.
    assert!(first["record"]["settings"].is_object(), "{first}");
    assert!(first["record"]["torch"]["cuda"].is_null(), "{first}");
    assert_eq!(
        first["what_changed"]["against"], entry["what_changed"]["against"],
        "{first}"
    );
    assert_eq!(
        first["what_changed"]["fields"],
        json!([{"field": "settings.caps.monthly", "change": "changed"}]),
        "{first}"
    );
    assert!(first["known_issue"].is_null(), "{first}");

    // The second: the CUDA 12.8 record, its own differences, KI-1.
    assert_eq!(second["record"]["torch"]["cuda"], "12.8", "{second}");
    assert_eq!(
        second["what_changed"]["against"], entry["what_changed"]["against"],
        "{second}"
    );
    let fields: Vec<&str> = second["what_changed"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].as_str().unwrap())
        .collect();
    for field in ["torch.cuda", "torch.version", "settings.caps.monthly"] {
        assert!(fields.contains(&field), "{field}: {second}");
    }
    assert_eq!(second["known_issue"]["id"], "KI-1", "{second}");
    assert!(second["known_issue"]["fix"].is_string(), "{second}");
}

/// The fixture profile, a real folder `<root>\Users\Fake\<leaf>` (so Windows gives it its 8.3
/// short form), and an `Env` on `t`'s roots whose user-profile folder it is.
fn fake_profile_env(t: &TestEnv, leaf: &str) -> (Env, PathBuf) {
    let profile = t.root().join("Users").join("Fake").join(leaf);
    write_file(&profile.join("marker"), b"");
    (env_with_profile(t, &profile), profile)
}

/// An `Env` on `t`'s roots whose user-profile folder is `profile`, spelled as given.
fn env_with_profile(t: &TestEnv, profile: &Path) -> Env {
    let Channel::Test(id) = t.env.channel().clone() else {
        unreachable!("a test channel")
    };
    let roots = Roots {
        roaming: t.root().join("roaming"),
        local: t.root().join("local"),
        user_profile: profile.to_path_buf(),
    };
    Env::with_roots(
        Channel::Test(id),
        roots,
        lil_platform::process_env::TEST_PIPE_SID.to_string(),
    )
}

/// Fills the sources a bundle from a finding reads that a test can write with `paths`, each on
/// its own, as `d` on `env` with `clock` reads them: `suite.toml` (one line each), an error
/// message (one error each, the path at its end), the finding's occurrences (one each, a
/// second apart, the path at the message's end and in its data), the environment record the
/// occurrences run under, and the log lines of their time (one each, the path at its end).
/// The finding's id.
fn plant(env: &Env, t: &TestEnv, d: &Diagnostics, clock: &FakeClock, paths: &[String]) -> String {
    let notes: String = paths
        .iter()
        .enumerate()
        .map(|(i, p)| format!("note{i} = {}\n", toml_string(p)))
        .collect();
    t.suite_toml_set(&format!("[bundle_test]\n{notes}"));
    d.keep_record(&EnvRecord::of(&EnvInputs {
        suite_version: "0.1.0".into(),
        git: Some(paths.join("\n")),
        capture: Some(json!({"nodes": [{"name": "sample-romeo-nodes", "git_rev": "0123abc"}]})),
        hash_key: [1; 32],
        ..EnvInputs::default()
    }));
    let place = Place::new(Component::Engine, "comfyui");
    let mut lines = BTreeMap::<String, String>::new();
    for (i, path) in paths.iter().enumerate() {
        d.record_error(
            &format!("x.planted_{i}"),
            Some("x.tool"),
            &format!("failed at {path}"),
            1,
        );
        d.report(
            &codes::COMFYUI_UNREACHABLE,
            place.clone(),
            &format!("could not read {path}"),
            json!({"path": path}),
        );
        let secs = clock
            .utc_now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let date = lil_schema::time::date(secs);
        let time = &lil_schema::time::rfc3339(secs)[11..19];
        lines.entry(date.clone()).or_default().push_str(&log_line(
            &date,
            time,
            &format!("opened {path}"),
        ));
        clock.advance(Duration::from_secs(1));
    }
    for (date, text) in lines {
        write_file(
            &env.logs_dir().join(format!("lil-core.{date}.log")),
            text.as_bytes(),
        );
    }
    finding_id(codes::COMFYUI_UNREACHABLE.code, &place)
}

/// `s` as a TOML basic string.
fn toml_string(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}

/// Every text of the zip at `path`, names included, as one string.
fn all_text(path: &Path) -> String {
    entries(path)
        .into_iter()
        .map(|(name, text)| format!("== {name}\n{text}\n"))
        .collect()
}

/// A Ui session of app `app`.
fn app_session(app: &str) -> Session {
    Session {
        id: "s_app".into(),
        caller: CallerKind::Ui(app.into()),
        non_interactive: false,
        workspace: None,
        capabilities: lil_protocol::CAPABILITIES
            .iter()
            .map(|c| (*c).to_string())
            .collect(),
        client_pid: 1,
        profile_id: None,
    }
}

/// A computer whose one network adapter and one volume are named by `names`.
struct NamedSys(Vec<String>);

impl SysSource for NamedSys {
    fn sample(&mut self, _tracked: &[u32], disks: bool) -> SysSample {
        SysSample {
            net: self.0.iter().map(|n| (n.clone(), 1, 1)).collect(),
            disks: if disks {
                self.0.iter().map(|n| (n.clone(), 100)).collect()
            } else {
                Vec::new()
            },
            ..SysSample::default()
        }
    }
}

/// No usage is kept.
struct NoUsage;

impl UsageSink for NoUsage {
    fn record<'a>(&'a self, _: UsageDraft, _: UsageCtx) -> BoxFuture<'a, ()> {
        Box::pin(std::future::ready(()))
    }
}

/// The hardware and the engines of `env`, for a bundle's `hardware.json` and `engines.json`:
/// a manual telemetry whose network adapter and volume are named by `names`, sampled once,
/// and the engines over `env`'s state, whose ComfyUI capture names `names` too (as its folder,
/// its Python and a node pack's folder).
async fn sources_naming(
    env: &Env,
    clock: &Arc<FakeClock>,
    bus: &Arc<EventBus>,
    names: &[String],
) -> (DiagnosticsSources, Arc<StateRegistry>) {
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let telemetry = Telemetry::start(
        HwSources {
            sys: Box::new(NamedSys(names.to_vec())),
            ..HwSources::none()
        },
        env.local_dir().join("telemetry.db"),
        dyn_clock.clone(),
        PowerSettings::default(),
        bus.clone(),
        TickMode::Manual,
    );
    let sampled = serde_json::to_string(&telemetry.tick(1).await).unwrap();
    assert!(
        sampled.contains(&names[0].replace('\\', "\\\\")),
        "{sampled}"
    );
    let states = Arc::new(
        StateRegistry::open(
            env,
            Arc::new(|what: &str| panic!("unexpected fatal report: {what}")),
        )
        .expect("the suite state.db"),
    );
    let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
    let hub = WorkspaceHub::new(
        env.clone(),
        states.clone(),
        bus.clone(),
        dyn_clock.clone(),
        ids.clone(),
        FailPoints::none(),
        Arc::new(SystemProbe),
        lil_core::watch::WatchConfig::default(),
    );
    let jobs = Jobs::new(
        states.clone(),
        hub,
        bus.clone(),
        dyn_clock.clone(),
        ids,
        FailPoints::none(),
    );
    let engines = Engines::new(
        env.clone(),
        jobs,
        telemetry.clone(),
        bus.clone(),
        dyn_clock,
        FailPoints::none(),
        Arc::new(NoUsage),
        Arc::new(OsSockets),
    );
    let capture = json!({
        "captured": "2027-01-15T08:00:00Z",
        "comfyui": "0.3.60",
        "root": names,
        "python": names,
        "nodes": [{"name": "pack", "folder": names}],
    });
    let conn = Connection::open(env.suite_state_db()).unwrap();
    conn.execute(
        "INSERT INTO engine_captures (engine, captured_utc, capture) VALUES ('comfyui', ?1, ?2)",
        rusqlite::params!["2027-01-15T08:00:00Z", capture.to_string()],
    )
    .unwrap();
    let slot: EnginesSlot = Arc::new(OnceLock::new());
    let _ = slot.set(engines);
    (
        DiagnosticsSources {
            telemetry: Some(telemetry),
            engines: Some(slot),
            ..DiagnosticsSources::default()
        },
        states,
    )
}

/// Diagnostics over `env`'s store with `sources`, its bus's events kept there too.
fn diagnostics_with(
    env: &Env,
    clock: &Arc<FakeClock>,
    bus: &Arc<EventBus>,
    sources: DiagnosticsSources,
) -> Arc<Diagnostics> {
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let d = Diagnostics::new(
        env.clone(),
        dyn_clock.clone(),
        bus.clone(),
        sources,
        Store::open(&env.local_dir().join(STORE_FILE), dyn_clock),
    );
    bus.set_sink(d.store().event_sink());
    d
}

/// One funnel (ARCH-121, QA-084): every source the shareable bundle reads holds the fixture
/// profile path, long and 8.3 short, or its account name, and none of it (the folder, the
/// account name `Fake User`, the short name) reaches any file: each passes through the one
/// redaction. The sources: `health.json` (an app detector's heartbeat), `versions.json` (an
/// app's name and build id from its hello), `suite.toml`, `errors.json`, `hardware.json` (a
/// network adapter and a volume), `engines.json` (ComfyUI's capture: its folder, its Python, a
/// node pack's folder), `finding.json` (the occurrences' messages, data and environment
/// record) and the logs, by their lines and their file names. A log's file name holds only
/// letters, digits, `-` and `_`, so it can't hold `Fake User` (a space) or the short name (a
/// `~`): a second profile, `Fakeuser`, names a log file. No confirmation and no event-log row
/// enter the bundle: a confirmation whose arguments hold the stale git lock's outside paths,
/// and an event that holds them, are kept where they are and never in the bundle, so neither
/// `someone` nor `Secret` is in it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-121, QA-084, QA-120
async fn shareable_bundle_holds_no_profile_path_confirmation_or_event_log() {
    let t = TestEnv::new();
    let (env, profile) = fake_profile_env(&t, "Fake User");
    let short = lil_platform::fs::short_name(&profile).unwrap();
    assert_ne!(
        short.file_name(),
        profile.file_name(),
        "this volume gives {} no 8.3 short name, so the short form can't be tested here: \
         run the test on a volume with 8.3 names (fsutil 8dot3name query)",
        profile.display()
    );
    let clock = FakeClock::new();
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let bus = Arc::new(EventBus::new(dyn_clock.clone()));
    let long_path = profile.join("secret.txt").display().to_string();
    let short_path = short.join("secret.txt").display().to_string();
    let names = vec![
        long_path.clone(),
        short_path.clone(),
        "Fake User".to_string(),
    ];
    let (sources, _states) = sources_naming(&env, &clock, &bus, &names).await;
    let d = diagnostics_with(&env, &clock, &bus, sources);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let id = plant(
        &env,
        &t,
        &d,
        &clock,
        &[long_path.clone(), short_path.clone()],
    );
    // An app named by the account, its build id the path, and its detector's heartbeat.
    d.said_hello(1, &app_session("Fake User"), &long_path);
    bus.app_heartbeats().beat(
        "ui:Fake User",
        &short_path,
        Duration::from_secs(600),
        clock.monotonic(),
        clock.utc_now(),
    );
    let health = serde_json::to_string(&d.health()).unwrap();
    assert!(
        health.contains("Fake User"),
        "the heartbeat was planted: {health}"
    );

    // A confirmation and an event holding the lock's outside paths.
    let states = Arc::new(
        StateRegistry::open(
            &env,
            Arc::new(|what: &str| panic!("unexpected fatal report: {what}")),
        )
        .expect("the suite state.db"),
    );
    let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
    let confirm = Confirm::new(
        states,
        bus.clone(),
        dyn_clock,
        ids,
        UiPresence::new(),
        Arc::new(NoNotificationPath),
        Duration::from_secs(30 * 60),
        McpConfirmation::Core,
        FailPoints::none(),
    );
    confirm.presence().opened();
    confirm
        .request(ConfirmRequest {
            scope: "cli|none".into(),
            idem_key: "k_lock".into(),
            tool: "diagnostics.fix".into(),
            args_hash: "h".into(),
            arguments: json!({"will": format!("Remove {UNC_LOCK} and {DRIVE_LOCK}"),
                              "locks": [UNC_LOCK, DRIVE_LOCK, &long_path]}),
            caller_kind: "cli".into(),
            session_id: "s_cli".into(),
            project: None,
            covers: vec![Cover::Confirm],
            cap: None,
            files: None,
            facts: None,
            facts_sha256: None,
        })
        .await
        .expect("the confirmation");
    let pending = confirm.list(ListState::Pending, 10).await.unwrap();
    assert!(
        pending[0].arguments.to_string().contains("someone"),
        "the confirmation holds the lock: {:?}",
        pending[0].arguments
    );
    bus.publish(
        "test:bundle",
        json!({"kind": "note", "paths": [UNC_LOCK, DRIVE_LOCK, &long_path]}),
    );
    d.store().flush();
    let conn = Connection::open_with_flags(
        env.local_dir().join(STORE_FILE),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let logged: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE data LIKE '%Secret.git%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(logged >= 1, "the event log holds the lock");

    let short_leaf = short.file_name().unwrap().to_string_lossy().to_lowercase();
    for result in [
        d.bundle(&ctx, None, Some(&id)).await.unwrap(),
        d.bundle(&ctx, None, None).await.unwrap(),
    ] {
        let found = by_name(Path::new(&result.path));
        // Each source was planted: its file shows the replacement.
        for name in [
            "health.json",
            "versions.json",
            "suite.toml",
            "errors.json",
            "hardware.json",
            "engines.json",
        ] {
            let text = found.get(name).unwrap_or_else(|| panic!("no {name}"));
            assert!(
                text.contains("%USERPROFILE%")
                    || text.contains("<user>")
                    || text.contains("<path>"),
                "{name} was planted:\n{text}"
            );
        }
        let text = all_text(Path::new(&result.path));
        let lower = text.to_lowercase();
        for gone in [
            long_path.to_lowercase(),
            short_path.to_lowercase(),
            "fake user".to_string(),
            short_leaf.clone(),
            "fakeus~1".to_string(),
            "someone".to_string(),
            "index.lock".to_string(),
        ] {
            assert!(!lower.contains(&gone), "{gone:?} is in the bundle:\n{text}");
        }
        assert!(!text.contains("Secret"), "Secret is in the bundle:\n{text}");
        for name in &result.files {
            assert!(
                !name.contains("confirm") && !name.contains("event"),
                "{name} in {:?}",
                result.files
            );
        }
    }
    let shown = by_name(Path::new(
        &d.bundle(&ctx, None, Some(&id)).await.unwrap().path,
    ));
    assert!(
        shown["finding.json"].contains("%USERPROFILE%") || shown["finding.json"].contains("<path>"),
        "the finding was planted"
    );
    assert!(
        shown.keys().any(|n| n.starts_with("logs/lil-core.")),
        "the logs were planted: {:?}",
        shown.keys()
    );

    // A log file named by an account: its name is replaced, and the account is in no file.
    let t2 = TestEnv::new();
    let (env2, _) = fake_profile_env(&t2, "Fakeuser");
    let (d2, bus2) = diagnostics_on(&env2, &clock);
    let ctx2 = common::ctx(&t2, CallerKind::Cli, &bus2);
    write_file(
        &env2.logs_dir().join("Fakeuser.2027-01-15.log"),
        log_line("2027-01-15", "08:00:00", "a line").as_bytes(),
    );
    let named = d2.bundle(&ctx2, None, None).await.unwrap();
    assert!(
        named
            .files
            .contains(&"logs/redacted-1.2027-01-15.log".to_string()),
        "{:?}",
        named.files
    );
    let text = all_text(Path::new(&named.path)).to_lowercase();
    assert!(
        !text.contains("fakeuser"),
        "the account is in the bundle:\n{text}"
    );
}

/// The shared path rule's cases, and the later "cut when unsure" ones, in neutral words of the same
/// shape: a name in any folder of a path, or after a path's end where it can't be told, is gone
/// from the shareable bundle, from every source a test can write. Each case names the words that
/// must be gone.
#[tokio::test] // spec: ARCH-121, QA-084
async fn shareable_bundle_holds_no_folder_or_user_name_of_any_path() {
    let t = TestEnv::new();
    let (env, _profile) = fake_profile_env(&t, "Fake User");
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let cases: [(&str, &[&str]); 15] = [
        // The stale git lock's outside paths.
        (UNC_LOCK, &["someone"]),
        (DRIVE_LOCK, &["Secret"]),
        // Names within a path, however the path meets the words around it.
        (
            r"cannot open D:\Clients\Sample.Folder Bravo\x.png now",
            &["Sample.Folder", "Bravo"],
        ),
        (
            r"cannot open D:\Clients\Shop's Charlie\x.png",
            &["Shop's", "Charlie"],
        ),
        (
            r"abcC:\Users\Fake\Fake User\Docs\Sample Delta.pdf",
            &["Fake User", "Delta"],
        ),
        (r"Err1D:\Clients\Echo\x.txt", &["Echo"]),
        (
            r"No such file or directory: 'models\\loras\\clients\\Sample Foxtrot\\v2.safetensors'",
            &["Foxtrot"],
        ),
        (
            r"lora_name: 'people/Sample Golf.safetensors' not in ['a.safetensors', 'people\\hotel.safetensors']",
            &["Golf", "hotel"],
        ),
        // Cut when unsure: a name after a path's end that can't be told.
        (r"D:\Clients\Sample, India", &["India"]),
        (r"D:\Clients\sample juliet kilo", &["juliet", "kilo"]),
        (r"models\loras\sample lima v2.safetensors failed", &["lima"]),
        // A one-word last part, a folder, is no file name to keep.
        (r"D:\Clients\November", &["November"]),
        (r"E:\Oscar", &["Oscar"]),
        (r"D:\Clients\Papa\", &["Papa"]),
        (r"not found at D:\Clients\Quebec", &["Quebec"]),
    ];
    let paths: Vec<String> = cases.iter().map(|(p, _)| (*p).to_string()).collect();
    let id = plant(&env, &t, &d, &clock, &paths);
    let result = d.bundle(&ctx, None, Some(&id)).await.unwrap();
    let text = all_text(Path::new(&result.path));
    for (path, words) in cases {
        for word in words {
            assert!(
                !text.contains(word),
                "{word} of {path} is in the bundle:\n{text}"
            );
        }
    }
    // A custom node's folder name goes too; its commit stays.
    assert!(
        !text.contains("romeo"),
        "a node's name is in the bundle:\n{text}"
    );
    assert!(
        text.contains("custom node 1") && text.contains("0123abc"),
        "{text}"
    );
}

/// Both forms of the bundle of finding `id`, saved from one shareable preview: the shareable
/// save's entries by name, then the full save's. The preview lists
/// each file once, and shows each as the shareable save holds it.
async fn both_forms(
    d: &Arc<Diagnostics>,
    ctx: &lil_core::tools::CallCtx,
    id: &str,
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let preview = d
        .bundle_preview(ctx, None, Some(id), Form::Shareable)
        .await
        .unwrap();
    let saved = |form| {
        let d = d.clone();
        let preview = preview.preview.clone();
        async move {
            let saved = d
                .bundle_save("t_form", &preview, Some(form), None)
                .await
                .unwrap();
            by_name(Path::new(&saved.path))
        }
    };
    let (shareable, full) = (saved(Form::Shareable).await, saved(Form::Full).await);
    marks_land_on_replacements(&preview);
    let mut listed: Vec<&str> = preview.files.iter().map(|f| f.name.as_str()).collect();
    listed.sort_unstable();
    assert_eq!(
        listed,
        shareable.keys().map(String::as_str).collect::<Vec<_>>(),
        "the preview lists the shareable form's files, each once"
    );
    for name in listed {
        let shown = std::fs::read_to_string(
            name.split('/')
                .fold(PathBuf::from(&preview.dir), |p, part| p.join(part)),
        )
        .unwrap();
        assert_eq!(shown, shareable[name], "{name} as shown");
    }
    (shareable, full)
}

/// PDF-R17: each mark `index.json` holds of each file of `preview` spans what stands in for a
/// replaced value in the file as shown (a numbered name its label, a path `<path>`, anything
/// else a placeholder), and it counts each file's kinds as the answer does, adding up to its
/// redactions.
fn marks_land_on_replacements(preview: &lil_core::diagnostics::Preview) {
    const PLACEHOLDERS: [&str; 8] = [
        "<crash message left out>",
        "<redacted>",
        "%USERPROFILE%",
        "<user>",
        "<machine>",
        "<sid>",
        "<path>",
        "lil:<link>",
    ];
    let index: Value = serde_json::from_slice(
        &std::fs::read(Path::new(&preview.dir).parent().unwrap().join("index.json")).unwrap(),
    )
    .unwrap();
    for file in &preview.files {
        let text = std::fs::read_to_string(
            file.name
                .split('/')
                .fold(PathBuf::from(&preview.dir), |p, part| p.join(part)),
        )
        .unwrap();
        let indexed = index["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == file.name.as_str())
            .unwrap();
        for m in indexed["marks"].as_array().into_iter().flatten() {
            let at = |key: &str| usize::try_from(m[key].as_u64().unwrap()).unwrap();
            let (start, len) = (at("start"), at("len"));
            let span = text
                .get(start..start + len)
                .unwrap_or_else(|| panic!("{}: {m:?} is outside its text", file.name));
            let label = match m["kind"].as_str().unwrap() {
                "custom_node" => Some("custom node "),
                "model" => Some("model "),
                "inbox_file" => Some("inbox file "),
                "file" => Some("file "),
                "finding" => Some("finding "),
                "project" => Some("project "),
                "asset" => Some("asset "),
                "collection" => Some("collection "),
                _ => None,
            };
            match label {
                Some(label) => assert!(span.starts_with(label), "{}: {m:?} is {span:?}", file.name),
                None => assert!(
                    PLACEHOLDERS.iter().any(|p| span.contains(p)),
                    "{}: {m:?} is {span:?}",
                    file.name
                ),
            }
        }
        let kinds: BTreeMap<String, u32> =
            serde_json::from_value(indexed.get("kinds").cloned().unwrap_or(json!({}))).unwrap();
        assert_eq!(kinds, file.redactions, "{}", file.name);
        assert_eq!(
            kinds.values().sum::<u32>() as u64,
            indexed["redactions"].as_u64().unwrap(),
            "{}: {indexed}",
            file.name
        );
    }
}

/// QA-084, QA-120: where a crash happened stays in both forms, in the finding and in the panic
/// hook's log line, when it is in the suite's own source or a library's, and names no folder of
/// the PC; any other place is cut as a path is. What the crash said is free text: the shareable
/// form leaves it out, counted and marked, in the finding's data and in every log line that
/// holds it; the full form keeps it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-084, QA-120, QA-121
async fn a_crash_keeps_its_place_and_only_the_full_form_what_it_said() {
    const SAID: &str = "no \"end\" to the prompt Sample Secret";
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    clock.advance(Duration::from_secs(
        (MIDNIGHT_SECS + 3600 - START_SECS) as u64,
    ));
    let place = Place::new(Component::Process, "lil-core:index.actor");
    // Each location as the compiler names the file and the hook logs it, as the finding holds
    // it, and what both forms keep of it.
    let cases = [
        (
            r"crates\lil-core\src\index\mod.rs:457:9",
            "crates/lil-core/src/index/mod.rs:457",
            Some("crates/lil-core/src/index/mod.rs:457"),
        ),
        (
            r"C:\Users\Fake\.cargo\registry\src\index.crates.io-0123\tokio-1.0.0\src\lib.rs:12:5",
            "tokio-1.0.0/src/lib.rs:12",
            Some("tokio-1.0.0/src/lib.rs:12"),
        ),
        (
            "/rustc/0123abcd/library/core/src/option.rs:5:1",
            "library/core/src/option.rs:5",
            Some("library/core/src/option.rs:5"),
        ),
        (
            r"C:\Users\Fake\library\Clients\main.rs:3:1",
            r"C:\Users\Fake\library\Clients\main.rs:3",
            None,
        ),
        (
            r"Clients\Sample\main.rs:4:1",
            "Clients/Sample/main.rs:4",
            None,
        ),
    ];
    let mut lines = String::new();
    for (i, (logged, held, _)) in cases.iter().enumerate() {
        d.report(
            &codes::CORE_BUG,
            place.clone(),
            "The index stopped",
            json!({"thread": "index", "panic": SAID, "location": held}),
        );
        for fields in [
            json!({"message": "panic", "location": logged, "panic": SAID}),
            json!({"message": "it ended", "error": format!("task 7 panicked with message {SAID:?}")}),
        ] {
            let line = json!({"timestamp": format!("2027-01-16T01:00:0{i}.000000Z"),
                              "level": "ERROR", "fields": fields});
            lines.push_str(&format!("{line}\n"));
        }
        clock.advance(Duration::from_secs(1));
    }
    let log = "lil-core.2027-01-16.log";
    write_file(&t.env.logs_dir().join(log), lines.as_bytes());
    let id = d.findings(None, None).findings[0].id.clone();
    let (shareable, full) = both_forms(&d, &ctx, &id).await;

    let locations = |found: &BTreeMap<String, String>| -> Vec<String> {
        let finding: Value = serde_json::from_str(&found["finding.json"]).unwrap();
        let held = finding["occurrences"].as_array().unwrap().iter();
        let held = held.map(|o| o["data"]["location"].as_str().unwrap().to_string());
        let logged = found[&format!("logs/{log}")].lines().filter_map(|l| {
            let line: Value = serde_json::from_str(l).unwrap();
            line["fields"]["location"].as_str().map(str::to_string)
        });
        held.chain(logged).collect()
    };
    let kept = locations(&shareable);
    assert_eq!(kept, locations(&full));
    for (i, (logged, _, want)) in cases.iter().enumerate() {
        let column = logged.rsplit_once(':').unwrap().1;
        for (got, end) in [
            (&kept[i], String::new()),
            (&kept[5 + i], format!(":{column}")),
        ] {
            match want {
                Some(want) => assert_eq!(*got, format!("{want}{end}"), "{logged}"),
                None => assert!(got.starts_with("<path>"), "{logged}: {got}"),
            }
        }
    }
    for (form, text) in [("shareable", joined(&shareable)), ("full", joined(&full))] {
        for word in ["Fake", "Clients", "index.crates.io"] {
            assert!(!text.contains(word), "{form}: {word} in {text}");
        }
    }
    let (shared, whole) = (joined(&shareable), joined(&full));
    assert!(!shared.contains("Secret"), "{shared}");
    assert!(!shared.contains("prompt"), "{shared}");
    assert_eq!(
        shared.matches("<crash message left out>").count(),
        15,
        "{shared}"
    );
    assert_eq!(whole.matches("Sample Secret").count(), 15, "{whole}");
}

/// QA-121: a log line cut in mid-string (a write a power loss cut) has no closing quote: what a
/// crash said goes to the line's end, counted and marked, and the lines after it stay.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-120, QA-121
async fn a_log_line_cut_inside_a_crash_message_loses_it_too() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    clock.advance(Duration::from_secs(
        (MIDNIGHT_SECS + 3600 - START_SECS) as u64,
    ));
    d.report(
        &codes::CORE_BUG,
        Place::new(Component::Process, "lil-core:index.actor"),
        "The index stopped",
        json!({}),
    );
    let head = r#"{"timestamp":"2027-01-16T01:00:00.000000Z","level":"ERROR","fields":{"#;
    let at = r#""location":"C:\\Users\\Fake\\Clients\\main.rs:3:1","message":"panic","panic":""#;
    let task = r#""error":"task 7 panicked with message \"#;
    // Cut inside the message (one after an escape), and right after its start.
    let cut = [
        format!(r#"{head}{at}no \"end\" to the Sample Secr"#),
        format!(r#"{head}{at}Sample Secret\"#),
        format!("{head}{at}"),
        format!("{head}{at}S"),
        format!(r#"{head}{task}"Sample Secr"#),
        format!(r#"{head}{task}""#),
    ];
    let whole = r#"{"timestamp":"2027-01-16T01:00:01.000000Z","fields":{"message":"it went on"}}"#;
    let log = "lil-core.2027-01-16.log";
    let lines: String = cut.iter().map(|l| format!("{l}\n{whole}\n")).collect();
    // The last line has no line end either.
    let lines = format!("{lines}{}", cut[0]);
    write_file(&t.env.logs_dir().join(log), lines.as_bytes());
    let id = d.findings(None, None).findings[0].id.clone();
    let (shareable, full) = both_forms(&d, &ctx, &id).await;
    let name = format!("logs/{log}");
    let shared: Vec<&str> = shareable[&name].lines().collect();
    assert_eq!(shared.len(), 13, "{shared:#?}");
    for (i, line) in shared.iter().enumerate() {
        if i % 2 == 0 {
            assert!(line.ends_with("<crash message left out>"), "{line}");
            assert!(!line.contains("Sample") && !line.contains("Fake"), "{line}");
        } else {
            assert_eq!(*line, whole);
        }
    }
    // The full form holds it as the path rule leaves a line that isn't JSON.
    let whole: Vec<&str> = full[&name].lines().collect();
    assert!(whole[6].ends_with(r#""panic":"S"#), "{}", whole[6]);
}

/// The entries of `found` as one text.
fn joined(found: &BTreeMap<String, String>) -> String {
    found
        .iter()
        .map(|(name, text)| format!("== {name}\n{text}\n"))
        .collect()
}

/// Three ComfyUI outputs the
/// Inbox gave up on, in a folder named after a person, two of them differing only in their
/// counters, are three live findings, each at its exact file name. The shareable bundle
/// numbers them (`inbox file 1.png`, `inbox file 2.png`, `inbox file 3.mp4`) in the finding,
/// the messages and the logs, with no part of their names or of the findings' ids (hashes of
/// the names); another file is `file 1`, and the suite's own file keeps its name. The full
/// form keeps the real names. A label stays once its finding is verified fixed.
#[tokio::test] // spec: QA-084, QA-118
async fn file_places_are_real_live_and_numbered_only_in_the_shareable_bundle() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let take = Op::of("inbox.take_output");
    let path = |name: &str| format!(r"D:\Clients\Sample Name\{name}");
    for name in ["ComfyUI_00001_.png", "ComfyUI_00002_.png", "clip.mp4"] {
        Reporter::report(
            &*d,
            &codes::STORE_FILE_UNUSABLE,
            PlaceComponent::File,
            &path(name),
            take,
            &format!("The Inbox gave up on the ComfyUI output {name}: it is locked"),
            json!({}),
        );
    }
    Reporter::report(
        &*d,
        &codes::STORE_FILE_UNUSABLE,
        PlaceComponent::File,
        &path("notes.txt"),
        Op::of("x.read"),
        "notes.txt can't be read",
        json!({}),
    );
    Reporter::report(
        &*d,
        &codes::STORE_FILE_UNUSABLE,
        PlaceComponent::File,
        "suite.toml",
        Op::of("x.read"),
        "suite.toml can't be read",
        json!({}),
    );
    let at = |place: &str| {
        d.findings(None, None)
            .findings
            .into_iter()
            .find(|f| f.place == place)
            .unwrap_or_else(|| panic!("no finding at {place}"))
            .id
    };
    // Three files, three live findings, by their exact names.
    let first = at("file:ComfyUI_00001_.png");
    let second = at("file:ComfyUI_00002_.png");
    let clip = at("file:clip.mp4");
    assert!(
        first != second && second != clip && first != clip,
        "three files are three findings"
    );
    let suite = at("file:suite.toml");
    let secs = clock
        .utc_now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let date = lil_schema::time::date(secs);
    let time = &lil_schema::time::rfc3339(secs)[11..19];
    let line = "took ComfyUI_00002_.png, then ComfyUI_00001_.png, clip.mp4 and notes.txt";
    write_file(
        &t.env.logs_dir().join(format!("lil-core.{date}.log")),
        log_line(&date, time, line).as_bytes(),
    );
    let numbered = "took inbox file 2.png, then inbox file 1.png, inbox file 3.mp4 and file 1";

    let (shareable, full) = both_forms(&d, &ctx, &second).await;
    let text = joined(&shareable);
    for word in [
        "ComfyUI_0",
        "clip.mp4",
        "notes",
        "Sample",
        &first,
        &second,
        &clip,
    ] {
        assert!(
            !text.contains(word),
            "{word} is in the shareable bundle:\n{text}"
        );
    }
    let finding: Value = serde_json::from_str(&shareable["finding.json"]).unwrap();
    assert_eq!(
        finding["finding"]["place"], "file:inbox file 2.png",
        "{finding}"
    );
    assert!(
        text.contains("the ComfyUI output inbox file 2.png: it is locked")
            && text.contains(numbered),
        "{text}"
    );
    let full_text = joined(&full);
    let finding: Value = serde_json::from_str(&full["finding.json"]).unwrap();
    assert_eq!(
        finding["finding"]["place"], "file:ComfyUI_00002_.png",
        "{finding}"
    );
    assert_eq!(finding["finding"]["id"], second.as_str(), "{finding}");
    assert!(full_text.contains(line), "{full_text}");
    assert!(!full_text.contains("Sample Name"), "{full_text}");

    let (shareable, _) = both_forms(&d, &ctx, &clip).await;
    let finding: Value = serde_json::from_str(&shareable["finding.json"]).unwrap();
    assert_eq!(
        finding["finding"]["place"], "file:inbox file 3.mp4",
        "{finding}"
    );

    // Verified fixed, its keys cleared: still an Inbox output, its label the same.
    d.mark_fixed(&first).unwrap();
    Reporter::settle(
        &*d,
        &codes::STORE_FILE_UNUSABLE,
        PlaceComponent::File,
        &path("ComfyUI_00001_.png"),
        take,
    );
    let fixed = d.finding(&first).unwrap().finding;
    assert_eq!(fixed.state, lil_core::diagnostics::State::VerifiedFixed);
    let (shareable, _) = both_forms(&d, &ctx, &first).await;
    let finding: Value = serde_json::from_str(&shareable["finding.json"]).unwrap();
    assert_eq!(
        finding["finding"]["place"], "file:inbox file 1.png",
        "{finding}"
    );
    assert!(joined(&shareable).contains(numbered));

    let (shareable, full) = both_forms(&d, &ctx, &suite).await;
    for found in [&shareable, &full] {
        let finding: Value = serde_json::from_str(&found["finding.json"]).unwrap();
        assert_eq!(finding["finding"]["place"], "file:suite.toml", "{finding}");
        assert_eq!(finding["finding"]["id"], suite.as_str(), "{finding}");
    }
}

/// In the shareable form a custom node's
/// folder name is `custom node <n>`, and a model file keeps its name only when its SHA-256 is
/// that of a file the registry records as from a hub; a file of the same hash with no hub
/// `source`, a file named as a hub's but of another hash and a file the registry doesn't hold
/// are `model <n>.<extension>`. The full form keeps every name.
#[tokio::test] // spec: QA-084, QA-110
async fn nodes_and_model_files_are_numbered_only_in_the_shareable_bundle() {
    let t = TestEnv::new();
    let hash = |c: char| c.to_string().repeat(64);
    let ws = t.make_workspace("models");
    write_file(
        &ws.join("registry").join("models.yaml"),
        format!(
            "- id: hub-entry\n  files:\n    - {{path: a, sha256: \"sha256:{}\", source: {{hub: civitai, version_id: 7}}}}\n\
             - id: own-entry\n  files:\n    - {{path: b, sha256: \"{}\"}}\n",
            hash('a'),
            hash('b'),
        )
        .as_bytes(),
    );
    t.register_workspace(&ws, true);
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    d.keep_record(&EnvRecord::of(&EnvInputs {
        suite_version: "0.1.0".into(),
        capture: Some(json!({"nodes": [{"name": "sample-romeo-nodes", "git_rev": "0123abc"}]})),
        models: vec![
            ("hub-model.safetensors".into(), hash('a')),
            ("plain-model.safetensors".into(), hash('b')),
            ("hub-model.safetensors".into(), hash('c')),
            ("Sample Name.safetensors".into(), hash('d')),
        ],
        hash_key: [1; 32],
        ..EnvInputs::default()
    }));
    let place = Place::new(Component::Engine, "comfyui");
    d.report(
        &codes::COMFYUI_UNREACHABLE,
        place.clone(),
        "unreachable",
        json!({}),
    );
    let id = finding_id(codes::COMFYUI_UNREACHABLE.code, &place);

    let (shareable, full) = both_forms(&d, &ctx, &id).await;
    let models = |found: &BTreeMap<String, String>| -> Vec<(String, String)> {
        let finding: Value = serde_json::from_str(&found["finding.json"]).unwrap();
        let mut models: Vec<(String, String)> = finding["occurrences"][0]["record"]["models"]
            .as_array()
            .unwrap_or_else(|| panic!("no models: {finding}"))
            .iter()
            .map(|m| {
                (
                    m["id"].as_str().unwrap().to_string(),
                    m["sha256"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        models.sort_by(|a, b| a.1.cmp(&b.1));
        models
    };
    let shown = models(&shareable);
    let ids: Vec<&str> = shown.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(
        ids[0], "hub-model.safetensors",
        "a hub file keeps its name: {shown:?}"
    );
    for (i, (id, _)) in shown.iter().enumerate().skip(1) {
        assert!(
            id.starts_with("model ") && id.ends_with(".safetensors"),
            "file {i} is numbered: {shown:?}"
        );
    }
    let mut numbered: Vec<&str> = ids[1..].to_vec();
    numbered.sort_unstable();
    numbered.dedup();
    assert_eq!(numbered.len(), 3, "one number per file: {shown:?}");
    let text = joined(&shareable);
    for word in ["plain-model", "Sample Name", "romeo"] {
        assert!(
            !text.contains(word),
            "{word} is in the shareable bundle:\n{text}"
        );
    }
    assert!(
        text.contains("custom node 1") && text.contains("0123abc"),
        "{text}"
    );

    let kept: Vec<String> = models(&full).into_iter().map(|(id, _)| id).collect();
    assert_eq!(
        kept,
        [
            "hub-model.safetensors",
            "plain-model.safetensors",
            "hub-model.safetensors",
            "Sample Name.safetensors"
        ],
        "the full form keeps every name"
    );
    assert!(
        joined(&full).contains("sample-romeo-nodes"),
        "the full form keeps the node's name"
    );
}

/// `path` opened with no sharing, so no one else can read or remove it while the handle lives.
#[allow(clippy::disallowed_methods)] // a test's handle, held against the core: no write
fn hold(path: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Sets the file system's creation time of `path` to `ago` before now.
#[allow(clippy::disallowed_methods)] // a test's own file time, no content write
fn created_ago(path: &Path, ago: Duration) {
    use std::os::windows::fs::FileTimesExt as _;
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_times(std::fs::FileTimes::new().set_created(SystemTime::now() - ago))
        .unwrap();
}

/// The data of each occurrence of `code`'s finding at `place`, oldest first.
fn occurrence_data(d: &Diagnostics, code: &str, place: &str) -> Vec<Value> {
    let found: Vec<_> = d
        .findings(None, None)
        .findings
        .into_iter()
        .filter(|f| f.code == code && f.place == place)
        .collect();
    assert_eq!(found.len(), 1, "one {code} at {place}: {found:?}");
    d.finding(&found[0].id)
        .expect("its detail")
        .occurrences
        .iter()
        .map(|o| o.data.clone().unwrap_or(Value::Null))
        .collect()
}

/// QA-084, QA-120, PDF-R17: the preview is for the shareable form unless the full one is
/// asked for by name; only a full preview carries the text the save step shows, saying
/// what the full bundle holds and who it is for; a save without a form writes the preview's.
#[tokio::test] // spec: QA-084, QA-120, PDF-R17
async fn only_a_full_preview_carries_the_warning() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, events) = diagnostics_on(&env.env, &clock);
    let ctx = common::ctx(&env, CallerKind::Cli, &events);
    assert_eq!(Form::default(), Form::Shareable);

    let shareable = d
        .bundle_preview(&ctx, None, None, Form::default())
        .await
        .unwrap();
    assert_eq!(shareable.form, Form::Shareable);
    assert_eq!(shareable.warning, None);
    let shown = serde_json::to_value(&shareable).unwrap();
    assert!(shown.get("warning").is_none(), "{shown}");

    let full = d
        .bundle_preview(&ctx, None, None, Form::Full)
        .await
        .unwrap();
    assert_eq!(full.form, Form::Full);
    assert_eq!(full.warning.as_deref(), Some(FULL_WARNING));
    assert_eq!(
        FULL_WARNING,
        "This full bundle holds what each job was given. That can include your prompts, \
         adult content and folder paths, so keep it for yourself or share it only with \
         someone you trust."
    );
    for words in [
        "what each job was given",
        "prompts",
        "adult content",
        "folder paths",
        "trust",
    ] {
        assert!(FULL_WARNING.contains(words), "{words}: {FULL_WARNING}");
    }
    let saved = d
        .bundle_save("t_save", &full.preview, None, None)
        .await
        .unwrap();
    let names: Vec<String> = full.files.iter().map(|f| f.name.clone()).collect();
    assert_eq!(saved.files, names);
}

/// PDF-R17: a preview is removed by the next one made more than a day after it, by the core's
/// clock, and never sooner.
#[tokio::test] // spec: PDF-R17, QA-121
async fn a_preview_a_day_old_is_removed_by_the_next() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, events) = diagnostics_on(&env.env, &clock);
    let ctx = common::ctx(&env, CallerKind::Cli, &events);
    let folder =
        |p: &lil_core::diagnostics::Preview| PathBuf::from(&p.dir).parent().unwrap().to_path_buf();

    let first = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    clock.advance(PREVIEW_KEEP);
    let second = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    assert!(folder(&first).is_dir(), "a day old exactly: kept");
    clock.advance(Duration::from_secs(1));
    let third = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    assert!(!folder(&first).exists(), "past a day: removed");
    assert!(folder(&second).is_dir() && folder(&third).is_dir());
    let gone = d
        .bundle_save("t_save", &first.preview, None, None)
        .await
        .unwrap_err();
    assert_eq!(gone.code, "diagnostics.finding_unknown", "{gone:?}");
}

/// A preview whose files went while its index stayed is one Diagnostics doesn't hold
/// (`diagnostics.finding_unknown`), never a write failure.
#[tokio::test] // spec: QA-121, PDF-R17
#[allow(clippy::disallowed_methods)] // the test removes the preview's files itself
async fn a_save_of_a_preview_whose_files_are_gone_is_finding_unknown() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, events) = diagnostics_on(&env.env, &clock);
    let ctx = common::ctx(&env, CallerKind::Cli, &events);
    let preview = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    std::fs::remove_dir_all(&preview.dir).unwrap();
    let refused = d
        .bundle_save("t_save", &preview.preview, Some(Form::Shareable), None)
        .await
        .unwrap_err();
    assert_eq!(refused.code, "diagnostics.finding_unknown", "{refused:?}");
}

/// QA-106, QA-122, QA-114: a file the bundle leaves out is a `diagnostics.bundle_incomplete`
/// occurrence at `process:lil-core` naming it and why: `suite.toml` that can't be read, a log
/// that can't be read, a log past the logs' 32 MiB. The bundle is written all the same. A
/// later bundle or preview that leaves nothing out passes the code, which verifies its claimed
/// finding at once (a log gone from the folder can't be left out again); one that leaves a
/// file out brings it back.
#[tokio::test] // spec: QA-106, QA-122, ARCH-121
#[allow(clippy::disallowed_methods)] // the test removes its own log
async fn a_file_the_bundle_leaves_out_is_a_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, events) = diagnostics_on(&env.env, &clock);
    let route: Arc<dyn Reporter> = d.clone();
    events.set_reporter(&route);
    let ctx = common::ctx(&env, CallerKind::Cli, &events);
    let code = codes::DIAGNOSTICS_BUNDLE_INCOMPLETE.code;

    // suite.toml that isn't text.
    write_file(&env.env.suite_toml(), b"\xff\xfe not UTF-8");
    let written = d.bundle(&ctx, None, None).await.unwrap();
    write_file(&env.env.suite_toml(), b"[caps]\nmonthly = 10\n");
    assert!(
        !written.files.contains(&"suite.toml".to_string()),
        "{written:?}"
    );

    // A log held by another program.
    clock.advance(Duration::from_secs(1));
    let log = env.env.logs_dir().join("lil.2027-01-15.log");
    write_file(
        &log,
        log_line("2027-01-15", "08:00:00", "a line").as_bytes(),
    );
    let held = hold(&log);
    let written = d.bundle(&ctx, None, None).await.unwrap();
    drop(held);
    assert!(
        !written.files.iter().any(|f| f.contains("lil.2027")),
        "{written:?}"
    );
    std::fs::remove_file(&log).unwrap();

    // Seven processes' logs of 5 MiB and more fill the 32 MiB exactly (lines of 1 KiB, so each
    // tail is whole lines); the eighth is left out.
    clock.advance(Duration::from_secs(1));
    let line = format!("{}end\n", "word ".repeat(204));
    assert_eq!(line.len(), 1024);
    let big = line.repeat((LOG_TAIL_BYTES as usize / line.len()) + 2);
    for process in ["lil-core", "pa", "pb", "pc", "pd", "pe", "pf"] {
        write_file(
            &env.env.logs_dir().join(format!("{process}.2027-01-16.log")),
            big.as_bytes(),
        );
    }
    write_file(&env.env.logs_dir().join("pz.2027-01-16.log"), b"small\n");
    let written = d.bundle(&ctx, None, None).await.unwrap();
    assert!(
        !written.files.iter().any(|f| f.contains("pz.")),
        "{written:?}"
    );

    // A log's entry name is a relative path under `file`, one of the store's path-bearing keys,
    // so it is cut (Appendix M "App reports"); the operation's key, which the pass below reads,
    // keeps it whole.
    let data = occurrence_data(&d, code, "process:lil-core");
    assert_eq!(
        data,
        [
            json!({"file": "suite.toml", "why": "unreadable"}),
            json!({"file": "<path>", "why": "unreadable"}),
            json!({"file": "<path>", "why": "logs_full"}),
        ],
        "{data:?}"
    );

    // A bundle that leaves a file out doesn't pass the code; one, or a preview, that leaves
    // nothing out does, which verifies the claimed finding at once.
    let state = incomplete;
    let (id, before) = state(&d);
    assert_eq!(before, "new");
    d.mark_fixed(&id).unwrap();
    clock.advance(Duration::from_secs(1));
    d.bundle(&ctx, None, None).await.unwrap();
    assert_eq!(state(&d).1, "came_back", "the logs are still full");
    for process in ["lil-core", "pa", "pb", "pc", "pd", "pe", "pf"] {
        std::fs::remove_file(env.env.logs_dir().join(format!("{process}.2027-01-16.log"))).unwrap();
    }
    d.mark_fixed(&id).unwrap();
    assert_eq!(state(&d).1, "verifying");
    clock.advance(Duration::from_secs(1));
    let preview = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    assert!(
        preview
            .files
            .iter()
            .any(|f| f.name == "logs/pz.2027-01-16.log"),
        "{preview:?}"
    );
    assert_eq!(state(&d).1, "verified_fixed");
}

/// The id and the state of the `diagnostics.bundle_incomplete` finding.
fn incomplete(d: &Diagnostics) -> (String, Value) {
    let found = d.findings(None, None).findings;
    let finding = found
        .iter()
        .find(|f| f.code == codes::DIAGNOSTICS_BUNDLE_INCOMPLETE.code)
        .expect("the finding");
    (
        finding.id.clone(),
        serde_json::to_value(finding).unwrap()["state"].clone(),
    )
}

/// QA-114: a bundle verifies a left-out file's finding only by reading that file again. A
/// bundle from a finding reads only the logs of its time, a plain one each process's newest,
/// so neither verifies a finding for a log only the other reads, though it leaves nothing out.
#[tokio::test] // spec: QA-114, QA-120
async fn a_bundle_verifies_only_the_files_it_read_again() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, events) = diagnostics_on(&env.env, &clock);
    let route: Arc<dyn Reporter> = d.clone();
    events.set_reporter(&route);
    let ctx = common::ctx(&env, CallerKind::Cli, &events);
    // A finding at the clock's start, 2027-01-15 08:00: a bundle from it reads that day's log.
    let place = Place::new(Component::Engine, "comfyui");
    d.report(
        &codes::COMFYUI_UNREACHABLE,
        place.clone(),
        "down",
        Value::Null,
    );
    let finding = finding_id(codes::COMFYUI_UNREACHABLE.code, &place);
    let day = env.env.logs_dir().join("pa.2027-01-15.log");
    let newest = env.env.logs_dir().join("pa.2027-01-16.log");
    write_file(&day, log_line("2027-01-15", "08:00:00", "then").as_bytes());
    write_file(
        &newest,
        log_line("2027-01-16", "08:00:00", "later").as_bytes(),
    );

    // A plain bundle leaves the newest log out; a bundle from the finding reads only the day's.
    let held = hold(&newest);
    d.bundle(&ctx, None, None).await.unwrap();
    drop(held);
    let (id, state) = incomplete(&d);
    assert_eq!(state, "new");
    d.mark_fixed(&id).unwrap();
    clock.advance(Duration::from_secs(1));
    let from_finding = d.bundle(&ctx, None, Some(&finding)).await.unwrap();
    assert_eq!(from_finding.files.last().unwrap(), "logs/pa.2027-01-15.log");
    assert_eq!(
        incomplete(&d).1,
        "verifying",
        "the newest log wasn't read again"
    );
    clock.advance(Duration::from_secs(1));
    d.bundle(&ctx, None, None).await.unwrap();
    assert_eq!(incomplete(&d).1, "verified_fixed");

    // The reverse: a bundle from the finding leaves the day's log out; a plain one doesn't read it.
    clock.advance(Duration::from_secs(1));
    let held = hold(&day);
    d.bundle(&ctx, None, Some(&finding)).await.unwrap();
    drop(held);
    assert_eq!(incomplete(&d).1, "came_back");
    d.mark_fixed(&id).unwrap();
    clock.advance(Duration::from_secs(1));
    let plain = d.bundle(&ctx, None, None).await.unwrap();
    assert_eq!(plain.files.last().unwrap(), "logs/pa.2027-01-16.log");
    assert_eq!(
        incomplete(&d).1,
        "verifying",
        "the day's log wasn't read again"
    );
    clock.advance(Duration::from_secs(1));
    d.bundle(&ctx, None, Some(&finding)).await.unwrap();
    assert_eq!(incomplete(&d).1, "verified_fixed");
}

/// QA-106: an old bundle the pruning can't remove is a `core.upkeep_failed` occurrence at
/// `process:lil-core` through the reporting route, naming the bundle; the pruning goes on
/// with the next oldest.
#[tokio::test] // spec: QA-106, ARCH-121
async fn an_old_bundle_the_pruning_cannot_remove_is_a_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, events) = diagnostics_on(&env.env, &clock);
    let route: Arc<dyn Reporter> = d.clone();
    events.set_reporter(&route);
    let ctx = common::ctx(&env, CallerKind::Cli, &events);
    let mut made = Vec::new();
    for _ in 0..10 {
        made.push(d.bundle(&ctx, None, None).await.unwrap().path);
        clock.advance(Duration::from_secs(1));
    }
    for path in &made {
        created_ago(Path::new(path), Duration::from_secs(120));
    }
    let held = hold(Path::new(&made[0]));
    d.bundle(&ctx, None, None).await.unwrap();
    drop(held);
    assert!(Path::new(&made[0]).exists(), "the held one stays");
    assert!(
        !Path::new(&made[1]).exists(),
        "the next oldest goes instead"
    );
    let name = Path::new(&made[0])
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let data = occurrence_data(&d, codes::CORE_UPKEEP_FAILED.code, "process:lil-core");
    assert_eq!(data, [json!({"bundle": name})], "{data:?}");
}

// ---------------------------------------------------------------------------------------------
// The forms, the preview, save and discard, through a real core.
// ---------------------------------------------------------------------------------------------

/// The canary a job's arguments hold, a path in a fixture profile.
const ARGS_CANARY: &str = r"C:\Users\Fake\Fake User\secret-args.txt";

/// A private value a job's arguments hold, which no form of the bundle shows.
const ARGS_EMAIL: &str = "args-canary@example.net";

/// QA-084, QA-120: the shareable bundle, the default, holds a job's kind, status, error code
/// and times, and never its arguments (nor `job_full.json`); a job of no scope is
/// `job.unknown`, and no bundle is written for it.
#[test] // spec: QA-084, QA-120, ARCH-121
fn shareable_bundle_has_no_job_arguments() {
    let env = TestEnv::new();
    let _core = CoreFixture::start(&env);
    let mut pipe = session(&env);
    let id = failed_job(&mut pipe, ARGS_CANARY, "job-share");

    let written = pipe.tool_ok("diagnostics.bundle", json!({"job_id": id}), Some("b-share"));
    let files: Vec<&str> = written["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(files.contains(&"job.json"), "{written}");
    assert!(!files.contains(&"job_full.json"), "{written}");
    let found = by_name(&path_of(&written));
    let entry: Value = serde_json::from_str(&found["job.json"]).unwrap();
    let job = entry["job"].as_object().unwrap();
    let keys: Vec<&str> = job.keys().map(String::as_str).collect();
    for key in &keys {
        assert!(
            [
                "kind", "status", "code", "created", "updated", "started", "finished"
            ]
            .contains(key),
            "{key} in {entry}"
        );
    }
    assert_eq!(entry.as_object().unwrap().len(), 1, "only `job`: {entry}");
    assert_eq!(job["kind"], "test.job", "{entry}");
    assert_eq!(job["status"], "failed", "{entry}");
    assert_eq!(job["code"], "params.invalid", "{entry}");
    assert!(
        job["created"].is_string() && job["finished"].is_string(),
        "{entry}"
    );
    for (name, text) in &found {
        assert!(!text.contains("secret-args"), "{name} holds the arguments");
        assert!(!text.contains("phases"), "{name} holds the arguments");
    }

    let unknown = pipe.tool(
        "diagnostics.bundle",
        json!({"job_id": "j_00000000000000ff"}),
        Some("b-unknown"),
    );
    assert_eq!(unknown["error"]["code"], "job.unknown", "{unknown}");
}

/// QA-084, QA-120: the full bundle is made only by name, from a preview made for it, whose
/// answer carries the warning the save step shows; saved (by default in the preview's form),
/// it holds the job's summary and its tool arguments as untrusted (`job_full.json`), redacted
/// as every entry is; the shareable save of the same preview leaves that file out.
#[test] // spec: QA-084, QA-120, PDF-R17
fn full_bundle_has_them() {
    let env = TestEnv::new();
    let _core = CoreFixture::start(&env);
    let mut pipe = session(&env);
    let id = failed_job(
        &mut pipe,
        &format!("{ARGS_CANARY} {ARGS_EMAIL}"),
        "job-full",
    );

    // The full form only from a preview, asked for by name; its answer carries the warning.
    let direct = pipe.tool(
        "diagnostics.bundle",
        json!({"job_id": id, "form": "full"}),
        Some("b-full"),
    );
    assert_eq!(direct["error"]["code"], "params.invalid", "{direct}");
    let preview = pipe.tool_ok(
        "diagnostics.bundle",
        json!({"job_id": id, "preview": true, "form": "full"}),
        Some("p-full"),
    );
    assert_eq!(preview["form"], "full", "{preview}");
    assert_eq!(preview["warning"], FULL_WARNING, "{preview}");
    let full_only: Vec<&str> = preview["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["full_only"] == true)
        .filter_map(|f| f["name"].as_str())
        .collect();
    assert_eq!(full_only, ["job_full.json"], "{preview}");
    let preview_id = preview["preview"].as_str().unwrap().to_string();

    // Saved without a form: the preview's own. The call's summary, which the call ledger
    // keeps, names the zip by its file name alone, never its folder.
    let answer = pipe.tool(
        "diagnostics.bundle_save",
        json!({"preview": preview_id}),
        Some("s-full"),
    );
    assert_eq!(answer["status"], "ok", "{answer}");
    let full = answer["structured"].clone();
    let summary = answer["summary_text"].as_str().unwrap_or_default();
    let zip_name = path_of(&full)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(
        summary.contains(&zip_name)
            && !summary.contains('\\')
            && !summary.contains(&env.root().display().to_string()),
        "{summary}"
    );
    let found = by_name(&path_of(&full));
    let entry: Value = serde_json::from_str(
        found
            .get("job_full.json")
            .unwrap_or_else(|| panic!("{full}")),
    )
    .unwrap();
    assert_eq!(entry["job"]["job_id"], id.as_str(), "{entry}");
    assert_eq!(entry["tool"], "test.job", "{entry}");
    assert_eq!(entry["arguments"]["lane"], "cpu", "{entry}");
    assert_eq!(entry["arguments"]["fail"], "final", "{entry}");
    assert!(
        entry["arguments"]["phases"][0]
            .as_str()
            .is_some_and(|k| k.contains("secret-args.txt") && k.contains("<redacted>")),
        "{entry}"
    );
    assert!(!found["job_full.json"].contains(ARGS_EMAIL), "{entry}");
    assert_eq!(entry["untrusted"], true, "{entry}");
    assert!(found.contains_key("job.json"), "{full}");

    let shareable = pipe.tool_ok(
        "diagnostics.bundle_save",
        json!({"preview": preview_id, "form": "shareable"}),
        Some("s-share"),
    );
    let names = by_name(&path_of(&shareable));
    assert!(!names.contains_key("job_full.json"), "{shareable}");
    assert!(names.contains_key("job.json"), "{shareable}");
    assert_ne!(path_of(&full), path_of(&shareable));

    // A preview made for the shareable form neither lists nor shows job_full.json, yet its
    // full save holds it, with the job's arguments.
    let preview = pipe.tool_ok(
        "diagnostics.bundle",
        json!({"job_id": id, "preview": true}),
        Some("p-share"),
    );
    assert_eq!(preview["form"], "shareable", "{preview}");
    let listed: Vec<&str> = preview["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["name"].as_str())
        .collect();
    assert!(listed.contains(&"job.json"), "{preview}");
    assert!(!listed.contains(&"job_full.json"), "{preview}");
    let dir = PathBuf::from(preview["dir"].as_str().unwrap());
    assert!(!dir.join("job_full.json").exists(), "{}", dir.display());
    let full = pipe.tool_ok(
        "diagnostics.bundle_save",
        json!({"preview": preview["preview"], "form": "full"}),
        Some("s-share-full"),
    );
    let found = by_name(&path_of(&full));
    let entry: Value = serde_json::from_str(
        found
            .get("job_full.json")
            .unwrap_or_else(|| panic!("{full}")),
    )
    .unwrap();
    assert_eq!(entry["arguments"]["fail"], "final", "{entry}");
    assert!(!found["job_full.json"].contains(ARGS_EMAIL), "{entry}");
    assert!(found.contains_key("job.json"), "{full}");
}

/// A file the Inbox's take met keeps its `inbox file` label after its
/// finding is verified fixed (its operation keys cleared) and the store is opened again.
#[tokio::test] // spec: QA-084
async fn an_inbox_label_survives_verified_fixed_and_a_reopen() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let name = "ComfyUI_00001_.png";
    let path = format!(r"D:\Clients\Sample Name\{name}");
    let take = Op::of("inbox.take_output");
    let id = finding_id(
        codes::STORE_FILE_UNUSABLE.code,
        &Place::new(Component::File, name),
    );
    {
        let (d, _bus) = diagnostics_on(&t.env, &clock);
        Reporter::report(
            &*d,
            &codes::STORE_FILE_UNUSABLE,
            PlaceComponent::File,
            &path,
            take,
            &format!("The Inbox gave up on the ComfyUI output {name}: it is locked"),
            json!({}),
        );
        d.mark_fixed(&id).unwrap();
        Reporter::settle(
            &*d,
            &codes::STORE_FILE_UNUSABLE,
            PlaceComponent::File,
            &path,
            take,
        );
        assert_eq!(
            d.finding(&id).unwrap().finding.state,
            lil_core::diagnostics::State::VerifiedFixed
        );
        d.store().close();
    }
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    assert_eq!(
        d.finding(&id).unwrap().finding.state,
        lil_core::diagnostics::State::VerifiedFixed,
        "reopened"
    );
    let (shareable, full) = both_forms(&d, &ctx, &id).await;
    let finding: Value = serde_json::from_str(&shareable["finding.json"]).unwrap();
    assert_eq!(
        finding["finding"]["place"], "file:inbox file 1.png",
        "{finding}"
    );
    let finding: Value = serde_json::from_str(&full["finding.json"]).unwrap();
    assert_eq!(
        finding["finding"]["place"],
        format!("file:{name}"),
        "{finding}"
    );
}

/// QA-120 "A preview of every file", PDF-R17: a preview writes nothing outside the diagnostics
/// folder (its files, each readable in `dir`, under the folder's previews); only the save
/// writes the zip, to the path you pick, never replacing a file there.
#[test] // spec: QA-120, QA-121, PDF-R17
fn nothing_written_outside_the_local_folder_before_save() {
    let env = TestEnv::new();
    let _core = CoreFixture::start(&env);
    let mut pipe = session(&env);
    pipe.tool_ok("diagnostics.recent", json!({}), None);
    let before = tree(env.root());

    let preview = pipe.tool_ok("diagnostics.bundle", json!({"preview": true}), Some("p-1"));
    let after = tree(env.root());
    // Shareable unless asked otherwise, with no warning.
    assert_eq!(preview["form"], "shareable", "{preview}");
    assert!(preview.get("warning").is_none(), "{preview}");
    let diagnostics_dir = env.env.diagnostics_dir();
    let logs = env.env.logs_dir();
    let state_file = |p: &Path| {
        let name = p
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        name.ends_with(".db") || name.ends_with(".db-wal") || name.ends_with(".db-shm")
    };
    let changed: Vec<&PathBuf> = after
        .iter()
        .filter(|(p, meta)| before.get(*p) != Some(meta))
        .map(|(p, _)| p)
        .filter(|p| !is_under(p, &logs) && !state_file(p))
        .collect();
    assert!(!changed.is_empty(), "the preview wrote its files");
    for p in &changed {
        assert!(
            is_under(p, &diagnostics_dir.join("previews")),
            "{} is outside the diagnostics folder's previews",
            p.display()
        );
    }
    let zips: Vec<&&PathBuf> = changed
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "zip"))
        .collect();
    assert!(zips.is_empty(), "no zip before the save: {zips:?}");

    // Every file listed is in `dir`, with its size.
    let dir = PathBuf::from(preview["dir"].as_str().unwrap());
    for file in preview["files"].as_array().unwrap() {
        let name = file["name"].as_str().unwrap();
        let path = name.split('/').fold(dir.clone(), |p, part| p.join(part));
        assert_eq!(
            std::fs::metadata(&path).map(|m| m.len()).ok(),
            file["bytes"].as_u64(),
            "{name}: {file}"
        );
        assert!(file["redactions"].is_object(), "{file}");
    }

    // The save writes the zip where you pick, and never replaces a file.
    let id = preview["preview"].as_str().unwrap();
    let to = env.root().join("picked").join("my bundle.zip");
    write_file(&env.root().join("picked").join("other.txt"), b"x");
    let saved = pipe.tool_ok(
        "diagnostics.bundle_save",
        json!({"preview": id, "form": "shareable", "to": to.display().to_string()}),
        Some("s-1"),
    );
    assert_eq!(path_of(&saved), to, "{saved}");
    assert_eq!(by_name(&to).len(), saved["files"].as_array().unwrap().len());
    let again = pipe.tool(
        "diagnostics.bundle_save",
        json!({"preview": id, "form": "shareable", "to": to.display().to_string()}),
        Some("s-2"),
    );
    assert_eq!(again["error"]["code"], "params.invalid", "{again}");
    let nowhere = pipe.tool(
        "diagnostics.bundle_save",
        json!({"preview": id, "form": "shareable",
               "to": env.root().join("no-such").join("b.zip").display().to_string()}),
        Some("s-3"),
    );
    assert_eq!(nowhere["error"]["code"], "params.invalid", "{nowhere}");
}

/// QA-121: a preview whose marks alone would pass one line's limit still answers every file with
/// its size and its counts by kind; the marks themselves are in the preview's folder.
#[test] // spec: QA-121, ARCH-025, PDF-R17
fn a_preview_with_more_marks_than_a_line_holds_answers_every_file() {
    const PATHS: usize = 120_000;
    let env = TestEnv::new();
    let line = format!("{}\n", [r#""D:\a\b""#; 10].join(" "));
    let log = "logs/lil-image.2027-01-15.log";
    write_file(
        &env.env.logs_dir().join("lil-image.2027-01-15.log"),
        line.repeat(PATHS / 10).as_bytes(),
    );
    let _core = CoreFixture::start(&env);
    let mut pipe = session(&env);
    let preview = pipe.tool_ok("diagnostics.bundle", json!({"preview": true}), Some("p-1"));
    let dir = PathBuf::from(preview["dir"].as_str().unwrap_or_else(|| {
        panic!("the answer holds no preview: {preview}");
    }));
    let index: Value =
        serde_json::from_slice(&std::fs::read(dir.parent().unwrap().join("index.json")).unwrap())
            .unwrap();
    let (files, indexed) = (
        preview["files"].as_array().unwrap(),
        index["files"].as_array().unwrap(),
    );
    assert_eq!(files.len(), indexed.len());
    for (file, indexed) in files.iter().zip(indexed) {
        assert_eq!(file["name"], indexed["name"]);
        assert!(file["bytes"].as_u64().unwrap() > 0, "{file}");
    }
    let at = files.iter().position(|f| f["name"] == log).unwrap();
    assert_eq!(files[at]["redactions"], json!({"path": PATHS}));
    assert_eq!(indexed[at]["marks"].as_array().unwrap().len(), PATHS);
}

/// PDF-R17: `diagnostics.bundle_discard` removes the preview's folder; the preview is then one
/// Diagnostics doesn't hold, for a save and a discard alike (`diagnostics.finding_unknown`), as
/// is an id that isn't a preview's.
#[test] // spec: QA-121, PDF-R17
fn discard_removes_the_preview() {
    let env = TestEnv::new();
    let _core = CoreFixture::start(&env);
    let mut pipe = session(&env);
    let preview = pipe.tool_ok("diagnostics.bundle", json!({"preview": true}), Some("p-1"));
    let id = preview["preview"].as_str().unwrap().to_string();
    let dir = PathBuf::from(preview["dir"].as_str().unwrap());
    assert!(dir.is_dir(), "{preview}");
    let folder = dir.parent().unwrap().to_path_buf();

    let discarded = pipe.tool_ok(
        "diagnostics.bundle_discard",
        json!({"preview": id}),
        Some("d-1"),
    );
    assert_eq!(discarded, json!({}), "{discarded}");
    assert!(!folder.exists(), "{} is still there", folder.display());

    for (tool, args, key) in [
        (
            "diagnostics.bundle_save",
            json!({"preview": id, "form": "full"}),
            "s-gone",
        ),
        (
            "diagnostics.bundle_discard",
            json!({"preview": id}),
            "d-gone",
        ),
        (
            "diagnostics.bundle_discard",
            json!({"preview": r"..\..\roaming"}),
            "d-odd",
        ),
    ] {
        let refused = pipe.tool(tool, args, Some(key));
        assert_eq!(
            refused["error"]["code"], "diagnostics.finding_unknown",
            "{tool}: {refused}"
        );
    }
}

/// Writes `lines` into today's `lil-core` log, each at the clock's time.
fn log_lines(t: &TestEnv, clock: &FakeClock, lines: &[&str]) {
    let secs = clock
        .utc_now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let date = lil_schema::time::date(secs);
    let time = &lil_schema::time::rfc3339(secs)[11..19];
    let text: String = lines.iter().map(|l| log_line(&date, time, l)).collect();
    write_file(
        &t.env.logs_dir().join(format!("lil-core.{date}.log")),
        text.as_bytes(),
    );
}

/// ComfyUI outputs whose names hold a date, a leading counter, a hash, a
/// temporary word or a GUID beside a person's name are each swapped for their label wherever
/// the exact name stands (the finding's place, its message and detail, the logs); none is
/// left in the shareable bundle, and the full form keeps them all.
#[tokio::test] // spec: QA-084
async fn a_file_places_exact_name_is_swapped_wherever_it_stands() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let names = [
        "2026-12-20_Sample Name_00001_.png",
        "00001_Sample Person.png",
        "Sample_a1b2c3d4e5f6a7b8.png",
        "Sämple tmpa8x9k2.png",
        "Sämplé 3f2504e0-4f89-11d3-9a0c-0305e82c3301.png",
    ];
    for name in names {
        Reporter::report(
            &*d,
            &codes::STORE_FILE_UNUSABLE,
            PlaceComponent::File,
            &format!(r"D:\Clients\Sample Name\{name}"),
            Op::of("inbox.take_output"),
            &format!("The Inbox gave up on the ComfyUI output {name}: it is locked"),
            json!({"file": name}),
        );
    }
    let line = format!("took {}", names.join(", "));
    log_lines(&t, &clock, &[&line]);
    for name in names {
        let id = d
            .findings(None, None)
            .findings
            .into_iter()
            .find(|f| f.place == format!("file:{name}"))
            .unwrap_or_else(|| panic!("no finding at {name}"))
            .id;
        let (shareable, full) = both_forms(&d, &ctx, &id).await;
        let text = joined(&shareable);
        for word in names.iter().copied().chain([
            "Sample",
            "Sämple",
            "Sämplé",
            "Person",
            "a1b2c3d4e5f6a7b8",
            "tmpa8x9k2",
            "3f2504e0",
        ]) {
            assert!(
                !text.contains(word),
                "{word} is in the shareable bundle:\n{text}"
            );
        }
        assert!(text.contains("the ComfyUI output inbox file "), "{text}");
        let full_text = joined(&full);
        assert!(
            full_text.contains(&format!("the ComfyUI output {name}: it is locked"))
                && full_text.contains("took 2026-12-20_Sample Name_00001_.png, "),
            "{full_text}"
        );
        for name in names {
            assert!(full_text.contains(name), "{name}:\n{full_text}");
        }
    }
}

/// In the shareable form a QML place's file is numbered
/// unless it is one of the suite's QML files (by its repo path or its name), whatever its
/// shape (a `.qml` or `.js` file, letters alone, a relative path), and is swapped in its
/// message and data too; the suite's own file keeps its name; the full form keeps all.
#[tokio::test] // spec: QA-084, QA-118
async fn a_qml_places_file_is_numbered_unless_it_is_the_suites_own() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let finding_of = |found: &BTreeMap<String, String>| -> Value {
        serde_json::from_str(&found["finding.json"]).unwrap()
    };
    let user = [
        ("notes.qml:4", "notes.qml", "4"),
        ("Sample:5", "Sample", "5"),
        ("pages/Sample Diary.qml:3", "Sample Diary.qml", "3"),
        ("x.js:2", "x.js", "2"),
        ("Sample Name notes.txt:6", "Sample Name notes.txt", "6"),
        (
            "Sample Page (2).qml:7 (js)",
            "Sample Page (2).qml",
            "7 (js)",
        ),
    ];
    for (subject, name, _) in user {
        d.report(
            &codes::UI_QT_WARNING,
            Place::new(Component::Qml, subject),
            &format!("{name}: a binding loop"),
            json!({"file": name}),
        );
    }
    for (subject, name, line) in user {
        let place = Place::new(Component::Qml, subject);
        let id = finding_id(codes::UI_QT_WARNING.code, &place);
        let (shareable, full) = both_forms(&d, &ctx, &id).await;
        let finding = finding_of(&shareable);
        let shared = finding["finding"]["place"].as_str().unwrap();
        assert!(
            shared.starts_with("qml:file ") && shared.ends_with(&format!(":{line}")),
            "{subject}: {shared}"
        );
        let message = finding["occurrences"][0]["message"].as_str().unwrap();
        assert!(
            message.starts_with("file ") && message.ends_with(": a binding loop"),
            "{subject}: {message}"
        );
        let text = joined(&shareable);
        assert!(
            !text.contains("Sample")
                && !text.contains("notes")
                && !text.contains(&format!("\"{name}\""))
                && !text.contains(&id),
            "{subject}:\n{text}"
        );
        assert_eq!(
            finding_of(&full)["finding"]["place"],
            format!("qml:{subject}")
        );
        assert!(joined(&full).contains(&format!("{name}: a binding loop")));
    }

    // The suite's own QML file, by its name and by its repo path, keeps its name.
    for subject in [
        "Theme.qml:12",
        "apps/lil-ui-kit/qml/Theme.qml:12",
        "apps/lil-ui-kit/qml/Theme.qml:12 (default)",
    ] {
        let place = Place::new(Component::Qml, subject);
        d.report(
            &codes::UI_QT_WARNING,
            place.clone(),
            "Theme.qml: a binding loop",
            json!({}),
        );
        let id = finding_id(codes::UI_QT_WARNING.code, &place);
        let (shareable, full) = both_forms(&d, &ctx, &id).await;
        assert_eq!(
            finding_of(&shareable)["finding"]["place"],
            format!("qml:{subject}")
        );
        let text = joined(&shareable);
        assert!(
            text.contains(&id) && text.contains("Theme.qml: a binding loop"),
            "{text}"
        );
        assert_eq!(
            finding_of(&full)["finding"]["place"],
            format!("qml:{subject}")
        );
    }
}

/// Model file names in the logs and in a message, with or
/// without a finding. A name the registry knows is swapped whole, a quote, bracket or `=`
/// inside it and all; a name nothing knows is numbered, a bracket or a space before its
/// extension and all, and so is one that only ends in a hub file's name; a
/// ComfyUI lead-in stays; a hub file's name standing alone stays; the full form keeps every
/// name.
#[tokio::test] // spec: QA-084, QA-110
async fn model_names_in_free_text_are_hidden_unless_from_a_hub() {
    let t = TestEnv::new();
    let ws = t.make_workspace("models");
    write_file(
        &ws.join("registry").join("models.yaml"),
        format!(
            "- id: hub-entry\n  files:\n\
             \x20   - path: ComfyUI/models/checkpoints/base.safetensors\n      sha256: \"{}\"\n      source: {{hub: civitai, version_id: 7}}\n\
             \x20   - path: ComfyUI/models/loras/lora.safetensors\n      sha256: \"{}\"\n      source: {{hub: civitai, version_id: 8}}\n\
             - id: own-entry\n  files:\n\
             \x20   - path: \"ComfyUI/models/checkpoints/Sample Wedding.safetensors\"\n      sha256: \"{}\"\n\
             \x20   - path: \"ComfyUI/models/loras/Sample O'Name.safetensors\"\n\
             \x20   - path: \"ComfyUI/models/loras/Sample Name (SDXL).safetensors\"\n\
             \x20   - path: \"ComfyUI/models/loras/Name=v2.safetensors\"\n\
             \x20   - path: \"ComfyUI/models/loras/Sample Person [Pony].safetensors\"\n",
            "a".repeat(64),
            "c".repeat(64),
            "b".repeat(64),
        )
        .as_bytes(),
    );
    t.register_workspace(&ws, true);
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    log_lines(
        &t,
        &clock,
        &[
            "Value not in list: ckpt_name: 'Sample Other.safetensors' not in \
             ['Sample Wedding.safetensors', 'base.safetensors']",
            "Requested to load Sample Person LoRA.safetensors",
            "Requested to load Sample O'Name.safetensors",
            "loading Sample Name (SDXL).safetensors",
            "loading Name=v2.safetensors",
            "loading Sample Person [Pony].safetensors",
            "Sample_Name_base.safetensors failed",
            "got Sample Name (1).safetensors and Sample [v2].safetensors",
            "Requested to load lora.safetensors",
            // A closing bracket no opening bracket opens is part of the name.
            "Requested to load Sample Name v2).safetensors",
            "got Sample Name:).safetensors",
            "got Sample )(Person.safetensors",
            "got Sample Name]v2.safetensors",
            // Brackets of another kind.
            "got Sample (Name].safetensors",
            // A closing bracket around the model name before.
            "list: (Sample A.safetensors), (Sample B.safetensors)",
            // A lead-in only where it opens a line or a message.
            "Sample Name loaded v2.safetensors",
            "Loading Sample Item.safetensors",
        ],
    );
    let listed = "Value not in list: lora_name: 'Sample Name (1).safetensors' not in \
                  [\"Sample O'Name.safetensors\", 'Sample Name (SDXL).safetensors', \
                  'Name=v2.safetensors', 'Sample Person [Pony].safetensors', 'lora.safetensors']";
    let check = |shareable: &BTreeMap<String, String>, full: &BTreeMap<String, String>| {
        let text = joined(shareable);
        for word in ["Sample", "O'Name", "SDXL", "Name=v2", "Pony", "[v2]"] {
            assert!(
                !text.contains(word),
                "{word} is in the shareable bundle:\n{text}"
            );
        }
        for kept in [
            "'base.safetensors'",
            "Requested to load lora.safetensors",
            "Requested to load model ",
            "not in ['model ",
            "Loading model ",
            "list: (model ",
            ".safetensors), (model ",
        ] {
            assert!(text.contains(kept), "{kept}:\n{text}");
        }
        let full_text = joined(full);
        for word in [
            "Sample Other.safetensors",
            "Sample Wedding.safetensors",
            "Sample Person LoRA.safetensors",
            "Sample O'Name.safetensors",
            "Sample Name (SDXL).safetensors",
            "Name=v2.safetensors",
            "Sample Person [Pony].safetensors",
            "Sample_Name_base.safetensors",
            "Sample Name (1).safetensors",
            "Sample [v2].safetensors",
            "Sample Name v2).safetensors",
            "Sample Name:).safetensors",
            "Sample )(Person.safetensors",
            "Sample Name]v2.safetensors",
            "Sample (Name].safetensors",
            "(Sample A.safetensors), (Sample B.safetensors)",
            "Sample Name loaded v2.safetensors",
        ] {
            assert!(full_text.contains(word), "{word}:\n{full_text}");
        }
    };

    // No finding.
    let preview = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    let save = |form| {
        let d = d.clone();
        let preview = preview.preview.clone();
        async move {
            let saved = d
                .bundle_save("t_models", &preview, Some(form), None)
                .await
                .unwrap();
            by_name(Path::new(&saved.path))
        }
    };
    let (shareable, full) = (save(Form::Shareable).await, save(Form::Full).await);
    check(&shareable, &full);

    // From a finding whose message lists them.
    let place = Place::new(Component::Engine, "comfyui");
    d.report(
        &codes::COMFYUI_UNREACHABLE,
        place.clone(),
        listed,
        json!({}),
    );
    let id = finding_id(codes::COMFYUI_UNREACHABLE.code, &place);
    let (shareable, full) = both_forms(&d, &ctx, &id).await;
    check(&shareable, &full);
    assert!(
        joined(&full).contains("'Sample Name (SDXL).safetensors', 'Name=v2.safetensors'"),
        "the full form keeps the message"
    );
}

/// A closing bracket right before a model name's extension, whose opening bracket is before
/// the model name before it, is part of the name: the name is numbered whole, in a log's JSON
/// line and in its plain continuation line; the full form keeps it.
#[tokio::test] // spec: QA-084
async fn a_closing_bracket_right_before_the_extension_is_part_of_the_name() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let secs = clock
        .utc_now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let date = lil_schema::time::date(secs);
    let time = &lil_schema::time::rfc3339(secs)[11..19];
    let (json_line, plain) = (
        "loras (Sample A.safetensors, Sample Name).safetensors",
        "loras (Other A.safetensors, Other Name).safetensors",
    );
    write_file(
        &t.env.logs_dir().join(format!("lil-core.{date}.log")),
        format!("{}{plain}\n", log_line(&date, time, json_line)).as_bytes(),
    );
    let preview = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    let mut forms = Vec::new();
    for form in [Form::Shareable, Form::Full] {
        let saved = d
            .bundle_save("t_brackets", &preview.preview, Some(form), None)
            .await
            .unwrap();
        forms.push(joined(&by_name(Path::new(&saved.path))));
    }
    let (shareable, full) = (&forms[0], &forms[1]);
    for word in ["Sample", "Other", "Name"] {
        assert!(!shareable.contains(word), "{word}:\n{shareable}");
    }
    assert!(
        shareable.contains("loras (model ") && shareable.contains(".safetensors, model "),
        "{shareable}"
    );
    assert!(
        full.contains(json_line) && full.contains(plain),
        "the full form keeps them"
    );
}

/// A web address whose user info holds a raw `/` (an `@` after its first `/`) is cut from its
/// scheme, in a log's JSON line (an HTTP status after it kept) and in its plain continuation
/// line (an encoded space in it decoded first, so cut to the line's end).
#[tokio::test] // spec: QA-084
async fn a_web_address_whose_user_info_holds_a_slash_is_cut() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let secs = clock
        .utc_now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let date = lil_schema::time::date(secs);
    let time = &lil_schema::time::rfc3339(secs)[11..19];
    let (json_line, plain) = (
        "GET https://Sample:p/ss@h/x 404 Not Found",
        "see https://Other%20Name:p/ss@h/x",
    );
    write_file(
        &t.env.logs_dir().join(format!("lil-core.{date}.log")),
        format!("{}{plain}\n", log_line(&date, time, json_line)).as_bytes(),
    );
    let preview = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    let saved = d
        .bundle_save("t_userinfo", &preview.preview, Some(Form::Shareable), None)
        .await
        .unwrap();
    let shareable = joined(&by_name(Path::new(&saved.path)));
    for word in ["Sample", "Other", "Name"] {
        assert!(!shareable.contains(word), "{word}:\n{shareable}");
    }
    assert!(
        shareable.contains("GET <path> 404 Not Found") && shareable.contains("see <path>"),
        "{shareable}"
    );
}

/// A file name over the place's limit keeps its extension in the place; the
/// shareable bundle swaps the whole name wherever it stands (the message, the data and a log
/// line), its label keeping the extension; the full form keeps it.
#[tokio::test] // spec: QA-084
async fn a_long_file_name_is_swapped_whole_and_keeps_its_extension() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let name = format!("{}end.png", "Sample Name ".repeat(20));
    assert!(name.chars().count() > 240);
    Reporter::report(
        &*d,
        &codes::STORE_FILE_UNUSABLE,
        PlaceComponent::File,
        &format!(r"D:\out\{name}"),
        Op::of("inbox.take_output"),
        &format!("The Inbox gave up on the ComfyUI output {name}: it is locked"),
        json!({"file": name}),
    );
    log_lines(&t, &clock, &[&format!("took {name}, then stopped")]);
    let finding = d.findings(None, None).findings.remove(0);
    assert!(
        finding.place.ends_with(".png") && finding.place.chars().count() == 205,
        "{}",
        finding.place
    );
    let (shareable, full) = both_forms(&d, &ctx, &finding.id).await;
    let text = joined(&shareable);
    assert!(
        !text.contains("Sample") && !text.contains("end.png"),
        "{text}"
    );
    assert!(
        text.contains("\"file:inbox file 1.png\"")
            && text.contains("the ComfyUI output inbox file 1.png: it is locked")
            && text.contains("took inbox file 1.png, then stopped"),
        "{text}"
    );
    assert!(joined(&full).contains(&format!("output {name}: it is locked")));
}

/// A file name over the place's limit with no extension the place keeps (none,
/// or one over 16 characters, its dot past the cut or inside it) is swapped from its kept
/// start to the end of the name wherever it stands, in the message, the data and a log line,
/// and a `:` after it stays; the full form keeps it.
#[tokio::test] // spec: QA-084
async fn a_long_file_name_with_no_kept_extension_is_swapped() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let names = [
        format!("Sample One {}end", "Sample Name ".repeat(20)),
        format!(
            "Sample Two {}end.abcdefghijklmnopqrst",
            "Sample Name ".repeat(20)
        ),
        // 205 characters, its 17-letter extension's dot at character 187, inside the cut.
        format!(
            "Sample Three {}endxyz.abcdefghijklmnopq",
            "Sample Name ".repeat(14)
        ),
    ];
    assert_eq!(names[2].chars().count(), 205);
    assert_eq!(names[2].find('.'), Some(187));
    for name in &names {
        Reporter::report(
            &*d,
            &codes::STORE_FILE_UNUSABLE,
            PlaceComponent::File,
            &format!(r"D:\out\{name}"),
            Op::of("store.write"),
            &format!("Could not write {name}: it is locked"),
            json!({"file": name}),
        );
    }
    let lines: Vec<String> = names.iter().map(|name| format!("took {name}")).collect();
    log_lines(
        &t,
        &clock,
        &lines.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let found = d.findings(None, None).findings;
    assert_eq!(found.len(), 3);
    for finding in &found {
        assert_eq!(finding.place.chars().count(), 205, "{}", finding.place);
        let (shareable, full) = both_forms(&d, &ctx, &finding.id).await;
        let text = joined(&shareable);
        for word in ["Sample", "end", "abcdefghij"] {
            assert!(!text.contains(word), "{word}:\n{text}");
        }
        assert!(
            text.contains("\"file:file ")
                && text.contains(": it is locked")
                && text.contains("took file "),
            "{text}"
        );
        assert!(
            (1..=3).any(|n| text.contains(&format!("Could not write file {n}: it is locked"))),
            "{text}"
        );
        let full_text = joined(&full);
        assert!(
            names
                .iter()
                .any(|name| full_text.contains(&format!("Could not write {name}: it is locked"))),
            "{full_text}"
        );
    }
}

/// A place's name inside a model name the bundle doesn't know is left to the backstop,
/// which numbers the whole model name; elsewhere the place's name is swapped.
#[tokio::test] // spec: QA-084
async fn a_place_name_inside_a_model_name_does_not_split_it() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    Reporter::report(
        &*d,
        &codes::STORE_FILE_UNUSABLE,
        PlaceComponent::File,
        r"D:\out\Sample",
        Op::of("store.write"),
        "Could not write Sample",
        json!({}),
    );
    log_lines(
        &t,
        &clock,
        &["loading Other Sample Person.safetensors", "Sample: done"],
    );
    let finding = d.findings(None, None).findings.remove(0);
    let (shareable, full) = both_forms(&d, &ctx, &finding.id).await;
    let text = joined(&shareable);
    for word in ["Sample", "Other", "Person"] {
        assert!(!text.contains(word), "{word}:\n{text}");
    }
    assert!(
        text.contains("loading model 1.safetensors")
            && text.contains("file 1: done")
            && text.contains("Could not write file 1"),
        "{text}"
    );
    assert!(joined(&full).contains("loading Other Sample Person.safetensors"));
}

/// A model file the engine's inventory alone holds (here the one the suite
/// state.db keeps from an earlier run), named in a log line, is numbered as a known model
/// file, whole, an `=` inside it and all; the backstop alone would leave the words before the
/// `=`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-084, QA-110
async fn a_model_name_only_the_inventory_holds_is_numbered() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let bus = Arc::new(EventBus::new(dyn_clock));
    let (sources, _states) = sources_naming(&t.env, &clock, &bus, &["unnamed".to_string()]).await;
    let conn = Connection::open(t.env.suite_state_db()).unwrap();
    conn.execute(
        "INSERT INTO model_hashes (path, size, mtime, file_id, sha256)
         VALUES ('C:\\comfy\\models\\loras\\Sample=Inventory.safetensors', 4, 7, 'v-f', ?1)",
        [&"d".repeat(64)],
    )
    .unwrap();
    drop(conn);
    let d = diagnostics_with(&t.env, &clock, &bus, sources);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    log_lines(
        &t,
        &clock,
        &["lora: Sample=Inventory.safetensors, strength 1"],
    );
    let preview = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    let saved = d
        .bundle_save("t_inventory", &preview.preview, Some(Form::Shareable), None)
        .await
        .unwrap();
    let text = joined(&by_name(Path::new(&saved.path)));
    assert!(
        !text.contains("Sample") && text.contains("lora: model 1.safetensors, strength 1"),
        "{text}"
    );
}

/// A probe that says every folder under `root` is under a cloud-files sync root, as OneDrive's
/// folder is, and asks the system of everything else.
#[derive(Debug)]
struct SyncRootProbe {
    root: PathBuf,
}

impl lil_platform::fs::Probe for SyncRootProbe {
    fn identity(&self, path: &Path) -> std::io::Result<lil_platform::fs::FileIdentity> {
        lil_platform::fs::Probe::identity(&SystemProbe, path)
    }

    fn volume_info(&self, path: &Path) -> std::io::Result<lil_platform::fs::VolumeInfo> {
        let mut info = lil_platform::fs::Probe::volume_info(&SystemProbe, path)?;
        info.cloud_sync_root |= is_under(&path.join("x"), &self.root);
        Ok(info)
    }

    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        lil_platform::fs::Probe::open_read(&SystemProbe, path)
    }
}

/// A probe that can't read any volume's facts, as when Windows doesn't say whether a folder is
/// under a sync root, and says that a folder under `cloud` carries a cloud file's attributes.
#[derive(Debug)]
struct NoVolumeFacts {
    cloud: PathBuf,
}

impl lil_platform::fs::Probe for NoVolumeFacts {
    fn identity(&self, path: &Path) -> std::io::Result<lil_platform::fs::FileIdentity> {
        let mut identity = lil_platform::fs::Probe::identity(&SystemProbe, path)?;
        if is_under(&path.join("x"), &self.cloud) {
            // FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.
            identity.attributes |= 0x0040_0000;
        }
        Ok(identity)
    }

    fn volume_info(&self, _path: &Path) -> std::io::Result<lil_platform::fs::VolumeInfo> {
        Err(std::io::Error::other("no volume facts"))
    }

    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        lil_platform::fs::Probe::open_read(&SystemProbe, path)
    }
}

/// PDF-R18: a folder whose volume facts can't be read is answered as not known (`null`), never as
/// not synced, unless its own attributes say that it is.
#[tokio::test] // spec: QA-121, PDF-R18
async fn a_destination_that_cant_be_judged_isnt_called_local() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let bus = Arc::new(EventBus::new(dyn_clock));
    let (cloud, plain) = (t.root().join("Cloud"), t.root().join("Plain"));
    write_file(&cloud.join("marker"), b"");
    write_file(&plain.join("marker"), b"");
    let d = diagnostics_with(
        &t.env,
        &clock,
        &bus,
        DiagnosticsSources {
            probe: Some(Arc::new(NoVolumeFacts {
                cloud: cloud.clone(),
            })),
            ..DiagnosticsSources::default()
        },
    );
    for (folder, synced) in [(&plain, json!(null)), (&cloud, json!(true))] {
        let to = folder.join("bundle.zip");
        let answer = d.bundle_destination("t_dest", to.to_str()).await.unwrap();
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            json!({"synced": synced}),
            "{}",
            to.display()
        );
    }
}

/// PDF-R18: before the zip is written, the save step asks whether its folder is synced, by
/// OPS-061's test (the volume's sync root, the folder's cloud attributes): a file in a fixture
/// sync root's folder, or in a folder under it not made yet, is synced; one in a local folder,
/// and the diagnostics folder, are not. A relative path is `params.invalid`. Nothing is
/// written.
#[tokio::test] // spec: QA-121, PDF-R18
async fn synced_destination_warns() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let bus = Arc::new(EventBus::new(dyn_clock));
    let sync_root = t.root().join("Sync Root");
    let local = t.root().join("Local Folder");
    write_file(&sync_root.join("marker"), b"");
    write_file(&local.join("marker"), b"");
    let d = diagnostics_with(
        &t.env,
        &clock,
        &bus,
        DiagnosticsSources {
            probe: Some(Arc::new(SyncRootProbe {
                root: sync_root.clone(),
            })),
            ..DiagnosticsSources::default()
        },
    );
    let before = tree(t.root());
    let asked = |to: Option<PathBuf>| {
        let d = d.clone();
        async move {
            d.bundle_destination("t_dest", to.as_ref().map(|p| p.to_str().unwrap()))
                .await
                .unwrap()
                .synced
        }
    };
    let (synced, not) = (Some(true), Some(false));
    assert_eq!(asked(Some(sync_root.join("bundle.zip"))).await, synced);
    let not_yet = sync_root.join("not yet").join("bundle.zip");
    assert_eq!(asked(Some(not_yet)).await, synced);
    assert_eq!(asked(Some(local.join("bundle.zip"))).await, not);
    assert_eq!(
        asked(None).await,
        not,
        "the diagnostics folder is local here"
    );
    let refused = d
        .bundle_destination("t_dest", Some("bundle.zip"))
        .await
        .unwrap_err();
    assert_eq!(refused.code, "params.invalid", "{refused:?}");
    let after = tree(t.root());
    let written: Vec<&PathBuf> = after
        .keys()
        .filter(|p| !before.contains_key(*p))
        .filter(|p| !p.to_string_lossy().contains("diagnostics.db"))
        .collect();
    assert!(written.is_empty(), "the question wrote {written:?}");
}

// ---------------------------------------------------------------------------------------------
// A leak through a new channel: a full run.
// ---------------------------------------------------------------------------------------------

/// Every text of every file under `dir`, each zip's entries too, with its path.
fn every_file_text(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let Ok(read) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(every_file_text(&path));
        } else if path.extension().is_some_and(|e| e == "zip") {
            for (name, text) in entries(&path) {
                out.push((path.join(name), text));
            }
        } else {
            let bytes = std::fs::read(&path).unwrap_or_default();
            out.push((path, String::from_utf8_lossy(&bytes).into_owned()));
        }
    }
    out
}

/// Every value of every row of every table of the SQLite file at `path` (its WAL read too), as
/// text, with the table's name.
fn every_row_text(path: &Path) -> Vec<(String, String)> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut out = Vec::new();
    for table in tables {
        let mut select = conn.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
        let columns = select.column_count();
        let mut rows = select.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            for i in 0..columns {
                let text = match row.get_ref(i).unwrap() {
                    rusqlite::types::ValueRef::Text(t) | rusqlite::types::ValueRef::Blob(t) => {
                        String::from_utf8_lossy(t).into_owned()
                    }
                    _ => continue,
                };
                out.push((table.clone(), text));
            }
        }
    }
    out
}

/// The places `needle` is in, any letter case, JSON-escaped or not.
fn found_in<'a>(texts: &'a [(String, String)], needle: &str) -> Vec<&'a str> {
    let plain = needle.to_lowercase();
    let escaped = plain.replace('\\', "\\\\");
    texts
        .iter()
        .filter(|(_, text)| {
            let lower = text.to_lowercase();
            lower.contains(&plain) || lower.contains(&escaped)
        })
        .map(|(at, _)| at.as_str())
        .collect()
}

/// Set, to the test's name, in the process [`in_own_process`] starts for one test.
const OWN_PROCESS: &str = "LIL_BUNDLE_LOG_TEST";

/// Whether this is the process of its own the test `name` runs in: the log subscriber is
/// process-wide, and Diagnostics logs from threads of its own. Outside it, this starts the test
/// binary again for that one test, checks that it passed there, and is `false`.
fn in_own_process(name: &str) -> bool {
    if std::env::var_os(OWN_PROCESS).is_some() {
        return true;
    }
    let out = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(OWN_PROCESS, name)
        .output()
        .expect("the test binary starts");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.status.success() && text.contains("test result: ok. 1 passed"),
        "{name} in a process of its own:\n{text}"
    );
    false
}

/// The target an owned engine's raw output is logged under (the ComfyUI supervisor's): kept
/// as it is in the core's local log, never in a bundle form.
const ENGINE_OUTPUT_TARGET: &str = "engine.comfyui";

/// Every line of every log file under `dir`, with its file, but an owned engine's raw output
/// ([`ENGINE_OUTPUT_TARGET`]).
fn kept_log_lines(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (path, text) in every_file_text(dir) {
        for line in text.lines() {
            let target = serde_json::from_str::<Value>(line)
                .ok()
                .and_then(|v| v["target"].as_str().map(str::to_string));
            if target.as_deref() != Some(ENGINE_OUTPUT_TARGET) {
                out.push((path.display().to_string(), line.to_string()));
            }
        }
    }
    out
}

/// The project title the full run's inputs hold, as a folder of the fixture profile.
const PROJECT_TITLE: &str = "Sample Title";

/// Review Focus 4 (QA-084, QA-118, QA-121): a fixture profile path, and a project folder in it
/// named by a project's title, reach Diagnostics through every input that can carry a path: a
/// Qt warning's file URL (sent raw: the store's cut is the one that takes it), an engine's
/// error output (its line logged raw as the supervisor logs it, its tail through the
/// supervisor's own cut), a place, a settings value in the environment record, a known issue's
/// match, a tool's error and an event's free text and path, the core reporting the path raw in
/// its messages and under its path keys. Then the store (its every table, the events too: it
/// cuts paths in free text and path values as the apps do), every bundle form (the preview's
/// files, a full preview's copies and both zips) and every log file written during the run
/// (the core's own, through the suite's logging) hold neither the profile path nor the title.
/// The one exception is an owned engine's raw output, its lines under the target
/// [`ENGINE_OUTPUT_TARGET`], which the core's local log keeps as it is and no bundle form
/// holds. No job runs here: its arguments, the other exception, are `full_bundle_has_them`'s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-084, QA-118, QA-121
async fn a_full_run_leaks_no_profile_path_or_project_title() {
    use lil_platform::path_text::Profile;
    if !in_own_process("a_full_run_leaks_no_profile_path_or_project_title") {
        return;
    }
    let t = TestEnv::new();
    let (env, profile) = fake_profile_env(&t, "Sample User");
    let _logging = lil_platform::logs::init(&env, "lil-core").expect("the core's log");
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let project = profile.join("Documents").join("LILITH").join(PROJECT_TITLE);
    let scene = project.join("scene.png").display().to_string();
    let url = format!(
        "file:///{}",
        project
            .join("Main.qml")
            .display()
            .to_string()
            .replace('\\', "/")
            .replace(' ', "%20")
    );

    // A setting that names the project, kept in the environment record.
    t.suite_toml_set(&format!(
        "[bundle_test]\nproject = {}\n",
        toml_string(&project.display().to_string()),
    ));
    let suite_toml = env.read_suite_toml().unwrap();
    // A Qt warning, its file URL in its words, raw: the store cuts it.
    let warning = format!("{url}:7: TypeError: Cannot read property 'width' of null");
    d.report(
        &codes::UI_QT_WARNING,
        Place::new(Component::Qml, "Main.qml:7"),
        &warning,
        json!({"category": "default"}),
    );
    // An engine's error output: logged raw as the supervisor logs it, its tail through the
    // supervisor's own cut, with the profile's forms its output sink reads.
    let stderr = format!(
        "  File \"{}\", line 3, in load",
        project.join("nodes").join("x.py").display()
    );
    tracing::info!(target: "engine.comfyui", stream = "stderr", "{stderr}");
    d.report(
        &codes::COMFYUI_EXECUTION_FAILED,
        Place::new(Component::Engine, "comfyui"),
        "ComfyUI stopped.",
        json!({"errors": [lil_core::engines::comfyui::supervisor::without_paths(
            &stderr,
            &Profile::of(Some(&env.user_profile().display().to_string())),
        )]}),
    );
    // A file's place, by its full path, and the path raw in the message and data.
    Reporter::report(
        &*d,
        &codes::STORE_FILE_UNUSABLE,
        PlaceComponent::File,
        &scene,
        Op::of("inbox.take_output"),
        &format!("The Inbox gave up on {scene}: it is locked"),
        json!({"path": scene, "folders": [project.display().to_string()]}),
    );
    // A known issue's match, under a record whose settings name the project.
    d.keep_record(&EnvRecord::of(&EnvInputs {
        suite_version: "0.1.0".into(),
        capture: Some(json!({
            "system_stats": {"system": {"pytorch_version": "2.7.0+cu128"}},
            "nodes": [], "captured": "2027-01-15T08:00:00Z",
        })),
        suite_toml: Some(suite_toml),
        hash_key: [1; 32],
        ..EnvInputs::default()
    }));
    let place = Place::new(Component::Engine, "comfyui");
    d.report(
        &codes::CHECK_TORCH_BUILD,
        place.clone(),
        &format!("PyTorch can't load {scene}"),
        json!({"path": scene, "place": "engine:comfyui"}),
    );
    let id = finding_id(codes::CHECK_TORCH_BUILD.code, &place);
    // A tool's error, and an event that names the project.
    d.record_error(
        "x.planted",
        Some("x.tool"),
        &format!("failed at {scene}"),
        1,
    );
    bus.publish(
        "test:leak",
        json!({"kind": "note", "message": format!("opened {url}"), "file": scene}),
    );
    // The engine's line in the core's log of the occurrences' day, as the supervisor logs it,
    // so the bundle's logs hold it.
    let secs = clock
        .utc_now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let date = lil_schema::time::date(secs);
    let engine_line = json!({
        "timestamp": format!("{}.000000Z", &lil_schema::time::rfc3339(secs)[..19]),
        "level": "INFO",
        "fields": {"message": stderr, "stream": "stderr"},
        "target": ENGINE_OUTPUT_TARGET,
    });
    write_file(
        &env.logs_dir().join(format!("lil-core.{date}.log")),
        format!("{engine_line}\n").as_bytes(),
    );

    let preview = d
        .bundle_preview(&ctx, None, Some(&id), Form::Shareable)
        .await
        .unwrap();
    for form in [Form::Shareable, Form::Full] {
        d.bundle_save("t_leak", &preview.preview, Some(form), None)
            .await
            .unwrap();
    }
    let full = d
        .bundle_preview(&ctx, None, Some(&id), Form::Full)
        .await
        .unwrap();
    d.store().flush();

    let store: Vec<(String, String)> = every_row_text(&env.local_dir().join(STORE_FILE))
        .into_iter()
        .map(|(table, text)| (format!("store table {table}"), text))
        .collect();
    for planted in [
        "The Inbox gave up on <path>",
        "failed at <path>",
        "test:leak",
    ] {
        assert!(
            !found_in(&store, planted).is_empty(),
            "the inputs reached the store: {planted}"
        );
    }
    let mut texts = store;
    for dir in [env.diagnostics_dir(), PathBuf::from(&full.dir)] {
        texts.extend(
            every_file_text(&dir)
                .into_iter()
                .map(|(path, text)| (path.display().to_string(), text)),
        );
    }
    let logs = kept_log_lines(&env.logs_dir());
    assert!(
        logs.iter()
            .any(|(_, line)| line.contains("logging started")),
        "the core's log was written: {logs:?}"
    );
    texts.extend(logs);
    let shown = by_name(Path::new(
        &d.bundle_save("t_leak", &preview.preview, Some(Form::Shareable), None)
            .await
            .unwrap()
            .path,
    ));
    let bundled_log = format!("logs/lil-core.{date}.log");
    assert!(
        shown
            .get(&bundled_log)
            .is_some_and(|l| l.contains("<path>")),
        "the engine's line is in the bundle, cut: {:?}",
        shown.keys()
    );
    assert!(
        texts.iter().any(|(at, _)| at.ends_with("finding.json")),
        "the bundles were read"
    );
    let profile_text = profile.display().to_string();
    let short = lil_platform::fs::short_name(&profile)
        .ok()
        .map(|s| s.display().to_string());
    let needles = [
        Some(profile_text.as_str()),
        short.as_deref(),
        Some("Sample User"),
        Some("Sample%20User"),
        Some(PROJECT_TITLE),
        Some("Sample%20Title"),
    ];
    for needle in needles.into_iter().flatten() {
        let at = found_in(&texts, needle);
        assert!(at.is_empty(), "{needle:?} is in {at:#?}");
    }
}

/// QA-084, QA-121 over real tool calls: a project's slug and title, an asset's id, a
/// collection's name and a run's file name, given to the tools as you give them and refused,
/// logged and reported by them, are nowhere in the shareable bundle. Each stands as one label
/// wherever its field is, marked in the preview as its own kind. On this PC they stay: the
/// refusals and the finding name what they are about in their data, two broken projects tell
/// apart in it, and the full bundle holds every name.
#[test] // spec: QA-084, QA-113, QA-121
fn names_given_to_the_tools_are_numbered_in_the_shareable_bundle() {
    const SLUG: &str = "sample-slug";
    const OTHER: &str = "second-slug";
    const ASSET: &str = "sample_asset";
    const SECOND_ASSET: &str = "sample_second";
    const COLLECTION: &str = "Sample Collection";
    let env = TestEnv::new();
    let ws = env.make_workspace("names");
    env.register_workspace(&ws, true);
    let _core = CoreFixture::start(&env);
    let mut pipe = RawPipe::connect(&env);
    let hello = pipe.hello(json!({ "workspace": env.workspace_id(&ws) }));
    assert_eq!(hello["result"]["status"], "ok", "hello: {hello}");
    let refused = |pipe: &mut RawPipe, tool: &str, args: Value, key: &str| {
        let out = pipe.tool(tool, args, Some(key));
        assert!(out["error"].is_object(), "{tool}: {out}");
        out["error"].clone()
    };

    // Each made, then refused by its name.
    for (slug, name) in [(SLUG, PROJECT_TITLE), (OTHER, "Second Title")] {
        let args = json!({"project": slug, "name": name});
        pipe.tool_ok(
            "project.create",
            args.clone(),
            Some(&format!("make-{slug}")),
        );
        let e = refused(&mut pipe, "project.create", args, &format!("again-{slug}"));
        assert_eq!(e["data"]["project"], slug, "{e}");
    }
    let source = env.root().join("in").join("sample-take.png");
    write_file(&source, b"not a real picture");
    pipe.tool_ok(
        "asset.import",
        json!({"project": SLUG, "asset_id": ASSET, "type": "image", "mode": "copy",
               "files": [source.display().to_string()]}),
        Some("import"),
    );
    let of_asset = json!({"project": SLUG, "asset_id": ASSET, "version": "9.9.9"});
    let e = refused(&mut pipe, "asset.get_version", of_asset, "version");
    assert_eq!(e["data"]["asset_id"], ASSET, "{e}");
    let gone = json!({"project": SLUG, "asset_id": "sample_other"});
    refused(&mut pipe, "asset.get", gone, "gone");
    // A ref with no slash, which no path rule cuts, given to each tool that parses one.
    let bare = format!("{ASSET}@1.0.0");
    for tool in ["ref.resolve", "lilref.write"] {
        let e = refused(&mut pipe, tool, json!({"ref": bare}), tool);
        assert_eq!(e["code"], "ref.invalid", "{e}");
        assert_eq!(e["data"]["ref"], bare, "{e}");
    }
    let list = json!({"name": COLLECTION, "refs": [format!("{SLUG}/{ASSET}")]});
    pipe.tool_ok("collection.save", list.clone(), Some("save"));
    let taken = refused(&mut pipe, "collection.save", list, "again");
    assert_eq!(taken["data"]["collection"], COLLECTION, "{taken}");

    // Two projects whose settings files don't parse, each met by a call.
    for slug in [SLUG, OTHER] {
        let yaml = ws.join("projects").join(slug).join("project.yaml");
        write_file(&yaml, b"a: [");
        pipe.tool("project.status", json!({"project": slug}), None);
    }
    // A call that succeeds with a warning: the import can't read the project's style version.
    let imported = pipe.tool_ok(
        "asset.import",
        json!({"project": SLUG, "asset_id": SECOND_ASSET, "type": "image", "mode": "copy",
               "files": [source.display().to_string()]}),
        Some("import-warned"),
    );
    assert!(
        imported["warnings"]
            .as_array()
            .is_some_and(|w| !w.is_empty()),
        "{imported}"
    );
    let id = finding_id(
        codes::STORE_FILE_UNUSABLE.code,
        &Place::new(Component::File, "project.yaml"),
    );
    let detail = pipe.tool_ok("diagnostics.finding", json!({"id": id}), None);
    let named: BTreeSet<&str> = detail["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["data"]["project"].as_str())
        .collect();
    assert_eq!(named, BTreeSet::from([SLUG, OTHER]), "{detail}");

    // The app's log of a refused and of a pending call, as `lil-qt` writes them (`Logged` in
    // its requests.rs): their ids. `report_texts` holds the app's lines to that.
    let at = detail["occurrences"][0]["at"].as_str().unwrap();
    let app_line = |fields: Value| {
        json!({"timestamp": at, "level": "WARN", "fields": fields, "target": "lil_qt"}).to_string()
    };
    let lines = [
        app_line(
            json!({"message": "a list page failed", "code": taken["code"],
                        "trace_id": taken["trace_id"]}),
        ),
        app_line(json!({"message": "a list page asked for a confirmation",
                        "confirmation": "c_1"})),
    ];
    write_file(
        &env.env
            .logs_dir()
            .join(format!("lil-image.{}.log", &at[..10])),
        format!("{}\n", lines.join("\n")).as_bytes(),
    );

    // Any text of the bundle's parts: what the person gave, and its log's field for it.
    let names = [
        SLUG,
        OTHER,
        ASSET,
        SECOND_ASSET,
        "sample_other",
        COLLECTION,
        PROJECT_TITLE,
        "Second Title",
        "sample-take",
    ];
    let preview = pipe.tool_ok(
        "diagnostics.bundle",
        json!({"finding": id, "preview": true, "form": "full"}),
        Some("preview"),
    );
    let mut save = |form: &str| -> Vec<(String, String)> {
        let args = json!({"preview": preview["preview"], "form": form});
        let saved = pipe.tool_ok("diagnostics.bundle_save", args, Some(form));
        entries(&path_of(&saved))
    };
    let shareable = save("shareable");
    for name in names {
        let at = found_in(&shareable, name);
        assert!(
            at.is_empty(),
            "{name:?} is in {at:#?} of the shareable bundle"
        );
    }
    assert!(
        !found_in(&shareable, "collection.name_taken").is_empty()
            && !found_in(&shareable, "a list page asked").is_empty(),
        "the app's log is in the bundle"
    );
    let full = save("full");
    for name in [SLUG, OTHER, "project.yaml"] {
        assert!(
            !found_in(&full, name).is_empty(),
            "the full bundle holds {name}"
        );
    }

    // One label per project, the same in the finding and the log.
    let texts: BTreeMap<String, String> = shareable.into_iter().collect();
    let finding: Value = serde_json::from_str(&texts["finding.json"]).unwrap();
    let labels: BTreeSet<&str> = finding["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["data"]["project"].as_str())
        .collect();
    assert_eq!(
        labels,
        BTreeSet::from(["project 1", "project 2"]),
        "{finding}"
    );
    assert_eq!(
        finding["finding"]["place"], "file:project.yaml",
        "{finding}"
    );
    let first = finding["occurrences"][0]["data"]["project"].clone();
    let log = texts
        .iter()
        .find(|(name, _)| name.starts_with("logs/lil-core."))
        .map(|(_, text)| text)
        .expect("the core's log");
    let logged = log
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|line| line["fields"]["project"].is_string() && line["fields"]["why"].is_string())
        .expect("the log's line of the first broken file");
    assert_eq!(logged["fields"]["project"], first, "{logged}");
    let kinds = |file: &str| {
        let files = preview["files"].as_array().unwrap();
        let file = files.iter().find(|f| f["name"] == file).unwrap();
        file["redactions"].clone()
    };
    assert!(
        kinds("finding.json")["project"].as_u64() >= Some(2),
        "{}",
        kinds("finding.json")
    );
}

/// ARCH-121: a folder is hidden in both its names, the long one and the 8.3 short one,
/// whichever of the two the suite is given. The environment gives the profile folder,
/// `suite.toml` the default workspace and a `config_dir`, all by one form, and every source a
/// bundle reads holds them by the other, with a model folder and a project named by its title.
/// Neither form of a folder or of its last part is in any file of either bundle form or in any
/// row of the store (the event log among them). The registry's hub file, its name kept,
/// shows that the workspace was opened through the form given.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-121, QA-084
async fn a_folder_is_hidden_in_both_its_forms_whichever_is_given() {
    let mut leaks = Vec::new();
    for given_short in [true, false] {
        let t = TestEnv::new();
        let (_, profile) = fake_profile_env(&t, "Long Profile Name");
        let workspace = profile.join("Long Workspace Folder");
        write_file(
            &workspace.join(lil_platform::names::WORKSPACE_FILE),
            b"name: sample\n",
        );
        write_file(
            &workspace.join("registry").join("models.yaml"),
            format!(
                "- id: hub\n  files:\n    - {{path: models/sample-alpha.safetensors, sha256: \"{}\", source: {{hub: civitai, version_id: 7}}}}\n",
                "a".repeat(64),
            )
            .as_bytes(),
        );
        let folders = [
            profile.clone(),
            workspace.clone(),
            workspace.join("Long Model Folder"),
            workspace.join("projects").join(PROJECT_TITLE),
            profile
                .join("Long Middle Folder")
                .join("Long Config Folder"),
        ];
        let forms: Vec<(PathBuf, PathBuf)> = folders
            .iter()
            .map(|folder| {
                write_file(&folder.join("marker"), b"");
                // Both asked of Windows: the temp folder may itself be given in short form.
                (
                    lil_platform::fs::long_name(folder).unwrap(),
                    lil_platform::fs::short_name(folder).unwrap(),
                )
            })
            .collect();
        if forms.iter().any(|(l, s)| l.file_name() == s.file_name()) {
            println!("8.3 names are off on this volume: the two forms can't be told apart");
            return;
        }
        let pick = |i: usize, short: bool| {
            let (long, by_short) = &forms[i];
            let form = if short { by_short } else { long };
            form.display().to_string()
        };
        let env = env_with_profile(&t, Path::new(&pick(0, given_short)));
        let clock = FakeClock::new();
        let (d, bus) = diagnostics_on(&env, &clock);
        let ctx = common::ctx(&t, CallerKind::Cli, &bus);
        let texts: Vec<String> = (0..forms.len()).map(|i| pick(i, !given_short)).collect();
        let id = plant(&env, &t, &d, &clock, &texts);
        t.suite_toml_set(&format!(
            "default_workspace = {}\n[[claude_code.profiles]]\nid = \"p1\"\nlabel = \"Sample Label\"\nconfig_dir = {}\n",
            toml_string(&pick(1, given_short)),
            toml_string(&pick(4, given_short)),
        ));
        d.record_error(
            "x.model",
            None,
            "Requested to load sample-alpha.safetensors",
            1,
        );
        d.record_error("x.account", None, "saved by Long Profile Name", 1);
        let short_name = forms[0].1.file_name().unwrap().display();
        d.record_error(
            "x.account_short",
            None,
            &format!("saved by {short_name}"),
            1,
        );
        // Under a key the store keeps as redacted, with no path rule after it: only the two
        // folders the redaction compares with are hidden there, the second one also with some
        // parts of its path in the long form and some in the short one.
        let mixed = |ends_short: bool| {
            let (long, short) = &forms[4];
            let (ends, middle) = if ends_short {
                (short, long)
            } else {
                (long, short)
            };
            Path::new(&pick(0, ends_short))
                .join(middle.parent().unwrap().file_name().unwrap())
                .join(ends.file_name().unwrap())
        };
        bus.publish(
            "test:forms",
            json!({"kind": "note", "at": [texts[0], texts[4], mixed(true), mixed(false)]}),
        );

        let preview = d
            .bundle_preview(&ctx, None, Some(&id), Form::Full)
            .await
            .unwrap();
        for form in [Form::Shareable, Form::Full] {
            d.bundle_save("t_forms", &preview.preview, Some(form), None)
                .await
                .unwrap();
        }
        let whole = d.bundle(&ctx, None, None).await.unwrap();
        d.store().flush();
        assert!(
            by_name(Path::new(&whole.path))["errors.json"].contains("sample-alpha.safetensors"),
            "the workspace was opened through the form given (short: {given_short})"
        );
        let mut found: Vec<(String, String)> = every_file_text(&env.diagnostics_dir())
            .into_iter()
            .map(|(path, text)| (path.display().to_string(), text))
            .collect();
        found.extend(
            every_row_text(&env.local_dir().join(STORE_FILE))
                .into_iter()
                .map(|(table, text)| (format!("store table {table}"), text)),
        );
        assert!(
            !found_in(&found, "test:forms").is_empty(),
            "the event is kept"
        );
        for (long, short) in &forms {
            for form in [long, short] {
                let leaf = form.file_name().unwrap().to_string_lossy().into_owned();
                for needle in [form.display().to_string(), leaf] {
                    let at = found_in(&found, &needle);
                    if !at.is_empty() {
                        leaks.push(format!("given short: {given_short}: {needle} in {at:?}"));
                    }
                }
            }
        }
    }
    assert!(leaks.is_empty(), "{}", leaks.join("\n"));
}
