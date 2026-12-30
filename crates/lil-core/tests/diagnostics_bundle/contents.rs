//! What a bundle holds, in process: Diagnostics' health first, the log lines of an incident
//! across day files, a finding's occurrences with their environment, the preview's warning and
//! its age, and the finding for a file that the bundle leaves out.

use super::*;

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
