//! A prompt is private: it is only in the job's arguments, in the graph ComfyUI got, in the
//! pictures and in the recipe. Pictures are made, fail in the sampler, are refused by ComfyUI, are
//! cancelled and are finished, which fails too, with a mark in both texts; then every log line,
//! event, answer and file is read.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lil_testkit::{FakeFailure, RawPipe};
use serde_json::{Value, json};

use super::pictures::*;

/// What stands in the prompt and in the negative prompt of every request here.
const MARK: &str = "zebra-striped teapot";

/// What this process logs, all of it.
#[derive(Clone, Default)]
struct Logged(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logged {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Set, to anything, in the process of its own that [`logged`] starts.
const OWN_PROCESS: &str = "LIL_IMAGE_LOG_TEST";

/// What this process logs from now on, at every level, for the test `name`; `None` once the test
/// passed in a process of its own, which it needs because the log is process-wide.
fn logged(name: &str) -> Option<Logged> {
    if std::env::var_os(OWN_PROCESS).is_none() {
        let out = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env(OWN_PROCESS, "1")
            .output()
            .expect("the test binary starts");
        let text = [out.stdout, out.stderr].concat();
        let text = String::from_utf8_lossy(&text);
        let passed = text.contains("test result: ok. 1 passed");
        assert!(out.status.success() && passed, "{name}:\n{text}");
        return None;
    }
    let logs = Logged::default();
    let writer = logs.clone();
    tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .try_init()
        .expect("the only test of its process");
    Some(logs)
}

/// Every file under `dir` that holds the mark, also in its name, by its path below `root`; the
/// files in a zip too.
fn marked(root: &Path, dir: &Path, found: &mut BTreeSet<String>) {
    let holds = |bytes: &[u8]| String::from_utf8_lossy(bytes).contains(MARK);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = path.strip_prefix(root).unwrap().display().to_string();
        if path.is_dir() {
            marked(root, &path, found);
            continue;
        }
        let bytes = std::fs::read(&path).unwrap_or_default();
        if path.extension().is_some_and(|e| e == "zip") {
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i).unwrap();
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
                let entry = entry.name().unwrap().into_owned();
                if holds(&bytes) {
                    found.insert(format!("{name}/{entry}"));
                }
            }
        } else if holds(&bytes) || name.contains(MARK) {
            found.insert(name);
        }
    }
}

/// Both forms of the bundle of `job`, as they are previewed and as they are saved.
fn bundles(pipe: &mut RawPipe, job: &Value) {
    for form in ["shareable", "full"] {
        let args = json!({"job_id": job["job_id"], "preview": true, "form": form});
        let preview = pipe.tool_ok("diagnostics.bundle", args, Some(&key()));
        let args = json!({"preview": preview["preview"], "form": form});
        pipe.tool_ok("diagnostics.bundle_save", args, Some(&key()));
    }
}

#[test] // spec: IMG-142, IMG-187, QA-084, ARCH-060
fn the_prompt_gets_nowhere_else() {
    let Some(logs) = logged("private::the_prompt_gets_nowhere_else") else {
        return;
    };
    let mut rig = Rig::new();
    let mut watcher = session(&rig.env, &rig.ws);
    let all = watcher.call("lil/subscribe", json!({"topics": ["*"]}));
    assert_eq!(all["result"]["status"], "ok", "{all}");
    let words =
        json!({"prompt": format!("a {MARK} on a table"), "negative": format!("{MARK}, fog")});
    let args = with(request(2), words);

    let (_, works) = rig.ran(args.clone());
    // ComfyUI sends the inputs of the node that failed; some nodes quote them in their message.
    let message = format!("no idea what a {MARK} on a table is");
    let quotes = || FakeFailure::Execution {
        message: message.clone(),
    };
    rig.fake.fail_next(quotes());
    let (_, fails) = rig.ran(args.clone());
    let refused = json!({"message": "Value not in list", "details": MARK,
                         "extra_info": {"input_name": "text", "received_value": MARK}});
    rig.fake.fail_next(FakeFailure::Reject400 {
        node_errors: json!({"6": {"class_type": "CLIPTextEncode", "errors": [refused]}}),
    });
    let (_, refused) = rig.ran(args.clone());
    rig.fake.hold_next_after(1);
    let called = rig.generate(args);
    rig.until_saved(1);
    rig.cancel(&called);
    let cancelled = rig.done(&called);
    // A finish has the texts from the recipe of its draft.
    let draft = works["result"]["structured"]["ref"].as_str().unwrap();
    let called = rig.finish(draft);
    let finished = rig.done(&called);
    assert!(rig.graph_of(&called).to_string().contains(MARK));
    rig.fake.fail_next(quotes());
    let called = rig.finish(draft);
    let unfinished = rig.done(&called);

    let jobs = [
        (works, "succeeded"),
        (fails, "failed"),
        (refused, "failed"),
        (cancelled, "succeeded"),
        (finished, "succeeded"),
        (unfinished, "failed"),
    ];
    for (job, status) in &jobs {
        assert_eq!(job["status"], *status, "{job}");
        assert!(!job.to_string().contains(MARK), "{job}");
        bundles(&mut rig.pipe, job);
    }
    for tool in ["diagnostics.recent", "diagnostics.findings"] {
        let said = rig.pipe.tool_ok(tool, json!({}), None).to_string();
        assert!(!said.contains(MARK), "{tool}: {said}");
    }

    let mut events = 0;
    while let Some(event) = watcher.next_event(Duration::from_millis(500)) {
        assert!(!event.to_string().contains(MARK), "{event}");
        events += 1;
    }
    assert!(events > 20, "{events} events");

    let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(text.lines().count() > 20, "{text}");
    for line in text.lines().filter(|l| l.contains(MARK)) {
        let line: Value = serde_json::from_str(line).unwrap();
        // The suite's log takes nothing below INFO from a library (`lil_platform::logs`).
        let target = line["target"].as_str().unwrap();
        let below = ["DEBUG", "TRACE"].contains(&line["level"].as_str().unwrap());
        assert!(below && !target.starts_with("lil"), "{line}");
    }

    let mut found = BTreeSet::new();
    marked(rig.env.root(), rig.env.root(), &mut found);
    let of = |part: &str| found.iter().filter(|name| name.contains(part)).count();
    // The jobs' arguments, the recipes of the recorded runs of two assets, and of the bundles only
    // the full form's file for it, of the four calls that had the texts: a finish's holds its ref.
    let (jobs, recipes, full) = (of("state.db"), of(".manifest.json"), of("job_full.json"));
    assert!(jobs > 0, "{found:#?}");
    assert_eq!((recipes, of(".zip")), (2, 4), "{found:#?}");
    assert_eq!(found.len(), jobs + recipes + full, "{found:#?}");
}
