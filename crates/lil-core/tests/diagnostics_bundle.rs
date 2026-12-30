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
//!
//! This file holds the fixtures that the modules under `diagnostics_bundle/` share.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use common::diagnostics::{
    created_ago, open_run, path_of, session_without_workspace as session, tree, wait_done,
};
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
use lil_protocol::{CallerKind, Cover, codes};
use lil_testkit::files::write_file;
use lil_testkit::{CoreFixture, FakeClock, RawPipe, SeqIds, TestEnv};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

#[path = "diagnostics_bundle/app_files.rs"]
mod app_files;
#[path = "diagnostics_bundle/contents.rs"]
mod contents;
#[path = "diagnostics_bundle/folder.rs"]
mod folder;
#[path = "diagnostics_bundle/forms.rs"]
mod forms;
#[path = "diagnostics_bundle/full_run.rs"]
mod full_run;
#[path = "diagnostics_bundle/hiding.rs"]
mod hiding;
#[path = "diagnostics_bundle/names.rs"]
mod names;
#[path = "diagnostics_bundle/picked_folder.rs"]
mod picked_folder;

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

/// The entries of `found` as one text.
fn joined(found: &BTreeMap<String, String>) -> String {
    found
        .iter()
        .map(|(name, text)| format!("== {name}\n{text}\n"))
        .collect()
}
