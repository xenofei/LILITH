//! The event log's history (APP-134, QA-106; Appendix M "The event log"): the core keeps every
//! event it publishes in the diagnostics store but APP-134's leave-outs, and
//! `diagnostics.events` reads them back, from before an app connected and from before the core
//! restarted.

use std::path::PathBuf;
use std::sync::Arc;

use lil_core::diagnostics::{Diagnostics, DiagnosticsSources, EventHistory, STORE_FILE, Store};
use lil_core::events::EventBus;
use lil_platform::Clock;
use lil_testkit::{CoreFixture, FakeClock, RawPipe, TestEnv};
use serde_json::{Value, json};

fn store_path(env: &TestEnv) -> PathBuf {
    env.env.local_dir().join(STORE_FILE)
}

/// Diagnostics over `env`'s store, its bus's events kept there as the server keeps them.
fn diagnostics(env: &TestEnv) -> (Arc<EventBus>, Arc<Diagnostics>) {
    let clock: Arc<dyn Clock> = FakeClock::new();
    let bus = Arc::new(EventBus::new(clock.clone()));
    let store = Store::open(&store_path(env), clock.clone());
    bus.set_sink(store.event_sink());
    let d = Diagnostics::new(
        env.env.clone(),
        clock,
        bus.clone(),
        DiagnosticsSources::default(),
        store,
    );
    (bus, d)
}

/// `(topic, seq, data)` of each event of the newest 1,000 kept, oldest first.
fn kept(d: &Diagnostics) -> Vec<(String, u64, Value)> {
    d.event_history(None, None, 1000)
        .events
        .into_iter()
        .map(|e| (e.event.topic, e.event.seq, e.event.data))
        .collect()
}

/// A `cli` session of `env`'s core.
fn session(env: &TestEnv) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({ "workspace": "none" }));
    assert_eq!(hello["result"]["status"], "ok", "hello: {hello}");
    pipe
}

/// Publishes `data` on `test:<topic>` through `test.emit`.
fn emit(pipe: &mut RawPipe, topic: &str, data: Value) {
    pipe.tool_ok("test.emit", json!({"topic": topic, "data": data}), None);
}

