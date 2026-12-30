//! A leak through a new channel: a full run, and the names given to the tools, looked for in
//! every file, row and log line that is left.

use super::*;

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
    if !in_own_process("full_run::a_full_run_leaks_no_profile_path_or_project_title") {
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
