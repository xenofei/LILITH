//! The environment record and runs (QA-110; Appendix M "The environment record and runs",
//! "Known issues", "Claims from commits"): records made from fixed inputs, `Diagnostics` in
//! process with a fake clock over a test store, and the runs of a real in-process core. Every
//! input of the path test holds a fixture profile path (`C:\Users\Fake`). Wall-clock durations
//! are failure deadlines only (QA-031).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use lil_core::diagnostics::envrecord::{CORE_START, EnvInputs, EnvRecord, changed};
use lil_core::diagnostics::known::for_finding;
use lil_core::diagnostics::store::ms;
use lil_core::diagnostics::{
    Component, Diagnostics, DiagnosticsSources, Place, STORE_FILE, State, Store, finding_id,
};
use lil_core::engines::comfyui::inventory::{ModelFile, models_used};
use lil_core::engines::comfyui::{ModelRef, PROMPT_KIND};
use lil_core::events::EventBus;
use lil_core::store::FailPoints;
use lil_platform::Clock;
use lil_protocol::{SpanKind, codes};
use lil_testkit::{FakeClock, SeqIds, TestEnv};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

/// A failure deadline (QA-031).
const DEADLINE: Duration = Duration::from_secs(30);

/// The fixture profile path every input of the path test holds.
const PROFILE: &str = r"C:\Users\Fake";

fn store_path(env: &TestEnv) -> PathBuf {
    env.env.local_dir().join(STORE_FILE)
}

/// Diagnostics over `env`'s store, with no telemetry or engines.
fn diagnostics(env: &TestEnv, clock: &Arc<FakeClock>) -> Arc<Diagnostics> {
    diagnostics_on(env, clock).0
}

/// [`diagnostics`] with its bus.
fn diagnostics_on(env: &TestEnv, clock: &Arc<FakeClock>) -> (Arc<Diagnostics>, Arc<EventBus>) {
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let bus = Arc::new(EventBus::new(dyn_clock.clone()));
    let d = Diagnostics::new(
        env.env.clone(),
        dyn_clock.clone(),
        bus.clone(),
        DiagnosticsSources::default(),
        Store::open(&store_path(env), dyn_clock),
    );
    (d, bus)
}

/// An in-process core on `env` with `failpoints`.
fn core(env: &TestEnv, failpoints: Arc<FailPoints>) -> lil_core::CoreThread {
    lil_core::start_in_thread(lil_core::CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        failpoints,
        ..lil_core::CoreConfig::for_env(env.env.clone()).unwrap()
    })
}