/// `(seq, data)` of each `test:<topic>` event `diagnostics.events` returns for `args`, and its
/// whole answer.
fn test_events(pipe: &mut RawPipe, topic: &str, args: Value) -> (Vec<(u64, Value)>, Value) {
    let history = pipe.tool_ok("diagnostics.events", args, None);
    let topic = format!("test:{topic}");
    let events = history["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["topic"] == topic.as_str())
        .map(|e| (e["seq"].as_u64().unwrap(), e["data"].clone()))
        .collect();
    (events, history)
}

#[test] // spec: APP-134, QA-106
fn event_log_skips_app_134_leave_outs() {
    let env = TestEnv::new();
    let (bus, d) = diagnostics(&env);
    let job = json!({"job_id": "j_1", "status": "running"});
    bus.publish("telemetry", json!({"kind": "sample", "snapshot": {}}));
    bus.publish("telemetry", json!({"kind": "alert", "alert": {"id": "a"}}));
    bus.publish("job:j_1", json!({"kind": "progress", "value": 1, "max": 2}));
    bus.publish("job:j_1", json!({"kind": "status", "job": job}));
    bus.publish("preview:j_1", json!({"format": "png", "data_b64": "AAAA"}));
    bus.publish("jobs", json!({"kind": "job", "job": job}));
    bus.publish(
        "engines",
        json!({"kind": "status", "engine": {"engine": "comfyui"}}),
    );
    assert_eq!(
        kept(&d),
        [
            (
                "telemetry".to_string(),
                2,
                json!({"kind": "alert", "alert": {"id": "a"}})
            ),
            ("jobs".to_string(), 1, json!({"kind": "job", "job": job})),
            (
                "engines".to_string(),
                1,
                json!({"kind": "status", "engine": {"engine": "comfyui"}})
            ),
        ]
    );
    // Left out by design, not dropped.
    assert_eq!(bus.dropped().store_queue_full, 0);
}

#[test] // spec: APP-134, QA-106, ARCH-072
fn per_job_watchdog_and_retrying_events_are_kept() {
    let env = TestEnv::new();
    let (bus, d) = diagnostics(&env);
    bus.publish("job:j_1", json!({"kind": "progress", "value": 1, "max": 2}));
    bus.publish(
        "job:j_1",
        json!({"kind": "retrying", "attempt": 2, "of": 3}),
    );
    bus.publish(
        "job:j_1",
        json!({"kind": "watchdog", "watchdog": "stalled"}),
    );
    bus.publish("job:j_1", json!({"kind": "unresponsive", "on": "comfyui"}));
    bus.publish(
        "job:j_1",
        json!({"kind": "status", "job": {"job_id": "j_1"}}),
    );
    // A cap alert, an expired confirmation and a lost watcher too (§6.12).
    bus.publish(
        "caps",
        json!({"kind": "alert", "cap": "c", "threshold_pct": 80, "spent_pct": 81,
               "spent": "8", "currency": "USD", "period": "month"}),
    );
    bus.publish(
        "confirmations",
        json!({"kind": "expired", "confirmation": {"id": "c_1"}}),
    );
    bus.publish(
        "workspace",
        json!({"kind": "watcher_unavailable", "reason": "r"}),
    );
    let kept: Vec<(String, u64, String)> = kept(&d)
        .into_iter()
        .map(|(topic, seq, data)| (topic, seq, data["kind"].as_str().unwrap().to_string()))
        .collect();
    let row = |topic: &str, seq, kind: &str| (topic.to_string(), seq, kind.to_string());
    assert_eq!(
        kept,
        [
            row("job:j_1", 2, "retrying"),
            row("job:j_1", 3, "watchdog"),
            row("job:j_1", 4, "unresponsive"),
            row("caps", 1, "alert"),
            row("confirmations", 1, "expired"),
            row("workspace", 1, "watcher_unavailable"),
        ]
    );
    // A first page says the seq of each topic it stands for, the per-job one too.
    let seqs = d.event_history(None, None, 1000).seqs.unwrap();
    assert_eq!(seqs["job:j_1"], 5);
    assert_eq!(seqs["caps"], 1);
    // A page before an id holds no seqs, and the older events only.
    let all = d.event_history(None, None, 1000).events;
    let older = d.event_history(Some(all[2].id), None, 1000);
    assert_eq!(older.seqs, None);
    assert_eq!(older.events, all[..2]);
    // Of some topics only.
    let caps = d.event_history(None, Some(&["caps".to_string()]), 1000);
    assert_eq!(caps.events.len(), 1);
    assert_eq!(caps.events[0].event.topic, "caps");
    assert_eq!(caps.seqs.unwrap().keys().collect::<Vec<_>>(), ["caps"]);
}

/// ARCH-025: a page of large events stops before its answer passes one line, says that older ones
/// may follow, and the page before its oldest goes on from there.
#[test] // spec: ARCH-025, QA-106
fn a_page_of_large_events_fits_one_line_and_says_there_are_more() {
    let env = TestEnv::new();
    let (bus, d) = diagnostics(&env);
    let text = "x".repeat(1024 * 1024);
    for n in 1..=5 {
        bus.publish("workspace", json!({"kind": "rescan", "n": n, "text": text}));
    }
    let mut before = None;
    let mut read = Vec::new();
    loop {
        let page = d.event_history(before, None, 1000);
        let answer = serde_json::to_string(&page).unwrap();
        assert!(answer.len() < lil_protocol::jsonrpc::MAX_LINE_BYTES);
        let ns = page
            .events
            .iter()
            .map(|e| e.event.data["n"].as_i64().unwrap());
        read.splice(0..0, ns);
        before = page.events.first().map(|e| e.id);
        let more = serde_json::from_str::<Value>(&answer).unwrap()["more"] == true;
        assert_eq!(more, read.len() < 5, "{read:?}");
        if !more {
            break;
        }
    }
    assert_eq!(read, [1, 2, 3, 4, 5]);
}

/// ARCH-025: an event about as long as a line may be has no room in an answer. Its row stands
/// without its data and says how much that was; one within the page's budget is whole.
#[test] // spec: ARCH-025, QA-106
fn an_event_too_large_for_an_answer_keeps_its_row() {
    use lil_protocol::{LIST_ROWS_BYTES, MAX_LINE_BYTES};
    let env = TestEnv::new();
    let (bus, d) = diagnostics(&env);
    // Each line is a little under its limit: the envelope takes less than the rest.
    let text = |line: usize| "x".repeat(line - 512);
    let sizes = [LIST_ROWS_BYTES, MAX_LINE_BYTES];
    for (n, size) in sizes.iter().enumerate() {
        bus.publish(
            "workspace",
            json!({"kind": "rescan", "n": n, "text": text(*size)}),
        );
    }
    assert_eq!(bus.dropped().payload_too_large, 0, "each was sent");
    let fits = |page: &EventHistory| {
        lil_protocol::jsonrpc::fits_line(&serde_json::to_string(page).unwrap())
    };
    let page = d.event_history(None, None, 1);
    assert!(fits(&page), "the newest alone");
    let page = d.event_history(None, None, 1000);
    assert!(fits(&page));
    let rows: Vec<Value> = page
        .events
        .iter()
        .map(|e| serde_json::to_value(e).unwrap())
        .collect();
    assert_eq!(rows.len(), 2, "each has its row");
    assert_eq!(rows[0]["data"]["text"], text(LIST_ROWS_BYTES));
    assert!(rows[0].get("data_left_out").is_none());
    assert_eq!(rows[1]["data"], Value::Null);
    assert_eq!(rows[1]["topic"], "workspace");
    let left_out = rows[1]["data_left_out"].as_u64().unwrap() as usize;
    assert!((MAX_LINE_BYTES - 512..MAX_LINE_BYTES).contains(&left_out));
}

#[test] // spec: APP-134, QA-106
fn event_log_shows_events_from_before_the_app_started() {
    let env = TestEnv::new();
    let _core = CoreFixture::start(&env);
    // Published while no app follows anything.
    {
        let mut before = session(&env);
        for n in 1..=3 {
            emit(&mut before, "a", json!({"n": n}));
        }
        emit(&mut before, "b", json!({"n": 4}));
    }
    let mut app = session(&env);
    let (events, history) = test_events(&mut app, "a", json!({"limit": 1000}));
    assert_eq!(
        events,
        [
            (1, json!({"n": 1})),
            (2, json!({"n": 2})),
            (3, json!({"n": 3}))
        ],
        "{history}"
    );
    assert_eq!(history["seqs"]["test:a"], 3, "{history}");
    assert_eq!(history["seqs"]["test:b"], 1, "{history}");
    let first = history["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["topic"] == "test:a")
        .unwrap()
        .clone();
    assert_eq!(first["kind"], "event", "{first}");
    assert!(first["v"].as_u64().is_some(), "{first}");
    assert!(first["at"].as_str().unwrap().ends_with('Z'), "{first}");

    // Older pages, by the id of the oldest held.
    let ids: Vec<i64> = history["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["topic"] == "test:a")
        .map(|e| e["id"].as_i64().unwrap())
        .collect();
    let (older, page) = test_events(
        &mut app,
        "a",
        json!({"before": ids[2], "topics": ["test:a"], "limit": 1}),
    );
    assert_eq!(older, [(2, json!({"n": 2}))], "{page}");
    assert!(page.get("seqs").is_none(), "{page}");
    // Only the topics asked for.
    let (_, page) = test_events(&mut app, "a", json!({"topics": ["test:b"], "limit": 10}));
    let topics: Vec<&Value> = page["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| &e["topic"])
        .collect();
    assert_eq!(topics, [&json!("test:b")], "{page}");

    for args in [
        json!({"limit": 0}),
        json!({"limit": 1001}),
        json!({"limit": 1, "topics": ["Not a topic"]}),
        json!({}),
    ] {
        let refused = app.tool("diagnostics.events", args.clone(), None);
        assert_eq!(
            refused["error"]["code"], "params.invalid",
            "{args}: {refused}"
        );
    }
}

#[test] // spec: APP-134, QA-105, QA-106
fn event_log_survives_a_core_restart() {
    let env = TestEnv::new();
    {
        let _core = CoreFixture::start(&env);
        let mut pipe = session(&env);
        for n in 1..=3 {
            emit(&mut pipe, "a", json!({"n": n}));
        }
        // No read before the core stops: its shutdown commits the events.
    }
    let _core = CoreFixture::start(&env);
    let mut pipe = session(&env);
    emit(&mut pipe, "a", json!({"n": 4}));
    let (events, history) = test_events(&mut pipe, "a", json!({"limit": 1000}));
    // The earlier core's seqs 2 and 3 are above this core's seq, and still in the history.
    assert_eq!(
        events,
        [
            (1, json!({"n": 1})),
            (2, json!({"n": 2})),
            (3, json!({"n": 3})),
            (1, json!({"n": 4}))
        ],
        "{history}"
    );
    assert_eq!(history["seqs"]["test:a"], 1, "{history}");
}

/// The `lil/event` params of each line waiting in `rx`, as `(topic, seq, kind of the data)`.
fn delivered(rx: &mut tokio::sync::mpsc::Receiver<String>) -> Vec<(String, u64, String)> {
    let mut out = Vec::new();
    while let Ok(line) = rx.try_recv() {
        let message: Value = serde_json::from_str(&line).unwrap();
        let p = &message["params"];
        out.push((
            p["topic"].as_str().unwrap().to_string(),
            p["seq"].as_u64().unwrap(),
            p["data"]["kind"].as_str().unwrap_or("").to_string(),
        ));
    }
    out
}

/// The event log follows `*` (since `ALL_TOPICS_SINCE`): a per-job `watchdog`, `retrying` and
/// `unresponsive` reach it live, a job's `progress` and `status`, a telemetry `sample` and a
/// preview frame don't; a topic it also follows by name comes once; its unsubscribe stops it.
#[tokio::test] // spec: APP-134, QA-106, ARCH-032
async fn every_topic_reaches_a_star_subscriber_live_but_the_leave_outs() {
    let bus = Arc::new(EventBus::new(FakeClock::new()));
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    bus.attach(1, tx);
    let all = vec!["*".to_string(), "jobs".to_string()];
    let states = bus.subscribe(1, &all, &Default::default()).await;
    assert_eq!(states[0].topic, "*");
    assert_eq!(states[0].seq, 0, "every topic has no seq");
    bus.publish("job:j_1", json!({"kind": "progress", "value": 1, "max": 2}));
    bus.publish(
        "job:j_1",
        json!({"kind": "watchdog", "watchdog": "stalled"}),
    );
    bus.publish(
        "job:j_1",
        json!({"kind": "status", "job": {"job_id": "j_1"}}),
    );
    bus.publish(
        "job:j_1",
        json!({"kind": "retrying", "attempt": 2, "of": 3}),
    );
    bus.publish("job:j_1", json!({"kind": "unresponsive", "on": "comfyui"}));
    bus.publish("jobs", json!({"kind": "job", "job": {"job_id": "j_1"}}));
    bus.publish("telemetry", json!({"kind": "sample", "snapshot": {}}));
    bus.publish("preview:j_1", json!({"format": "png", "data_b64": ""}));
    // Delivered through the forwarder (a failure deadline only).
    let mut got = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while got.len() < 4 {
            tokio::task::yield_now().await;
            got.extend(delivered(&mut rx));
        }
    })
    .await
    .expect("the events reach the subscriber");
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    got.extend(delivered(&mut rx));
    assert_eq!(
        got,
        [
            ("job:j_1".to_string(), 2, "watchdog".to_string()),
            ("job:j_1".to_string(), 4, "retrying".to_string()),
            ("job:j_1".to_string(), 5, "unresponsive".to_string()),
            ("jobs".to_string(), 1, "job".to_string()),
        ]
    );

    assert_eq!(bus.unsubscribe(1, &["*".to_string()]), ["*"]);
    bus.publish(
        "job:j_1",
        json!({"kind": "watchdog", "watchdog": "stalled"}),
    );
    bus.publish("jobs", json!({"kind": "job", "job": {"job_id": "j_1"}}));
    let mut after = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while after.is_empty() {
            tokio::task::yield_now().await;
            after.extend(delivered(&mut rx));
        }
    })
    .await
    .expect("the named topic still reaches it");
    assert_eq!(after, [("jobs".to_string(), 2, "job".to_string())]);
}

