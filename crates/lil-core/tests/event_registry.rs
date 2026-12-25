//! Build check 1 (QA-107, PDF-R4): every event kind the core publishes is declared in the event
//! registry (`lil_protocol::events_registry`), and an undeclared one is caught: by a scan of
//! `lil-core/src` for each `"kind": …` the code writes, and by the bus at every publish (a panic
//! in test and dev builds, a count in a stable build, QA-117). The scan's sites the registry
//! can't vouch for are counted per file against the allow list (PDF-R3).

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use lil_core::events::EventBus;
use lil_platform::BUILD_CHANNEL;
use lil_protocol::events_registry::{self, ANY_KIND, EVENTS, NO_KIND, REGISTRY_VERSION};
use lil_testkit::FakeClock;
use lil_testkit::diagnostics_allow::{self, AllowRow, EVENT_KIND};
use serde_json::{Value, json};

/// The source folder the scan reads, relative to the workspace root.
const SRC: &str = "crates/lil-core/src";

/// One `"kind": …` the scan found: its file, line and the value's text.
#[derive(Debug)]
struct Site {
    file: String,
    line: usize,
    value: String,
}

/// Every `"kind":` key in the production code of `lil-core/src` (test modules left out,
/// whole-line comments skipped), with the text that follows it: a string literal (`"status"`)
/// or an expression (`kind`).
fn kind_sites() -> Vec<Site> {
    let mut sites = Vec::new();
    for (file, text) in diagnostics_allow::production_sources(SRC) {
        let code: Vec<&str> = text
            .lines()
            .map(|l| {
                if l.trim_start().starts_with("//") {
                    ""
                } else {
                    l
                }
            })
            .collect();
        let code = code.join("\n");
        let mut at = 0;
        while let Some(i) = code[at..].find("\"kind\":") {
            let pos = at + i;
            at = pos + "\"kind\":".len();
            let rest = code[at..].trim_start();
            let value = match rest.strip_prefix('"') {
                Some(lit) => format!("\"{}\"", &lit[..lit.find('"').unwrap_or(lit.len())]),
                None => rest
                    .split([',', '}', '\n'])
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_string(),
            };
            let line = code[..pos].lines().count().max(1);
            sites.push(Site {
                file: file.clone(),
                line,
                value,
            });
        }
    }
    sites
}

/// Whether some registry entry declares `kind` (a literal's text, without its quotes).
fn declared_anywhere(kind: &str) -> bool {
    EVENTS.iter().any(|e| e.kind == kind && e.retired.is_none())
}

/// The sites the registry can't vouch for: a kind built at run time, or a literal no entry
/// declares. Each is let through only by its file's `event-kind` row in the allow list.
fn unvouched(sites: &[Site]) -> Vec<&Site> {
    sites
        .iter()
        .filter(|s| match s.value.strip_prefix('"') {
            Some(lit) => !declared_anywhere(lit.trim_end_matches('"')),
            None => true,
        })
        .collect()
}

#[test] // spec: QA-107
fn every_published_kind_is_declared() {
    let sites = kind_sites();
    assert!(
        sites.len() > 50,
        "the scan found only {} kind sites: is {SRC} still the core's source?",
        sites.len()
    );
    let unvouched = unvouched(&sites);
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    for s in &unvouched {
        *found.entry(s.file.clone()).or_default() += 1;
    }
    let rows = diagnostics_allow::read();
    let problems = diagnostics_allow::mismatches(&rows, EVENT_KIND, &found);
    let listed: Vec<String> = unvouched
        .iter()
        .map(|s| format!("{}:{}: \"kind\": {}", s.file, s.line, s.value))
        .collect();
    assert!(
        problems.is_empty(),
        "declare these kinds in lil-protocol's events_registry.rs, or count a kind built at \
         run time in {}:\n{}\nsites:\n{}",
        diagnostics_allow::PATH,
        problems.join("\n"),
        listed.join("\n")
    );
    // The bus's test hooks never appear in shipped code but where events.rs defines them: a
    // marker skips the registry, and a bus behaving as a stable build's only counts an
    // undeclared event.
    for (file, text) in diagnostics_allow::production_sources(SRC) {
        for hook in ["publish_marker", "behave_as_stable"] {
            let mut text = text.clone();
            if file == format!("{SRC}/events.rs") {
                let definition = format!("pub fn {hook}(");
                assert_eq!(
                    text.matches(&definition).count(),
                    1,
                    "{hook} is defined once"
                );
                text = text.replacen(&definition, "", 1);
            }
            assert!(!text.contains(hook), "{file} names the test hook {hook}");
        }
    }
}