/// The first column of the first row of `sql` with `param`, read from `env`'s store by a
/// connection of its own; `None` for no row.
fn read(env: &TestEnv, sql: &str, param: &str) -> Option<String> {
    let conn = Connection::open_with_flags(store_path(env), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("the store");
    conn.query_row(sql, [param], |r| r.get::<_, Option<String>>(0))
        .ok()
        .flatten()
}

/// An engine capture whose PyTorch is `pytorch`.
fn capture(pytorch: &str) -> Value {
    json!({
        "system_stats": {"system": {"pytorch_version": pytorch}},
        "driver": "581.57",
        "comfyui": "0.3.60",
        "nodes": [{"name": "nodes-a", "git_rev": "abc123", "version": "1.2.0"}],
        "captured": "2026-12-20T00:00:00Z",
    })
}

/// Inputs of a build committed at `committed` (Unix seconds) whose trailers claim no fix, its
/// ComfyUI's PyTorch `pytorch`.
fn inputs(committed: i64, pytorch: &str) -> EnvInputs {
    EnvInputs {
        suite_version: "0.1.0".into(),
        suite_commit: Some("a".repeat(40)),
        suite_committed: Some(committed),
        suite_fixes: Some(Vec::new()),
        capture: Some(capture(pytorch)),
        git: Some("2.47.1.windows.1".into()),
        git_lfs: Some("3.6.1".into()),
        models: vec![("a.safetensors".into(), "11".repeat(32))],
        suite_toml: Some("[caps]\nmonthly = 20\n".into()),
        hash_key: [1; 32],
        ..EnvInputs::default()
    }
}

/// How many environment records `env`'s store holds.
fn stored_records(env: &TestEnv) -> i64 {
    let conn = Connection::open_with_flags(store_path(env), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("the store");
    conn.query_row("SELECT COUNT(*) FROM env_records", [], |r| r.get(0))
        .unwrap()
}

/// QA-110: a record is stored once per distinct hash, however many runs name it; a different
/// environment is a second record.
#[tokio::test] // spec: QA-110
async fn equal_records_are_stored_once() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let one = EnvRecord::of(&inputs(1_700_000_000, "2.11.0+cu130"));
    let same = EnvRecord::of(&inputs(1_700_000_000, "2.11.0+cu130"));
    assert_eq!(one.hash(), same.hash());
    assert_eq!(d.keep_record(&one), d.keep_record(&same));

    // Two runs in one environment: two rows, one record.
    for key in ["j1", "j2"] {
        d.run_opened("job:test", key);
        d.run_recorded("job:test", key, None).await;
        d.run_closed("job:test", key, true);
    }
    d.store().flush();
    let runs = d.store().runs();
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[0].env_hash, runs[1].env_hash);
    assert!(
        runs.iter()
            .all(|r| r.ok == Some(true) && r.ended_ms.is_some())
    );
    assert_eq!(stored_records(&env), 2, "the fixed record and the core's");

    let other = EnvRecord::of(&inputs(1_700_000_000, "2.7.0+cu128"));
    assert_ne!(other.hash(), one.hash());
    d.keep_record(&other);
    d.keep_record(&other);
    d.store().flush();
    assert_eq!(stored_records(&env), 3);

    // Another core over the same store writes nothing it already holds.
    drop(d);
    let d = diagnostics(&env, &clock);
    d.keep_record(&one);
    d.store().flush();
    assert_eq!(stored_records(&env), 3);
}

/// QA-110: a changed setting is named by its key; the record keeps only its value's hash, so
/// the value is in neither the record nor what changed.
#[test] // spec: QA-110
fn a_setting_change_names_the_key_not_the_value() {
    let mut before = inputs(1, "2.11.0+cu130");
    before.suite_toml = Some("[caps]\nmonthly = 20\n[comfy]\nextra = \"value-before-x\"\n".into());
    let mut after = before.clone();
    after.suite_toml = Some("[caps]\nmonthly = 20\n[comfy]\nextra = \"value-after-y\"\n".into());
    let (older, newer) = (EnvRecord::of(&before), EnvRecord::of(&after));
    assert_eq!(changed(&older, &newer), ["settings.comfy.extra"]);
    for record in [&older, &newer] {
        let text = record.to_json();
        assert!(
            !text.contains("value-before-x") && !text.contains("value-after-y"),
            "{text}"
        );
        assert_eq!(record.settings["comfy.extra"].len(), 64, "a SHA-256");
    }
    assert!(changed(&older, &older).is_empty());

    // The other fields are named by their paths, a list's entries by their names.
    let mut cpu = before.clone();
    cpu.capture = Some(capture("2.11.0+cpu"));
    cpu.models = vec![("a.safetensors".into(), "22".repeat(32))];
    assert_eq!(
        changed(&older, &EnvRecord::of(&cpu)),
        ["models.a.safetensors", "torch.cuda", "torch.version"]
    );
}