/// The page's cut: an event published between the seqs a first page reads and the store's
/// read isn't in the page, and the seqs say so, so the app takes it live instead.
#[test] // spec: APP-134, QA-106
fn an_event_published_after_the_cut_is_left_to_the_live_stream() {
    let env = TestEnv::new();
    let (bus, d) = diagnostics(&env);
    let alert = |id: &str| json!({"kind": "alert", "alert": {"id": id}});
    bus.publish("telemetry", alert("a"));
    let cut = bus.seqs();
    bus.publish("telemetry", alert("b"));
    let page = d.event_history_as_of(Some(cut), None, None, 1000);
    let seqs: Vec<u64> = page.events.iter().map(|e| e.event.seq).collect();
    assert_eq!(seqs, [1]);
    assert_eq!(page.seqs.unwrap()["telemetry"], 1);
    // A first page read now holds it.
    assert_eq!(kept(&d).len(), 2);
}

/// A per-job topic the bus has forgotten (its history empty, a tombstone left) still has its
/// seq said when this run's events of it are in the page.
#[test] // spec: APP-134, QA-106
fn a_forgotten_job_topic_in_the_page_has_its_seq() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let bus = Arc::new(EventBus::new(clock.clone()));
    let store = Store::open(&store_path(&env), clock.clone());
    bus.set_sink(store.event_sink());
    let d = Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        bus.clone(),
        DiagnosticsSources::default(),
        store,
    );
    bus.publish(
        "job:j_1",
        json!({"kind": "watchdog", "watchdog": "stalled"}),
    );
    // Past the bus's history and its sweep: the next publish forgets the job's topic.
    clock.advance(std::time::Duration::from_secs(3600));
    bus.publish("jobs", json!({"kind": "job", "job": {"job_id": "j_1"}}));
    assert!(!bus.seqs().live().contains_key("job:j_1"));
    let page = d.event_history(None, None, 1000);
    assert_eq!(page.events.len(), 2);
    assert_eq!(page.seqs.unwrap()["job:j_1"], 1);
}

