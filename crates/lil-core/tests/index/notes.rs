//! Region notes in the index (CORE-180; Appendix J "Notes in results"; P4c-R6, P4c-R34): each
//! asset's counted open notes and whether it has a counted note, the `notes` filter and facet,
//! and `open_notes` on the summary.

use lil_core::tools::{Dispatcher, PipelineHooks, TestGates, core_registry};
use lil_platform::IdSource;
use lil_protocol::{EffectClass, Outcome, ToolCallParams};

use super::*;

/// Four assets of `p`, each with 1.0.0 sealed: `a_open` (two counted open notes and a resolved
/// one), `b_resolved` (`approved`; one counted note, resolved), `c_uncounted` (open notes on a
/// selected run's file and on a version it never sealed) and `d_none` (an older free-text
/// `notes`). The others are `candidate`. `a_open`'s `notes_seq` isn't a whole number, which
/// refuses only `note.add`: its notes are still read and counted.
fn put_note_assets(fx: &Fx) {
    let v1 = || json!({"version": "1.0.0"});
    let sealed = |extra: Value| {
        let mut m = json!({"approved_version": "1.0.0"});
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            m[k] = v;
        }
        m
    };
    put_manifest(
        fx,
        "p",
        "a_open",
        sealed(json!({"notes": [
            stored_note(1, v1(), "open"),
            stored_note(2, json!({"version": "1.0.0", "file": "b.png"}), "open"),
            stored_note(3, v1(), "resolved"),
        ], "notes_seq": 2.5})),
    );
    put_manifest(
        fx,
        "p",
        "b_resolved",
        sealed(json!({"status": "approved", "notes": [stored_note(1, v1(), "resolved")]})),
    );
    put_manifest(
        fx,
        "p",
        "c_uncounted",
        sealed(json!({
            "candidate_runs": [run_json(
                "r_closed",
                "selected",
                &[json!({"path": "take.png", "role": "candidate"})],
                false,
            )],
            "notes": [
                stored_note(1, json!({"run_id": "r_closed", "file": "take.png"}), "open"),
                stored_note(2, json!({"version": "9.0.0"}), "open"),
            ],
        })),
    );
    put_manifest(
        fx,
        "p",
        "d_none",
        sealed(json!({"notes": "an older free-text note"})),
    );
}

fn with_notes(n: NotesFilter) -> AssetQuery {
    AssetQuery {
        notes: Some(n),
        ..query()
    }
}