/// CORE-164, QA-110: a job's record lists the model files its graph names, with the hashes
/// the inventory gave them, never read from the files again (they aren't there; each hash is
/// one only the inventory gave); a file the graph doesn't name, or with no hash (a cloud
/// placeholder), is left out, and a model is named by its file name. Only a `comfy.prompt`
/// job has a graph.
#[test] // spec: QA-110, CORE-164
fn model_hash_comes_from_the_inventory() {
    let file = |path: &str, sha256: Option<String>| ModelFile {
        path: path.into(),
        size: 1,
        sha256,
        family: None,
        file_key: None,
    };
    let used = |file: &str| ModelRef {
        node: "1".into(),
        input: "ckpt_name".into(),
        file: file.into(),
    };
    let given = "ab".repeat(32);
    let files = [
        file(r"checkpoints\sub\a.safetensors", Some(given.clone())),
        file(r"checkpoints\unused.safetensors", Some("ef".repeat(32))),
        file(r"loras\cloud.safetensors", None),
    ];
    let models = models_used(
        &files,
        &[
            used("sub/a.safetensors"),
            used("cloud.safetensors"),
            used("SUB/A.safetensors"),
            used("missing.safetensors"),
        ],
    );
    assert_eq!(models, [("a.safetensors".to_string(), given.clone())]);
    let record = EnvRecord::of(&EnvInputs {
        models,
        ..EnvInputs::default()
    });
    assert_eq!(
        serde_json::to_value(&record.models).unwrap(),
        json!([{"id": "a.safetensors", "sha256": given}])
    );

    let graph = json!({"1": {"class_type": "CheckpointLoaderSimple",
                             "inputs": {"ckpt_name": "sub/a.safetensors"}}});
    let args = json!({"graph": graph});
    assert_eq!(Diagnostics::job_graph(PROMPT_KIND, &args), Some(&graph));
    for kind in ["comfy.inventory", "comfy.install_node", "test.job"] {
        assert_eq!(Diagnostics::job_graph(kind, &args), None, "{kind}");
    }
}

/// QA-110: nodes and models are sorted, so the same environment in another order hashes the
/// same.
#[test] // spec: QA-110
fn order_does_not_change_the_hash() {
    let mut one = inputs(1, "2.11.0+cu130");
    one.capture = Some(json!({"nodes": [
        {"name": "b", "version": "1"}, {"name": "a", "version": "2"}]}));
    one.models = vec![("b".into(), "22".repeat(32)), ("a".into(), "11".repeat(32))];
    let mut two = one.clone();
    two.capture = Some(json!({"nodes": [
        {"name": "a", "version": "2"}, {"name": "b", "version": "1"}]}));
    two.models.reverse();
    assert_eq!(EnvRecord::of(&one).hash(), EnvRecord::of(&two).hash());
}

/// QA-110: a setting's value is kept as its HMAC under this install's key (the store's): the
/// same value hashes the same within one store, across its opens, and differently under
/// another store's key.
#[tokio::test] // spec: QA-110
async fn settings_hash_under_the_install_key() {
    let env = TestEnv::new();
    env.suite_toml_set("[caps]\nmonthly = 20\n");
    let clock = FakeClock::new();
    let first = diagnostics(&env, &clock).environment(None).await;
    let key = |d: &Diagnostics| d.store().env_key();
    let d = diagnostics(&env, &clock);
    let again = d.environment(None).await;
    assert_eq!(
        first.settings["caps.monthly"],
        again.settings["caps.monthly"]
    );
    let kept = key(&d);
    drop(d);
    assert_eq!(key(&diagnostics(&env, &clock)), kept, "kept across opens");

    let other = TestEnv::new();
    other.suite_toml_set("[caps]\nmonthly = 20\n");
    let d = diagnostics(&other, &clock);
    assert_ne!(key(&d), kept);
    let elsewhere = d.environment(None).await;
    assert_ne!(
        elsewhere.settings["caps.monthly"],
        first.settings["caps.monthly"]
    );
    // Under fixed inputs: the key alone changes the hash.
    let (mut a, mut b) = (inputs(1, "2.11.0+cu130"), inputs(1, "2.11.0+cu130"));
    a.hash_key = [1; 32];
    b.hash_key = [2; 32];
    assert_ne!(
        EnvRecord::of(&a).settings["caps.monthly"],
        EnvRecord::of(&b).settings["caps.monthly"]
    );
    assert_eq!(EnvRecord::of(&a), EnvRecord::of(&a.clone()));
}