/// Row ids are never given twice: when a prune has emptied the table (every row past 90
/// days), the next run's events still come above every earlier run's id, so the first page cuts
/// them by their seqs and doesn't take them for an earlier run's.
#[test] // spec: APP-134, QA-105, QA-106
fn a_run_after_a_prune_that_emptied_the_log_still_cuts_its_own_events() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let open = || {
        let bus = Arc::new(EventBus::new(clock.clone()));
        let store = Store::open(&store_path(&env), clock.clone());
        bus.set_sink(store.event_sink());
        let d = Diagnostics::new(
            env.env.clone(),
            clock.clone(),
            bus.clone(),
            DiagnosticsSources::default(),
            store,
        );
        (bus, d)
    };
    let alert = |id: &str| json!({"kind": "alert", "alert": {"id": id}});
    {
        let (bus, d) = open();
        for id in ["a", "b", "c"] {
            bus.publish("telemetry", alert(id));
        }
        assert_eq!(kept(&d).len(), 3);
        d.store().close();
    }
    clock.advance(lil_core::diagnostics::store::KEEP_FOR + std::time::Duration::from_secs(60));
    // Asked for: by itself, the store waits a day after so long a silence (a clock may be wrong).
    let store = Store::open(&store_path(&env), clock.clone());
    store.prune(clock.utc_now());
    store.close();
    let (bus, d) = open();
    let cut = bus.seqs();
    bus.publish("telemetry", alert("d"));
    let page = d.event_history_as_of(Some(cut), None, None, 1000);
    assert!(
        page.events.is_empty(),
        "the earlier rows are pruned, the new one is past the cut: {page:?}"
    );
    let page = d.event_history(None, None, 1000);
    assert_eq!(page.events.len(), 1);
    assert!(page.events[0].id >= d.store().run_from(), "{page:?}");
}