/// P4c-R6: `open` is at least one counted open note, `any` at least one counted note, `none` no
/// counted note; the asset row keeps the count.
#[tokio::test] // spec: CORE-180
async fn notes_filter_open_any_none() {
    let fx = fx();
    put_note_assets(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    assert_eq!(
        ids_of(&index, with_notes(NotesFilter::Open)).await,
        ["p/a_open"]
    );
    assert_eq!(
        ids_of(&index, with_notes(NotesFilter::Any)).await,
        ["p/a_open", "p/b_resolved"]
    );
    assert_eq!(
        ids_of(&index, with_notes(NotesFilter::None)).await,
        ["p/c_uncounted", "p/d_none"]
    );
    let none = index.assets(with_notes(NotesFilter::None)).await.unwrap();
    assert_eq!(none.total, 2);
    for (asset, open, any) in [
        ("a_open", 2, true),
        ("b_resolved", 0, true),
        ("c_uncounted", 0, false),
        ("d_none", 0, false),
    ] {
        let row = index.asset("p", asset).await.unwrap().unwrap();
        assert_eq!((row.open_notes, row.notes_any), (open, any), "{asset}");
    }
}

/// P4c-R6: `facets.notes` is `[{value: "open", count}]` over every filter but `notes`, and lists
/// no zero count; the `notes` filter narrows the other facets.
#[tokio::test] // spec: CORE-180, CORE-152
async fn notes_facet_counts_over_the_other_filters() {
    let fx = fx();
    put_note_assets(&fx);
    // `e_open`: approved, a counted open note on an open run's file.
    put_manifest(
        &fx,
        "p",
        "e_open",
        json!({
            "status": "approved",
            "candidate_runs": [run_json(
                "r_open",
                "open",
                &[json!({"path": "take.png", "role": "candidate"})],
                false,
            )],
            "notes": [stored_note(1, json!({"run_id": "r_open", "file": "take.png"}), "open")],
        }),
    );
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let page = |q: AssetQuery| {
        let index = index.clone();
        async move {
            index
                .assets(AssetQuery { facets: true, ..q })
                .await
                .unwrap()
        }
    };
    let open = |n: u64| {
        vec![FacetCount {
            value: json!("open"),
            count: n,
        }]
    };
    let status = |s: &str| Some(Choice::One(s.into()));

    let all = page(query()).await;
    assert_eq!(all.facets.unwrap().notes, open(2));
    let candidate = page(AssetQuery {
        status: status("candidate"),
        ..query()
    })
    .await;
    assert_eq!(
        candidate.facets.unwrap().notes,
        open(1),
        "the status filter counts"
    );
    for (notes, ids) in [
        (NotesFilter::None, vec!["p/c_uncounted", "p/d_none"]),
        (NotesFilter::Open, vec!["p/a_open"]),
        (NotesFilter::Any, vec!["p/a_open"]),
    ] {
        let filtered = page(AssetQuery {
            status: status("candidate"),
            notes: Some(notes),
            ..query()
        })
        .await;
        assert_eq!(page_ids(&filtered), ids, "{notes:?}");
        assert_eq!(
            filtered.facets.unwrap().notes,
            open(1),
            "{notes:?}: the notes facet leaves its own filter out"
        );
    }
    // The other facets count with `notes`.
    let with_open = page(with_notes(NotesFilter::Open)).await;
    let facets = with_open.facets.unwrap();
    assert_eq!(count_of(&facets.status, &json!("candidate")), 1);
    assert_eq!(count_of(&facets.status, &json!("approved")), 1);
    assert_eq!(facets.status.len(), 2, "{:?}", facets.status);
    // No zero count is listed.
    let in_review = page(AssetQuery {
        status: status("in_review"),
        ..query()
    })
    .await;
    assert_eq!(in_review.facets.unwrap().notes, []);
}

/// CORE-023: `runs_waiting` filters on the derived count of open runs not trashed (`true`: at
/// least one, `false`: none), by AND with the other filters, and is in the cursor's query hash
/// only when given; `facets.runs_waiting` is `[{value: true, count}]` over every filter but its
/// own, with no zero count listed.
#[tokio::test] // spec: CORE-023, CORE-152
async fn runs_waiting_filters_and_counts_as_a_facet() {
    let fx = fx();
    let run = |id: &str, status: &str, trashed: bool| {
        run_json(
            id,
            status,
            &[json!({"path": "a.png", "role": "candidate"})],
            trashed,
        )
    };
    // Approved with a repair run waiting: still approved (CORE-023), and waiting.
    put_manifest(
        &fx,
        "p",
        "a_repair",
        json!({"status": "approved", "approved_version": "1.0.0",
               "candidate_runs": [run("r1", "selected", false), run("r2", "open", false)]}),
    );
    put_manifest(
        &fx,
        "p",
        "b_candidate",
        json!({"status": "candidate", "candidate_runs": [run("r1", "open", false)]}),
    );
    put_manifest(
        &fx,
        "p",
        "c_trashed_run",
        json!({"status": "approved", "approved_version": "1.0.0",
               "candidate_runs": [run("r1", "open", true)]}),
    );
    put_manifest(&fx, "p", "d_plain", json!({"status": "approved"}));
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let with = |runs_waiting: Option<bool>| AssetQuery {
        runs_waiting,
        ..query()
    };
    assert_eq!(
        ids_of(&index, with(Some(true))).await,
        ["p/a_repair", "p/b_candidate"]
    );
    assert_eq!(
        ids_of(&index, with(Some(false))).await,
        ["p/c_trashed_run", "p/d_plain"]
    );
    assert_eq!(ids_of(&index, with(None)).await.len(), 4);
    let approved_waiting = AssetQuery {
        status: Some(Choice::One("approved".into())),
        ..with(Some(true))
    };
    assert_eq!(ids_of(&index, approved_waiting).await, ["p/a_repair"]);

    let facets = |q: AssetQuery| {
        let index = index.clone();
        async move {
            index
                .assets(AssetQuery { facets: true, ..q })
                .await
                .unwrap()
                .facets
                .unwrap()
        }
    };
    let waiting = |n: u64| {
        vec![FacetCount {
            value: json!(true),
            count: n,
        }]
    };
    assert_eq!(facets(query()).await.runs_waiting, waiting(2));
    assert_eq!(
        facets(with(Some(false))).await.runs_waiting,
        waiting(2),
        "the facet leaves its own filter out"
    );
    let approved = facets(AssetQuery {
        status: Some(Choice::One("approved".into())),
        ..query()
    })
    .await;
    assert_eq!(approved.runs_waiting, waiting(1), "the other filters count");
    let none = facets(AssetQuery {
        status: Some(Choice::One("planned".into())),
        ..query()
    })
    .await;
    assert_eq!(none.runs_waiting, [], "no zero count");
    // The other facets count with `runs_waiting`.
    let narrowed = facets(with(Some(true))).await;
    assert_eq!(count_of(&narrowed.status, &json!("approved")), 1);
    assert_eq!(count_of(&narrowed.status, &json!("candidate")), 1);

    let plain = query_hash(&with(None));
    assert_ne!(query_hash(&with(Some(true))), plain);
    assert_ne!(
        query_hash(&with(Some(true))),
        query_hash(&with(Some(false)))
    );
    assert_eq!(plain, query_hash(&query()), "absent, the hash is as before");
}

/// P4c-R34: an index.db of schema 3 or 4 is rebuilt, not migrated, and then answers `notes`:
/// by its version alone, since these files keep both note columns; and a schema-5 file without
/// the two columns is rebuilt too.
#[tokio::test] // spec: ARCH-089, CORE-180
async fn schema_3_and_4_indexes_are_rebuilt() {
    for (old, version, drop_columns) in [
        ("schema 3", 3, false),
        ("schema 4", 4, false),
        ("schema 5 without the columns", 5, true),
    ] {
        let fx = fx();
        put_note_assets(&fx);
        let index = fx.open(Arc::new(SystemProbe));
        index.rebuild().await.unwrap();
        drop(index);
        {
            let db = Connection::open(&fx.db).unwrap();
            if drop_columns {
                db.execute_batch(
                    "ALTER TABLE assets DROP COLUMN open_notes;
                     ALTER TABLE assets DROP COLUMN notes_any;",
                )
                .unwrap();
            }
            db.pragma_update(None, "user_version", version).unwrap();
        }
        let index = fx.open(Arc::new(SystemProbe));
        assert!(index.needs_rebuild(), "{old}: rebuilt");
        assert_eq!(
            index.asset("p", "a_open").await.unwrap(),
            None,
            "{old}: afresh"
        );
        index.rebuild().await.unwrap();
        assert_eq!(
            ids_of(&index, with_notes(NotesFilter::Open)).await,
            ["p/a_open"],
            "{old}"
        );
        drop(index);
        let found: i64 = Connection::open(&fx.db)
            .unwrap()
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(found, 6, "{old}");
    }
}

/// Three assets of `sketchbook` with 1.0.0 sealed, two of them with a counted open note, and a
/// saved search whose rule is `{notes: open}` ([`NOTES_SEARCH`]).
fn notes_workspace(env: &TestEnv) -> WorkspaceRef {
    let ws = env.make_workspace("notes");
    for (asset, notes) in [
        (
            "a_crane",
            json!([stored_note(1, json!({"version": "1.0.0"}), "open")]),
        ),
        ("b_kite", json!([])),
        (
            "c_moth",
            json!([stored_note(1, json!({"version": "1.0.0"}), "open")]),
        ),
    ] {
        write_file(
            &native(
                &ws,
                &format!("projects/sketchbook/assets/{asset}/{asset}.manifest.json"),
            ),
            &manifest_json(
                "sketchbook",
                asset,
                json!({"approved_version": "1.0.0", "notes": notes}),
            ),
        );
    }
    write_file(
        &native(&ws, "registry/collections.yaml"),
        format!("collections:\n  - id: {NOTES_SEARCH}\n    name: Open notes\n    rule: {{notes: open}}\n")
            .as_bytes(),
    );
    workspace_ref(&ws)
}

const NOTES_SEARCH: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

/// Appendix J: `notes` joins the cursor's query hash, so a cursor from another `notes` value (or
/// from none) is `params.invalid`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180, APP-025
async fn a_cursor_from_another_notes_value_is_refused() {
    let env = TestEnv::new();
    let ws = notes_workspace(&env);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let first = call_ok(&c, "assets.query", json!({"notes": "open", "limit": 1})).await;
    assert_eq!(ids(&first), ["sketchbook/a_crane"]);
    let cursor = first["next_cursor"].as_str().expect("a cursor").to_string();
    let next = call_ok(
        &c,
        "assets.query",
        json!({"notes": "open", "limit": 1, "cursor": cursor}),
    )
    .await;
    assert_eq!(ids(&next), ["sketchbook/c_moth"]);
    let plain = call_ok(&c, "assets.query", json!({"limit": 1})).await;
    let plain_cursor = plain["next_cursor"].as_str().expect("a cursor").to_string();
    for args in [
        json!({"notes": "any", "limit": 1, "cursor": cursor}),
        json!({"notes": "none", "limit": 1, "cursor": cursor}),
        json!({"limit": 1, "cursor": cursor}),
        json!({"notes": "open", "limit": 1, "cursor": plain_cursor}),
    ] {
        let refused = call(&c, "assets.query", args.clone()).await.unwrap_err();
        assert_eq!(refused.code, "params.invalid", "{args}: {refused:?}");
        assert_eq!(
            refused.category,
            lil_protocol::ErrorCategory::UserFixable,
            "{args}"
        );
    }
    let mut q = query();
    q.notes = Some(NotesFilter::Open);
    assert!(decode_cursor(&q, &cursor).is_ok());
    q.notes = Some(NotesFilter::Any);
    assert!(decode_cursor(&q, &cursor).is_err());
    drop(open);
    hub.close_all().await;
}

/// P4c-R6: a saved search's `rule` takes `notes`, and lists what `assets.query {notes}` lists.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180, CORE-155
async fn a_saved_search_with_notes_open_lists_the_same_assets() {
    let env = TestEnv::new();
    let ws = notes_workspace(&env);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let by_filter = call_ok(&c, "assets.query", json!({"notes": "open"})).await;
    let by_search = call_ok(&c, "assets.query", json!({"collection": NOTES_SEARCH})).await;
    assert_eq!(ids(&by_filter), ["sketchbook/a_crane", "sketchbook/c_moth"]);
    assert_eq!(ids(&by_search), ids(&by_filter), "{by_search}");
    drop(open);
    hub.close_all().await;
}

/// An in-process core's dispatcher over a copy of the spec fixture workspace (the default), for
/// the note tools, the sign-off and the read tools as a caller makes them.
struct Core {
    dispatcher: Dispatcher,
    hub: Arc<WorkspaceHub>,
    ws_ref: WorkspaceRef,
    ws: PathBuf,
    states: Arc<StateRegistry>,
    /// Last: the folder cannot go while the dispatcher holds state.db open.
    env: TestEnv,
}

const SKETCHBOOK: &str = "sketchbook";
const CRANE: &str = "chr_paper_crane";
/// The crane's open run: `crane_c.png` and its derived `crane_c_cutout.png`.
const CRANE_OPEN: &str = "r_20261003_1400";

impl Core {
    /// The fixture workspace after `setup` wrote into it.
    fn new(setup: impl FnOnce(&Path)) -> Core {
        let env = TestEnv::new();
        let ws = env.copy_fixture_workspace("notes");
        setup(&ws);
        env.register_workspace(&ws, true);
        let probe: Arc<dyn Probe> = Arc::new(SystemProbe);
        let states =
            Arc::new(StateRegistry::open(&env.env, no_fatal()).expect("the suite state.db"));
        let clock: Arc<dyn Clock> = FakeClock::new();
        let events = Arc::new(EventBus::new(clock.clone()));
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
        let hub = WorkspaceHub::new(
            env.env.clone(),
            states.clone(),
            events.clone(),
            clock.clone(),
            ids.clone(),
            FailPoints::none(),
            probe.clone(),
            lil_core::watch::WatchConfig::default(),
        );
        let reg = core_registry(
            true,
            &Arc::new(TestGates::new()),
            &states,
            &hub,
            &env.env,
            &probe,
            Arc::default(),
            &AssetServices::unwired(),
        );
        let lifecycle =
            lil_core::Lifecycle::new(clock.clone(), lil_core::lifecycle::IDLE_EXIT_AFTER);
        let dispatcher = Dispatcher::new(
            reg,
            PipelineHooks::plan2(),
            states.clone(),
            events,
            hub.clone(),
            ids,
            clock,
            lifecycle,
        );
        Core {
            dispatcher,
            hub,
            ws_ref: workspace_ref(&ws),
            ws,
            states,
            env,
        }
    }

    async fn shutdown(self) {
        let Core {
            dispatcher,
            hub,
            states,
            env,
            ..
        } = self;
        hub.close_all().await;
        states.close();
        drop((dispatcher, hub, states));
        if let Err(left) = env.close() {
            panic!("the test's folder was left behind: {left:?}");
        }
    }

    /// `name` called by `caller`, with an idempotency key for a tool that isn't a read.
    async fn ok(&self, caller: CallerKind, name: &str, args: Value) -> Value {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let write = !matches!(
            self.dispatcher
                .registry()
                .get(name)
                .map(|t| t.descriptor().effect),
            Some(EffectClass::Read)
        );
        let Value::Object(arguments) = args.clone() else {
            panic!("arguments must be an object");
        };
        let session = Arc::new(Session {
            id: "s_index_notes".into(),
            caller,
            non_interactive: false,
            workspace: Some(self.ws_ref.clone()),
            capabilities: lil_protocol::CAPABILITIES
                .iter()
                .map(|c| (*c).to_string())
                .collect(),
            client_pid: 1,
            profile_id: None,
        });
        let params = ToolCallParams {
            name: name.into(),
            arguments,
            idempotency_key: write
                .then(|| format!("index-notes-{}", NEXT.fetch_add(1, Ordering::Relaxed))),
            trace_id: None,
        };
        match self.dispatcher.call(session, params).await {
            Outcome::Ok(out) => out.structured,
            other => panic!("{name} {args}: {other:?}"),
        }
    }

    /// A note tool's call by you on the crane: its answer.
    async fn note(&self, tool: &str, extra: Value) -> Value {
        let mut args = json!({"project": SKETCHBOOK, "asset_id": CRANE});
        for (k, v) in extra.as_object().into_iter().flatten() {
            args[k] = v.clone();
        }
        self.ok(CallerKind::Ui("test".into()), tool, args).await
    }

    /// `note.add` of a whole-file note by you on the crane: its id and `open_notes`.
    async fn add(&self, target: Value) -> (String, Value) {
        let r = self
            .note("note.add", json!({"target": target, "text": "A note"}))
            .await;
        (
            r["id"].as_str().expect("an id").to_string(),
            r["open_notes"].clone(),
        )
    }

    /// The crane's `AssetSummary` from `assets.query`, with no reconcile or rebuild between.
    async fn crane(&self) -> Value {
        let page = self
            .ok(
                CallerKind::Cli,
                "assets.query",
                json!({"project": SKETCHBOOK}),
            )
            .await;
        page["assets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["asset_id"] == CRANE)
            .cloned()
            .unwrap_or_else(|| panic!("no crane: {page}"))
    }

    /// The asset ids `assets.query {notes}` lists.
    async fn listed(&self, notes: &str) -> Vec<Value> {
        let page = self
            .ok(
                CallerKind::Cli,
                "assets.query",
                json!({"project": SKETCHBOOK, "notes": notes}),
            )
            .await;
        page["assets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["asset_id"].clone())
            .collect()
    }

    fn manifest(&self) -> Value {
        let path = native(
            &self.ws,
            &format!("projects/{SKETCHBOOK}/assets/{CRANE}/{CRANE}.manifest.json"),
        );
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }
}

/// `open_notes` on the summary follows every note change as it is written, with no rebuild:
/// `note.add`, `note.update {state}`, `note.remove`, a sign-off (which moves the notes of the
/// files it seals, a derived file's included, and leaves a rejected run's uncounted) and the
/// purge of the rejected run. Each tool's `open_notes` is the summary's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180, CORE-031, CORE-032
async fn open_notes_follows_the_note_tools_and_signoff() {
    let core = Core::new(|_| {});
    assert_eq!(core.crane().await["open_notes"], 0);
    assert_eq!(
        core.listed("none").await,
        [json!(CRANE), json!("prop_signal_lamp")]
    );

    let (first, n) = core.add(json!({"version": "1.0.0"})).await;
    assert_eq!(n, 1);
    assert_eq!(core.crane().await["open_notes"], n);
    let (_, n) = core
        .add(json!({"run_id": CRANE_OPEN, "file": "crane_c.png"}))
        .await;
    assert_eq!(n, 2);
    assert_eq!(core.crane().await["open_notes"], n);
    let (cutout, n) = core
        .add(json!({"run_id": CRANE_OPEN, "file": "crane_c_cutout.png"}))
        .await;
    assert_eq!(n, 3);
    assert_eq!(core.crane().await["open_notes"], n);

    let resolved = core
        .note("note.update", json!({"id": first, "state": "resolved"}))
        .await;
    assert_eq!(resolved["open_notes"], 2);
    assert_eq!(core.crane().await["open_notes"], 2);
    assert_eq!(core.listed("open").await, [json!(CRANE)]);

    let (gone, n) = core.add(json!({"version": "1.0.0"})).await;
    assert_eq!(n, 3);
    let removed = core.note("note.remove", json!({"id": gone})).await;
    assert_eq!(removed["open_notes"], 2);
    assert_eq!(core.crane().await["open_notes"], 2);

    // A second open run with a note: the sign-off rejects it.
    let src = core.env.root().join("import-src").join("crane_d.png");
    write_file(&src, b"crane d");
    let imported = core
        .ok(
            CallerKind::Cli,
            "asset.import",
            json!({"project": SKETCHBOOK, "asset_id": CRANE, "type": "image",
                   "files": [src.to_string_lossy()], "mode": "copy"}),
        )
        .await;
    let second = imported["run_id"].as_str().expect("a run id").to_string();
    let (_, n) = core
        .add(json!({"run_id": second, "file": "crane_d.png"}))
        .await;
    assert_eq!(n, 3);
    assert_eq!(core.crane().await["open_notes"], 3);

    let signed = core
        .ok(
            CallerKind::Cli,
            "asset.signoff",
            json!({"project": SKETCHBOOK, "asset_id": CRANE, "run_id": CRANE_OPEN,
                   "files": ["crane_c.png"]}),
        )
        .await;
    let version = signed["version"].as_str().expect("a version").to_string();
    // The chosen file's note and its cutout's are on the version now; the rejected run's isn't
    // counted.
    let cutout_note = core.manifest()["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == cutout.as_str())
        .cloned()
        .unwrap();
    assert_eq!(
        cutout_note["target"],
        json!({"version": version, "file": "crane_c_cutout.png"}),
        "{cutout_note}"
    );
    assert_eq!(core.crane().await["open_notes"], 2);
    assert_eq!(core.listed("open").await, [json!(CRANE)]);

    // The purge of the rejected run drops its note; the count, already without it, stays.
    let store = core.hub.open(&core.ws_ref).await.unwrap().store.clone();
    let start = FakeClock::new()
        .utc_now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let due = i64::try_from(start).unwrap() + (lil_core::store::REJECTED_KEEP_DAYS + 1) * 86_400;
    let report = store.maintenance(due).await.unwrap();
    assert_eq!(report.runs_trashed.len(), 1, "{report:?}");
    assert_eq!(core.manifest()["notes"].as_array().unwrap().len(), 3);
    assert_eq!(core.crane().await["open_notes"], 2);
    assert_eq!(core.listed("any").await, [json!(CRANE)]);

    // A restore of 1.0.0 seals a new version from a fresh run, with no notes of its own, and
    // leaves the other open runs open (CORE-177): the note on the third run still counts, and
    // so do the two on 1.1.0, which stays sealed.
    let src = core.env.root().join("import-src").join("crane_e.png");
    write_file(&src, b"crane e");
    let imported = core
        .ok(
            CallerKind::Cli,
            "asset.import",
            json!({"project": SKETCHBOOK, "asset_id": CRANE, "type": "image",
                   "files": [src.to_string_lossy()], "mode": "copy"}),
        )
        .await;
    let third = imported["run_id"].as_str().expect("a run id").to_string();
    let (_, n) = core
        .add(json!({"run_id": third, "file": "crane_e.png"}))
        .await;
    assert_eq!(n, 3);
    let restored = core
        .ok(
            CallerKind::Cli,
            "asset.restore_version",
            json!({"project": SKETCHBOOK, "asset_id": CRANE, "version": "1.0.0"}),
        )
        .await;
    let crane = core.crane().await;
    assert_eq!(
        crane["approved_version"], restored["version"],
        "the index took the restore's manifest edit: {crane}"
    );
    assert_eq!(crane["open_notes"], 3, "{crane}");
    assert_eq!(core.listed("open").await, [json!(CRANE)]);
    core.shutdown().await;
}

/// Decision: the index counts with the notes module's reading of "open", where a run with no
/// `status` is open, so a note on its file counts, as `note.add` answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180
async fn open_notes_counts_a_note_on_a_run_with_no_status() {
    let core = Core::new(|ws| {
        let path = native(
            ws,
            &format!("projects/{SKETCHBOOK}/assets/{CRANE}/{CRANE}.manifest.json"),
        );
        let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let run = m["candidate_runs"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["run_id"] == CRANE_OPEN)
            .unwrap();
        run.as_object_mut().unwrap().shift_remove("status");
        write_file(&path, serde_json::to_string_pretty(&m).unwrap().as_bytes());
    });
    let (_, n) = core
        .add(json!({"run_id": CRANE_OPEN, "file": "crane_c.png"}))
        .await;
    assert_eq!(n, 1);
    assert_eq!(core.crane().await["open_notes"], n);
    assert_eq!(core.listed("open").await, [json!(CRANE)]);
    core.shutdown().await;
}

/// `open_notes` after a reopen and after a text-only update; and an asset whose only counted
/// note is resolved, so `notes: "any"` and `notes: "open"` list different assets.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180
async fn open_notes_follows_a_reopen_and_a_text_update() {
    let core = Core::new(|_| {});
    let (id, n) = core.add(json!({"version": "1.0.0"})).await;
    assert_eq!(n, 1);
    let resolved = core
        .note("note.update", json!({"id": id, "state": "resolved"}))
        .await;
    assert_eq!(resolved["open_notes"], 0);
    assert_eq!(core.crane().await["open_notes"], 0);
    assert_eq!(core.listed("any").await, [json!(CRANE)]);
    assert!(core.listed("open").await.is_empty());
    assert_eq!(core.listed("none").await, [json!("prop_signal_lamp")]);

    let reopened = core
        .note("note.update", json!({"id": id, "state": "open"}))
        .await;
    assert_eq!(reopened["open_notes"], 1);
    assert_eq!(core.crane().await["open_notes"], 1);
    assert_eq!(core.listed("open").await, [json!(CRANE)]);

    let edited = core
        .note("note.update", json!({"id": id, "text": "Another text"}))
        .await;
    assert_eq!(edited["open_notes"], 1);
    assert_eq!(core.crane().await["open_notes"], 1);
    assert_eq!(core.listed("open").await, [json!(CRANE)]);
    core.shutdown().await;
}

/// A trashed open run's notes stop counting in the index, and count again when the run is
/// untrashed (OD-20), each through a reconcile of the edited manifest.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180
async fn a_trashed_runs_notes_stop_counting_in_the_index_until_it_is_untrashed() {
    let core = Core::new(|_| {});
    let (_, n) = core
        .add(json!({"run_id": CRANE_OPEN, "file": "crane_c.png"}))
        .await;
    assert_eq!(n, 1);
    let open = core.hub.open(&core.ws_ref).await.unwrap();
    let path = native(
        &core.ws,
        &format!("projects/{SKETCHBOOK}/assets/{CRANE}/{CRANE}.manifest.json"),
    );
    let set_trashed = |trashed: bool| {
        let mut m = core.manifest();
        let run = m["candidate_runs"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["run_id"] == CRANE_OPEN)
            .unwrap()
            .as_object_mut()
            .unwrap();
        if trashed {
            run.insert("trashed_utc".into(), json!("2026-12-01T00:00:00Z"));
        } else {
            run.shift_remove("trashed_utc");
        }
        write_file(&path, serde_json::to_string_pretty(&m).unwrap().as_bytes());
    };

    set_trashed(true);
    open.index.reconcile(Scope::All).await.unwrap();
    assert_eq!(core.crane().await["open_notes"], 0);
    assert!(core.listed("any").await.is_empty());
    set_trashed(false);
    open.index.reconcile(Scope::All).await.unwrap();
    assert_eq!(core.crane().await["open_notes"], 1);
    assert_eq!(core.listed("open").await, [json!(CRANE)]);
    drop(open);
    core.shutdown().await;
}

/// `assets.query`'s `notes` takes only `"open"`, `"any"` and `"none"`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180
async fn a_bad_notes_value_is_params_invalid() {
    let env = TestEnv::new();
    let ws = notes_workspace(&env);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    for bad in [json!("OPEN"), json!(""), json!(5), json!(["open"])] {
        let refused = call(&c, "assets.query", json!({"notes": bad}))
            .await
            .unwrap_err();
        assert_eq!(refused.code, "params.invalid", "{bad}: {refused:?}");
    }
    drop(open);
    hub.close_all().await;
}