/// QA-110: the record holds no user path. Every input holds the fixture profile path, and
/// none of it is in the record.
#[test] // spec: QA-110
fn record_has_no_user_path() {
    let p = |rest: &str| format!(r"{PROFILE}\{rest}");
    let inputs = EnvInputs {
        suite_version: p("0.1.0"),
        suite_commit: Some(p(&"a".repeat(40))),
        suite_committed: Some(1),
        apps: [(p("lil-image"), p("0.1.0+local"))].into(),
        windows_build: Some(p("26100")),
        driver: Some(p("581.57")),
        capture: Some(json!({
            "system_stats": {"system": {"pytorch_version": p("2.11.0+cu130")}},
            "driver": p("581.57"),
            "comfyui": p("0.3.60"),
            "nodes": [{"name": p("nodes-a"), "git_rev": p("abc"), "version": p("1.0")}],
            "captured": p("x"),
        })),
        suite_fixes: Some(vec![p("F-0a1b2c@1")]),
        git: Some(p("2.47.1.windows.1")),
        git_lfs: Some(p("3.6.1")),
        models: vec![(p(r"models\a.safetensors"), "cd".repeat(32))],
        suite_toml: Some(format!(
            "[workspaces]\ndefault = '{}'\n[paths]\n'{}' = '{}'\n",
            p(r"Documents\LILITH"),
            p("key"),
            p("value")
        )),
        hash_key: [3; 32],
    };
    let record = EnvRecord::of(&inputs);
    let text = record.to_json();
    for word in ["Users", "Fake", r"C:\", "Documents"] {
        assert!(!text.contains(word), "{word} in {text}");
    }
    assert!(
        changed(&record, &EnvRecord::of(&EnvInputs::default()))
            .iter()
            .all(|f| !f.contains("Fake") && !f.contains("Users"))
    );
    // What is kept is the last part of each.
    assert_eq!(record.suite.version, "0.1.0");
    assert_eq!(record.torch.cuda.as_deref(), Some("13.0"));
    assert_eq!(record.comfyui.nodes[0].name, "nodes-a");
    assert_eq!(record.models[0].id, "a.safetensors");
    assert!(record.settings.contains_key("workspaces.default"));
    assert_eq!(record.suite.fixes, Some(vec!["F-0a1b2c@1".to_string()]));
}

/// Appendix M "Known issues": KI-1 (`check.torch_build`, `torch.cuda` below 13) matches a
/// finding whose occurrence happened under a stored record with CUDA 12.8 (as PyTorch writes
/// it), and not one under CUDA 13.0.
#[test] // spec: QA-110
fn a_known_issue_matches_a_stored_record() {
    let matched = |pytorch: &str| {
        let env = TestEnv::new();
        let clock = FakeClock::new();
        let d = diagnostics(&env, &clock);
        let record = EnvRecord::of(&inputs(1, pytorch));
        d.keep_record(&record);
        let place = Place::new(Component::Engine, "comfyui");
        d.report(
            &codes::CHECK_TORCH_BUILD,
            place.clone(),
            "the PyTorch build is below the floor",
            Value::Null,
        );
        let id = finding_id(codes::CHECK_TORCH_BUILD.code, &place);
        let finding = d.finding(&id).expect("the finding").finding;
        assert_eq!(
            d.env_record(&record.hash()).unwrap()["torch"]["cuda"],
            json!(record.torch.cuda),
            "stored as recorded"
        );
        for_finding(&d, &finding).map(|issue| issue.id.clone())
    };
    assert_eq!(matched("2.7.0+cu128").as_deref(), Some("KI-1"));
    assert_eq!(matched("2.11.0+cu130"), None);
}

