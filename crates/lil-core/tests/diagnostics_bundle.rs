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

use std::collections::BTreeMap;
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
use lil_core::events::{EventBus, Reporter};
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
    let Channel::Test(id) = t.env.channel().clone() else {
        unreachable!("a test channel")
    };
    let roots = Roots {
        roaming: t.root().join("roaming"),
        local: t.root().join("local"),
        user_profile: profile.clone(),
    };
    let env = Env::with_roots(
        Channel::Test(id),
        roots,
        lil_platform::process_env::TEST_PIPE_SID.to_string(),
    );
    (env, profile)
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
                text.contains("%USERPROFILE%") || text.contains("<user>"),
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
        shown["finding.json"].contains("%USERPROFILE%"),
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

/// The re-review's path cases (the shared path rule's), and the later "cut when unsure" ones,
/// in neutral words of the same shape: a name in any folder of a path, or after a path's end
/// where it can't be told, is gone from the shareable bundle, from every source a test can
/// write. Each case names the words that must be gone.
#[tokio::test] // spec: ARCH-121, QA-084
#[ignore = "enable when the shared path rule lands"]
async fn shareable_bundle_holds_no_folder_or_user_name_of_any_path() {
    let t = TestEnv::new();
    let (env, _profile) = fake_profile_env(&t, "Fake User");
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let cases: [(&str, &[&str]); 11] = [
        // The stale git lock's outside paths.
        (UNC_LOCK, &["someone"]),
        (DRIVE_LOCK, &["Secret"]),
        // The re-review's six.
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

    let data = occurrence_data(&d, code, "process:lil-core");
    assert_eq!(
        data,
        [
            json!({"file": "suite.toml", "why": "unreadable"}),
            json!({"file": "logs/lil.2027-01-15.log", "why": "unreadable"}),
            json!({"file": "logs/pz.2027-01-16.log", "why": "logs_full"}),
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
    let id = failed_job(&mut pipe, ARGS_CANARY, "job-full");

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

    // Saved without a form: the preview's own.
    let full = pipe.tool_ok(
        "diagnostics.bundle_save",
        json!({"preview": preview_id}),
        Some("s-full"),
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
            .is_some_and(|k| k.contains("secret-args.txt")),
        "{entry}"
    );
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
        assert!(
            file["marks"].is_array() && file["redactions"].is_object(),
            "{file}"
        );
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
