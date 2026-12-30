//! What the shareable bundle hides, whichever source holds it: the profile's folder, folder and
//! user names, a confirmation, the event log, what a crash said, and the names of files, nodes
//! and models.

use super::*;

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