/// Appendix M "Claims from commits": an occurrence counts against a claim when the build it
/// happened under holds the fix, by the fix claims its record names (`suite.fixes`, each id
/// with its number of fix commits), whatever the commit times say:
/// - a build that holds the claiming build's fix commit for the id hits the problem: no claim,
///   even when the claiming commit is a rebased copy of the fix with a later time than that
///   build's;
/// - a newer build that doesn't name it hits the problem after the commit: still claimed;
/// - a record without the set (no git) counts by its commit time: older than the commit, still
///   claimed.
#[test] // spec: QA-114, QA-110
fn the_builds_fix_claims_decide_a_claim() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let now_s = ms(clock.utc_now()) / 1000;
    let place = |n: u8| Place::new(Component::Workspace, &format!("{n:016x}"));
    let id = |n: u8| finding_id(codes::USAGE_PENDING.code, &place(n));
    let hit_under = |n: u8, fixes: Option<Vec<String>>, committed: i64| {
        let mut build = inputs(committed, "2.11.0+cu130");
        build.suite_fixes = fixes;
        d.keep_record(&EnvRecord::of(&build));
        clock.advance(Duration::from_secs(1));
        d.report(&codes::USAGE_PENDING, place(n), "pending", Value::Null);
    };
    // The fix as the claiming build has it: rebased, so committed after every build below.
    let commit_ms = (now_s + 3600) * 1000;
    // 1: a build that holds the fix (an earlier copy of it), committed an hour before.
    hit_under(1, Some(vec![format!("{}@1", id(1))]), now_s);
    // 2: a newer build without it, its problem after the commit's time.
    clock.advance(Duration::from_secs(7200));
    hit_under(2, Some(vec![format!("{}@1", id(1))]), now_s + 7200);
    // 3: a build with no git, committed before the fix, its problem after the commit's time.
    hit_under(3, None, now_s - 60);

    let claims: Vec<(String, i64, u32)> = (1..=3).map(|n| (id(n), commit_ms, 1)).collect();
    let claimed = d.claim_from_build(&claims, "0.2.0+local");
    let mut ids: Vec<&str> = claimed.iter().map(|f| f.id.as_str()).collect();
    ids.sort_unstable();
    let mut want = vec![id(2), id(3)];
    want.sort();
    assert_eq!(ids, want, "{claimed:?}");
    assert!(claimed.iter().all(|f| f.state == State::Verifying));
    assert_eq!(d.finding(&id(1)).unwrap().finding.claim, None);
}

/// A [`Diagnostics`] with one finding and what its claims from commits do: `hit(fixes)` reports
/// the problem under a build whose `suite.fixes` is `fixes`, and `claim(at, n)` runs the
/// claims of a build whose fix for it is the `n`-th commit naming it, committed `at` seconds
/// from the start, telling whether the finding was claimed.
struct Claims {
    clock: Arc<FakeClock>,
    d: Arc<Diagnostics>,
    place: Place,
    id: String,
    start_s: i64,
    _env: TestEnv,
}

impl Claims {
    fn new() -> Claims {
        let env = TestEnv::new();
        let clock = FakeClock::new();
        let d = diagnostics(&env, &clock);
        let place = Place::new(Component::Workspace, &format!("{:016x}", 7));
        let id = finding_id(codes::USAGE_PENDING.code, &place);
        let start_s = ms(clock.utc_now()) / 1000;
        Claims {
            clock,
            d,
            place,
            id,
            start_s,
            _env: env,
        }
    }

    fn hit(&self, fixes: &[u32]) {
        let mut build = inputs(self.start_s, "2.11.0+cu130");
        build.suite_fixes = Some(fixes.iter().map(|n| format!("{}@{n}", self.id)).collect());
        self.d.keep_record(&EnvRecord::of(&build));
        self.clock.advance(Duration::from_secs(1));
        self.d.report(
            &codes::USAGE_PENDING,
            self.place.clone(),
            "pending",
            Value::Null,
        );
    }

    fn claim(&self, at_s: i64, n: u32) -> bool {
        let claims = [(self.id.clone(), (self.start_s + at_s) * 1000, n)];
        let claimed = self.d.claim_from_build(&claims, "0.2.0+local");
        assert!(
            claimed
                .iter()
                .all(|f| f.id == self.id && f.state == State::Verifying)
        );
        !claimed.is_empty()
    }

    fn state(&self) -> State {
        self.d.finding(&self.id).unwrap().finding.state
    }
}

