//! The shareable and the full form, the preview, save and discard, most of them through a real
//! core, and whether the folder a bundle is saved in is synced.

use super::*;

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