/// Publishes `data` on `topic` and says whether the bus panicked.
fn panics(bus: &EventBus, topic: &str, data: Value) -> bool {
    catch_unwind(AssertUnwindSafe(|| bus.publish(topic, data))).is_err()
}

/// Whether this build panics on an undeclared event: a test or dev build with debug
/// assertions; a stable build counts it instead (PDF-R4).
fn checks_panic() -> bool {
    cfg!(debug_assertions) && BUILD_CHANNEL != "stable"
}

#[test] // spec: QA-107
fn undeclared_kind_panics_in_test_builds() {
    let bus = EventBus::new(FakeClock::new());
    let want = checks_panic();
    assert_eq!(
        panics(&bus, "jobs", json!({"kind": "no_such_kind"})),
        want,
        "an undeclared kind on a declared topic"
    );
    assert_eq!(
        panics(&bus, "no_such_topic", json!({"kind": "job"})),
        want,
        "an undeclared topic"
    );
    assert_eq!(
        panics(&bus, "jobs", json!({"job": {}})),
        want,
        "an event with no kind on a topic whose events have one"
    );
    // Each was counted before the check panicked, and the bus still works.
    assert_eq!(bus.unknown_count(), 3);
    assert!(!panics(&bus, "jobs", json!({"kind": "job", "job": {}})));
    assert!(!panics(
        &bus,
        "job:j_1",
        json!({"kind": "status", "job": {}})
    ));
    assert!(!panics(
        &bus,
        "preview:j_1",
        json!({"format": "png", "data_b64": ""})
    ));
    assert_eq!(bus.unknown_count(), 3, "declared events are not counted");
}

#[tokio::test] // spec: QA-107, QA-117
async fn undeclared_kind_is_counted_in_stable() {
    let bus = EventBus::new(FakeClock::new());
    bus.behave_as_stable();
    bus.subscribe(
        1,
        &["jobs".to_string(), "nope".to_string()],
        &BTreeMap::new(),
    )
    .await;
    assert!(!panics(&bus, "jobs", json!({"kind": "no_such_kind"})));
    assert!(!panics(&bus, "nope", json!({"kind": "job"})));
    assert_eq!(bus.unknown_count(), 2, "both counted as unknown");
    assert_eq!(bus.queued(1), 2, "and both still delivered");
    assert!(!panics(&bus, "jobs", json!({"kind": "job", "job": {}})));
    assert_eq!(bus.unknown_count(), 2, "a declared event isn't counted");
    assert_eq!(bus.queued(1), 3);
}

#[test] // spec: QA-107
fn per_id_topics_match_their_pattern() {
    // Every per-id topic the core publishes on is declared as a pattern.
    for (topic, kind, pattern) in [
        ("job:j_1", "status", "job:*"),
        ("job:j_00000000000000000001", "progress", "job:*"),
        ("project:sketchbook", "progress", "project:*"),
        ("preview:j_1", NO_KIND, "preview:*"),
        (
            "asset:lil://0123456789abcdef/sketchbook/prop_kite",
            "manifest",
            "asset:*",
        ),
        ("open_requests:image", NO_KIND, "open_requests:*"),
        ("test:a", "anything", "test:*"),
    ] {
        let entry = events_registry::lookup(topic, kind)
            .unwrap_or_else(|| panic!("{topic} {kind:?} is not declared"));
        assert_eq!(entry.topic, pattern, "{topic}");
    }
    // A pattern needs an id; a plain topic is matched whole, never as a prefix.
    for (topic, kind) in [
        ("job:", "status"),
        ("jobs:x", "job"),
        ("job", "status"),
        ("workspace:x", "rescan"),
        ("assets:x", "manifest"),
        ("preview:j_1", "status"),
    ] {
        assert!(
            events_registry::lookup(topic, kind).is_none(),
            "{topic} {kind:?} matched {:?}",
            events_registry::lookup(topic, kind)
        );
    }
    // Every entry names a valid topic, or a pattern `<name>:*`.
    for e in EVENTS {
        let name = e.topic.strip_suffix(":*").unwrap_or(e.topic);
        assert!(
            lil_protocol::is_valid_topic(name) && !name.contains(':'),
            "{e:?}"
        );
        assert!(
            e.kind != ANY_KIND || e.topic == "test:*",
            "only test.emit's topics take any kind: {e:?}"
        );
    }
}