/// Appendix M "Claims from commits": a first fix that failed doesn't block the next one. The
/// first fix commit claims the finding; the problem comes back under a build holding it
/// (`F-<id>@1`), so that fix claims it no more; a second fix commit (`@2`) claims it, the old
/// occurrence under `@1` not counting; the problem coming back under an `@2` build counts
/// against that claim too.
#[test] // spec: QA-114, QA-110
fn a_new_fix_commit_claims_after_a_failed_one() {
    let c = Claims::new();
    c.hit(&[]);
    assert!(c.claim(60, 1), "the first fix");
    c.clock.advance(Duration::from_secs(120));
    c.hit(&[1]);
    assert_eq!(c.state(), State::CameBack);
    assert!(!c.claim(60, 1), "the first fix failed");
    assert!(c.claim(600, 2), "the second fix");
    c.clock.advance(Duration::from_secs(1200));
    c.hit(&[2]);
    assert_eq!(c.state(), State::CameBack);
    assert!(!c.claim(600, 2), "the second fix failed too");
    assert!(c.claim(3600, 3), "a third");
}

/// Appendix M "Claims from commits": a rebased copy of a fix keeps its number, whatever its
/// time. The fix (`@1`) claims the finding; the problem comes back under a build holding it;
/// a rebased copy of the same commit, committed an hour later and still the first commit
/// naming the id, doesn't claim it again.
#[test] // spec: QA-114, QA-110
fn a_rebased_fix_keeps_its_number() {
    let c = Claims::new();
    c.hit(&[]);
    assert!(c.claim(60, 1), "the fix");
    c.clock.advance(Duration::from_secs(120));
    c.hit(&[1]);
    assert_eq!(c.state(), State::CameBack);
    assert!(!c.claim(3600, 1), "its rebased copy");
}

/// QA-110: an occurrence reported in a run's span before its record is taken gets the record
/// once it is taken; one in a child span of the run's gets it too, and the run names both
/// findings.
#[tokio::test] // spec: QA-110
async fn an_occurrence_before_the_record_gets_it() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&env, &clock);
    let span = bus.open_span(SpanKind::Internal, Vec::new());
    let (a, b) = (
        Place::new(Component::Workspace, "00000000000000aa"),
        Place::new(Component::Workspace, "00000000000000bb"),
    );
    let hash = span
        .clone()
        .scope(async {
            d.run_opened(CORE_START, "s1");
            d.report(&codes::USAGE_PENDING, a.clone(), "early", Value::Null);
            let child = bus.open_span(SpanKind::Internal, Vec::new());
            child
                .clone()
                .scope(async {
                    d.report(&codes::USAGE_PENDING, b.clone(), "early", Value::Null);
                })
                .await;
            bus.end_span(&child);
            let hash = d.run_recorded(CORE_START, "s1", None).await;
            d.run_closed(CORE_START, "s1", true);
            hash
        })
        .await;
    bus.end_span(&span);
    d.store().flush();
    for place in [&a, &b] {
        let key = lil_core::diagnostics::finding_key(codes::USAGE_PENDING.code, place);
        assert_eq!(
            read(
                &env,
                "SELECT env_record FROM occurrences WHERE finding = ?1",
                &key
            )
            .as_deref(),
            Some(hash.as_str()),
            "{place:?}"
        );
    }
    let run = d.store().runs().pop().expect("the run");
    let named: Vec<String> = serde_json::from_str(run.findings.as_deref().unwrap()).unwrap();
    assert_eq!(named.len(), 2, "{run:?}");
    assert_eq!(run.env_hash.as_deref(), Some(hash.as_str()));
}