/// Every (topic, kind) the registry has ever declared, frozen: a kind is retired, never
/// deleted, so each pair here stays in [`EVENTS`]; a new kind joins this list too.
const EVER_DECLARED: &[(&str, &str)] = &[
    ("workspace", "asset_changed"),
    ("workspace", "orphans"),
    ("workspace", "git_paused"),
    ("workspace", "git_resumed"),
    ("workspace", "rescan"),
    ("workspace", "default_changed"),
    ("workspace", "watcher_unavailable"),
    ("workspace", "volume_warning"),
    ("workspace", "instruction_file"),
    ("workspace", "collection"),
    ("asset:*", "created"),
    ("asset:*", "manifest"),
    ("asset:*", "candidate_run"),
    ("asset:*", "version_sealed"),
    ("asset:*", "status"),
    ("asset:*", "human_edit"),
    ("asset:*", "needs_repair"),
    ("asset:*", "missing"),
    ("asset:*", "notes_changed"),
    ("asset:*", "restored"),
    ("asset:*", "restore_failed"),
    ("asset:*", "deprecated"),
    ("asset:*", "mark"),
    ("asset:*", "moved"),
    ("asset:*", "trashed"),
    ("asset:*", "untrashed"),
    ("project:*", "progress"),
    ("project:*", "status"),
    ("project:*", "notes_changed"),
    ("project:*", "deprecated"),
    ("project:*", "mark"),
    ("project:*", "moved"),
    ("project:*", "trashed"),
    ("project:*", "untrashed"),
    ("jobs", "job"),
    ("jobs", "queue"),
    ("job:*", "status"),
    ("job:*", "progress"),
    ("job:*", "retrying"),
    ("job:*", "watchdog"),
    ("job:*", "unresponsive"),
    ("preview:*", NO_KIND),
    ("engines", "status"),
    ("engines", "outside_job"),
    ("engines", "restart_needed"),
    ("confirmations", "pending"),
    ("confirmations", "answered"),
    ("confirmations", "expired"),
    ("confirmations", "cancelled"),
    ("usage", "record"),
    ("caps", "alert"),
    ("caps", "changed"),
    ("caps", "invalid"),
    ("caps", "changed_outside"),
    ("telemetry", "sample"),
    ("telemetry", "alert"),
    ("telemetry", "alert_cleared"),
    ("resources", "saved"),
    ("resources", "deleted"),
    ("open_requests:*", NO_KIND),
    ("thumbs", "ready"),
    ("thumbs", "icon"),
    ("inbox", "watching"),
    ("inbox", "new"),
    ("inbox", "kept"),
    ("inbox", "dismissed"),
    ("desktop", "fullscreen"),
    ("desktop", "resumed"),
    ("desktop", "settings"),
    ("backups", "backup_changed"),
    ("backups", "integrity_mismatch"),
    ("diagnostics", "error"),
    ("diagnostics", "slow_operation"),
    ("diagnostics", "failure"),
    ("diagnostics", "finding_changed"),
    ("diagnostics", "check_ran"),
    ("diagnostics", "fix_ran"),
    ("diagnostics", "clock_jump"),
    ("diagnostics", "health"),
    ("test:*", ANY_KIND),
];