/// QA-110: the core answers on its pipe while its start's record is still being taken (held
/// at a fail point here), and the start's run is written with its record once it is.
#[test] // spec: QA-110
fn the_pipe_does_not_wait_for_the_start_record() {
    let env = TestEnv::new();
    let failpoints = FailPoints::none();
    let (release, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    let waited_out = Arc::new(AtomicBool::new(false));
    let timed_out = waited_out.clone();
    failpoints.on(
        "diagnostics.before_env_record",
        Box::new(move || {
            let got = held.lock().unwrap().recv_timeout(DEADLINE);
            if got.is_err() {
                timed_out.store(true, Ordering::SeqCst);
            }
            Ok(())
        }),
    );
    let _core = core(&env, failpoints);
    let mut pipe = lil_testkit::RawPipe::connect(&env);
    assert_eq!(pipe.hello(json!({}))["result"]["status"], "ok");
    assert!(
        !waited_out.load(Ordering::SeqCst),
        "the pipe answered only once the record's wait ran out"
    );
    let start = "SELECT env_hash FROM runs WHERE kind = ?1";
    assert_eq!(read(&env, start, CORE_START), None, "no record yet");
    release.send(()).unwrap();
    let begun = Instant::now();
    while read(&env, start, CORE_START).is_none() {
        assert!(begun.elapsed() < DEADLINE, "the start's record never came");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!waited_out.load(Ordering::SeqCst));
    let ended = "SELECT CAST(ended AS TEXT) FROM runs WHERE kind = ?1";
    assert!(
        read(&env, ended, CORE_START).is_some(),
        "ended with its record"
    );
}

/// Appendix M "A finding": `diagnostics.finding` on a finding whose occurrence happened under
/// a record that meets KI-1's condition names the known issue, through a core.
#[test] // spec: QA-110
fn the_finding_tool_names_a_known_issue() {
    let env = TestEnv::new();
    let place = Place::new(Component::Check, "torch_build");
    let id = finding_id(codes::CHECK_TORCH_BUILD.code, &place);
    {
        let d = diagnostics(&env, &FakeClock::new());
        d.keep_record(&EnvRecord::of(&inputs(1, "2.7.0+cu128")));
        d.report(
            &codes::CHECK_TORCH_BUILD,
            place,
            "the PyTorch build is below the floor",
            Value::Null,
        );
        d.store().flush();
    }
    let _core = core(&env, FailPoints::none());
    let mut pipe = lil_testkit::RawPipe::connect(&env);
    assert_eq!(pipe.hello(json!({}))["result"]["status"], "ok");
    let answer = pipe.tool_ok("diagnostics.finding", json!({"id": id}), None);
    assert_eq!(answer["finding"]["known_issue"], "KI-1", "{answer}");
    assert_eq!(answer["known_issue"]["id"], "KI-1", "{answer}");
}

/// QA-110: a core start and each job's run are `runs` rows, each naming a stored record; the
/// core start's runs in its own span.
#[test] // spec: QA-110
fn a_core_start_and_a_job_are_runs() {
    let env = TestEnv::new();
    let job_id = {
        let _core = core(&env, FailPoints::none());
        let mut pipe = lil_testkit::RawPipe::connect(&env);
        assert_eq!(pipe.hello(json!({}))["result"]["status"], "ok");
        let job = pipe.tool_ok("test.job", json!({"lane": "cpu"}), Some("k1"))["job"].clone();
        let id = job["job_id"].as_str().unwrap().to_string();
        let waited = pipe.tool_ok("job.wait", json!({"job_id": id, "timeout_s": 30}), None);
        assert_eq!(waited["job"]["status"], "succeeded", "{waited}");
        id
    };
    let clock: Arc<dyn Clock> = FakeClock::new();
    let runs = Store::open(&store_path(&env), clock).runs();
    let conn = Connection::open_with_flags(store_path(&env), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("the store");
    let starts: Vec<_> = runs.iter().filter(|r| r.kind == CORE_START).collect();
    assert_eq!(starts.len(), 1, "{runs:?}");
    assert_eq!(starts[0].key.len(), 16, "keyed by its span: {runs:?}");
    let jobs: Vec<_> = runs.iter().filter(|r| r.key == job_id).collect();
    assert_eq!(jobs.len(), 1, "{runs:?}");
    assert!(jobs[0].kind.starts_with("job:"), "{runs:?}");
    for run in [starts[0], jobs[0]] {
        assert!(
            run.ended_ms.is_some() && run.ok == Some(true),
            "ended ok: {run:?}"
        );
        let hash = run.env_hash.as_deref().expect("its record");
        let record: String = conn
            .query_row(
                "SELECT record FROM env_records WHERE hash = ?1",
                [hash],
                |r| r.get(0),
            )
            .expect("a stored record");
        let record: Value = serde_json::from_str(&record).unwrap();
        assert!(record["suite"]["version"].is_string(), "{record}");
        assert_eq!(
            record["models"],
            json!([]),
            "a test job uses none: {record}"
        );
        assert!(run.findings.is_some(), "its findings: {run:?}");
    }
}