#[test] // spec: QA-107
fn retired_kind_names_are_never_reused() {
    for &(topic, kind) in EVER_DECLARED {
        assert!(
            EVENTS.iter().any(|e| e.topic == topic && e.kind == kind),
            "{topic} {kind:?} was declared once: retire it (`retired: Some(<version>)`), never \
             delete it"
        );
    }
    for e in EVENTS {
        assert!(
            EVER_DECLARED.contains(&(e.topic, e.kind)),
            "{e:?} is new: add it to EVER_DECLARED"
        );
    }
    // A retired kind stays in the table, so a kind declared again under its name would be a
    // second entry for the same topic and kind.
    let mut seen = BTreeMap::new();
    for e in EVENTS {
        if let Some(earlier) = seen.insert((e.topic, e.kind), e) {
            panic!("{e:?} reuses the name of {earlier:?}");
        }
        assert!(
            (1..=REGISTRY_VERSION).contains(&e.added),
            "added in a version the registry hasn't reached: {e:?}"
        );
        if let Some(retired) = e.retired {
            assert!(
                e.added < retired && retired <= REGISTRY_VERSION,
                "retired out of order: {e:?}"
            );
        }
        assert!(!e.rule.is_empty(), "every kind names its rule: {e:?}");
    }
}

fn row(check: &str, file: &str, count: usize) -> AllowRow {
    AllowRow {
        check: check.to_string(),
        file: file.to_string(),
        count,
        plan: "plan DF Task 4".to_string(),
        reason: "a test row".to_string(),
    }
}

fn found(pairs: &[(&str, usize)]) -> BTreeMap<String, usize> {
    pairs.iter().map(|(f, n)| ((*f).to_string(), *n)).collect()
}

#[test] // spec: QA-122
fn allow_list_rows_match_exactly() {
    let rows = [row(EVENT_KIND, "a.rs", 2), row("failure-mode", "b.rs", 1)];
    let check =
        |pairs: &[(&str, usize)]| diagnostics_allow::mismatches(&rows, EVENT_KIND, &found(pairs));
    // Equal: nothing to say. Another check's rows are not this check's business.
    assert_eq!(check(&[("a.rs", 2)]), Vec::<String>::new());
    // More sites than the row allows.
    assert_eq!(
        check(&[("a.rs", 3)]).len(),
        1,
        "{:?}",
        check(&[("a.rs", 3)])
    );
    // Fewer: the row must come down in the same change.
    assert_eq!(
        check(&[("a.rs", 1)]).len(),
        1,
        "{:?}",
        check(&[("a.rs", 1)])
    );
    // A row that matches nothing.
    assert_eq!(check(&[]).len(), 1, "{:?}", check(&[]));
    // A file with sites and no row.
    assert_eq!(
        check(&[("a.rs", 2), ("c.rs", 1)]).len(),
        1,
        "{:?}",
        check(&[("a.rs", 2), ("c.rs", 1)])
    );

    // The file's format: the five keys, a known check, a count of at least 1, a plan that
    // names one (or `none` for what is not an event), one row per check and file.
    let good = "[[allow]]\ncheck = \"event-kind\"\nfile = \"crates/x.rs\"\ncount = 1\n\
                plan = \"plan DF Task 4\"\nreason = \"r\"\n";
    assert_eq!(
        diagnostics_allow::parse(good).expect("a good row"),
        [AllowRow {
            check: EVENT_KIND.to_string(),
            file: "crates/x.rs".to_string(),
            count: 1,
            plan: "plan DF Task 4".to_string(),
            reason: "r".to_string(),
        }]
    );
    let none = good.replace("plan DF Task 4", "none").replace(
        "reason = \"r\"",
        "reason = \"not an event: a record's kind\"",
    );
    assert_eq!(
        diagnostics_allow::parse(&none).expect("a row of what is not an event")[0].plan,
        "none"
    );
    assert_eq!(diagnostics_allow::parse("").expect("an empty list"), []);
    for bad in [
        good.replace("event-kind", "no-such-check"),
        good.replace("count = 1", "count = 0"),
        good.replace("reason = \"r\"\n", ""),
        good.replace("reason = \"r\"", "reason = \"r\"\nextra = 1"),
        good.replace("crates/x.rs", "crates\\\\x.rs"),
        // `none` only for what is not an event; any other plan is named `plan …`.
        good.replace("plan DF Task 4", "none"),
        none.replace("not an event:", "built at run time:"),
        good.replace("plan DF Task 4", "DF"),
        format!("{good}{good}"),
    ] {
        assert!(diagnostics_allow::parse(&bad).is_err(), "accepted:\n{bad}");
    }

    // The real list reads, and every row names a file that exists.
    let root = diagnostics_allow::workspace_root();
    for r in diagnostics_allow::read() {
        assert!(root.join(&r.file).is_file(), "{r:?} names no file");
    }
}
