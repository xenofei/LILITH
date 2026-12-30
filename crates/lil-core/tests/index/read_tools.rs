//! The read tools: `asset.get`, and the filters, the order and the cursors of `assets.query`.

use lil_core::index::{FileKind, kind_of};

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-033, CORE-027, CORE-047
async fn asset_get_reports_legacy_versions_and_next_versions() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("get"));
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let mut c = ctx(&open, &hub);
    // As the dispatcher resolves an omitted project: the workspace's default project, here an
    // older workspace's `sketchbook` (CORE-182).
    c.project = Some(lil_core::projects::default_project(&open.store).await);

    let lamp = call_ok(
        &c,
        "asset.get",
        json!({"project": "sketchbook", "asset_id": "prop_signal_lamp"}),
    )
    .await;
    assert_eq!(lamp["asset_id"], "prop_signal_lamp", "{lamp}");
    assert_eq!(lamp["needs_repair"], false, "{lamp}");
    let versions = lamp["versions"].as_array().expect("versions");
    assert_eq!(versions.len(), 1, "{lamp}");
    assert_eq!(versions[0]["version"], "1.0.0");
    assert_eq!(versions[0]["legacy"], true);
    assert!(
        versions[0]["ref"].as_str().unwrap().starts_with(&format!(
            "lil://{}/sketchbook/prop_signal_lamp@1.0.0#sha256=",
            ws.id
        )),
        "{lamp}"
    );
    // No approved version: every next version is 1.0.0.
    assert_eq!(
        lamp["next_versions"],
        json!({"major": "1.0.0", "minor": "1.0.0", "patch": "1.0.0"})
    );

    let crane = call_ok(&c, "asset.get", json!({"asset_id": "chr_paper_crane"})).await;
    assert_eq!(
        crane["project"], "sketchbook",
        "an omitted project is the workspace's default project"
    );
    assert_eq!(crane["versions"][0]["legacy"], false, "{crane}");
    assert_eq!(
        crane["next_versions"],
        json!({"major": "2.0.0", "minor": "1.1.0", "patch": "1.0.1"})
    );
    assert_eq!(crane["proposed_bump"], "minor");
    assert_eq!(crane["approved_version"], "1.0.0");
    assert_eq!(crane["type"], "image");
    assert_eq!(crane["status"], "candidate");
    assert!(crane["updated"].as_str().unwrap().ends_with('Z'), "{crane}");
    assert_eq!(crane["candidate_runs"].as_array().unwrap().len(), 2);
    assert_eq!(crane["human_edits"], json!([]));
    let sealed = "projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png";
    let state_of = |detail: &Value, file: &str| {
        detail["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == file)
            .map(|f| f["state"].clone())
    };
    assert_eq!(
        state_of(&crane, "v1.0.0/crane_b.png"),
        Some(json!("ok")),
        "{crane}"
    );

    // A needs_repair file state is `needs_repair` on the wire.
    open.index
        .set_state(&p(sealed), FileState::NeedsRepair)
        .await
        .unwrap();
    let crane = call_ok(&c, "asset.get", json!({"asset_id": "chr_paper_crane"})).await;
    assert_eq!(
        state_of(&crane, "v1.0.0/crane_b.png"),
        Some(json!("needs_repair"))
    );

    // An unknown asset, and a missing manifest.
    let unknown = call(&c, "asset.get", json!({"asset_id": "no_such_asset"}))
        .await
        .unwrap_err();
    assert_eq!(unknown.code, "asset.unknown", "{unknown:?}");
    let manifest = "projects/sketchbook/assets/prop_signal_lamp/prop_signal_lamp.manifest.json";
    outside_remove(&native(&ws.path, manifest));
    open.index.reconcile(Scope::All).await.unwrap();
    let missing = call(&c, "asset.get", json!({"asset_id": "prop_signal_lamp"}))
        .await
        .unwrap_err();
    assert_eq!(missing.code, "manifest.needs_repair", "{missing:?}");
    assert_eq!(missing.data.unwrap()["missing"], manifest);
    let page = call_ok(&c, "assets.query", json!({})).await;
    assert_eq!(page["total"], 2, "the asset stays listed: {page}");
    drop(open);
    hub.close_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: APP-025, CORE-047
async fn assets_query_filters_by_project_status_type_and_text() {
    let env = TestEnv::new();
    let ws = small_workspace(
        &env,
        &[
            (
                "alpha",
                "chr_paper_crane",
                Some("candidate"),
                Some("image"),
                "origami bird",
            ),
            (
                "alpha",
                "prop_lamp",
                Some("approved"),
                Some("prop_2d"),
                "signal light",
            ),
            (
                "beta",
                "chr_knight",
                Some("candidate"),
                Some("image"),
                "Ünïcödé space armour",
            ),
            ("beta", "env_wall", None, None, "harbor stones"),
        ],
    );
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let q = |args: Value| {
        let c = c.clone();
        async move { ids(&call_ok(&c, "assets.query", args).await) }
    };
    assert_eq!(
        q(json!({})).await,
        [
            "beta/chr_knight",
            "alpha/chr_paper_crane",
            "beta/env_wall",
            "alpha/prop_lamp"
        ]
    );
    assert_eq!(
        q(json!({"project": "alpha"})).await,
        ["alpha/chr_paper_crane", "alpha/prop_lamp"]
    );
    assert_eq!(
        q(json!({"status": "candidate"})).await,
        ["beta/chr_knight", "alpha/chr_paper_crane"]
    );
    assert_eq!(q(json!({"type": "prop_2d"})).await, ["alpha/prop_lamp"]);
    assert_eq!(q(json!({"text": "crane"})).await, ["alpha/chr_paper_crane"]);
    assert_eq!(
        q(json!({"text": "harb"})).await,
        ["beta/env_wall"],
        "prefix match"
    );
    assert_eq!(q(json!({"text": "ünïcödé"})).await, ["beta/chr_knight"]);
    assert_eq!(
        q(json!({"project": "beta", "status": "candidate", "type": "image", "text": "knight"}))
            .await,
        ["beta/chr_knight"]
    );
    assert!(q(json!({"project": "gamma"})).await.is_empty());
    assert!(
        q(json!({"text": "- \""})).await.is_empty(),
        "punctuation matches nothing"
    );
    assert_eq!(
        q(json!({"text": "  "})).await.len(),
        4,
        "blank text is no filter"
    );
    let page = call_ok(&c, "assets.query", json!({"status": "candidate"})).await;
    assert_eq!(page["total"], 2);
    assert_eq!(page["next_cursor"], Value::Null);
    let crane = &page["assets"][1];
    assert_eq!(
        crane["ref"],
        format!("lil://{}/alpha/chr_paper_crane", ws.id)
    );
    assert_eq!(crane["needs_repair"], false);
    for bad in [
        json!({"limit": 0}),
        json!({"limit": 1001}),
        json!({"extra": 1}),
        json!({"sort": {"field": "size", "dir": "asc"}}),
    ] {
        let refused = call(&c, "assets.query", bad.clone()).await.unwrap_err();
        assert_eq!(refused.code, "params.invalid", "{bad}: {refused:?}");
    }
    drop(open);
    hub.close_all().await;
}

/// Appendix J: the text search reads a string `notes_text` where it read
/// a string `notes`; note text itself is not part of `assets.query`'s
/// `text` search.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180
async fn text_search_reads_notes_text_but_not_note_text() {
    let env = TestEnv::new();
    let ws = env.make_workspace("query");
    let manifests = [
        (
            "chr_paper_crane",
            json!({"asset_id": "chr_paper_crane", "project": "alpha",
                   "notes_text": "folded quillwort paper"}),
        ),
        (
            "prop_lamp",
            json!({"asset_id": "prop_lamp", "project": "alpha", "notes_seq": 1,
                   "notes": [{"id": "n_00000001", "target": {"version": "1.0.0"},
                              "text": "brighter zanthoxyl glow", "state": "open",
                              "by": {"kind": "owner"}, "utc": "2026-12-01T00:00:00Z"}]}),
        ),
    ];
    for (asset, m) in &manifests {
        write_file(
            &native(
                &ws,
                &format!("projects/alpha/assets/{asset}/{asset}.manifest.json"),
            ),
            serde_json::to_string_pretty(m).unwrap().as_bytes(),
        );
    }
    let ws = workspace_ref(&ws);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let q = |args: Value| {
        let c = c.clone();
        async move { ids(&call_ok(&c, "assets.query", args).await) }
    };
    assert_eq!(q(json!({})).await.len(), 2, "both assets are indexed");
    assert_eq!(
        q(json!({"text": "quillwort"})).await,
        ["alpha/chr_paper_crane"],
        "a string notes_text is searched"
    );
    assert!(
        q(json!({"text": "zanthoxyl"})).await.is_empty(),
        "a region note's text is not searched"
    );
    drop(open);
    hub.close_all().await;
}

const STATUSES: [&str; 5] = [
    "planned",
    "in_progress",
    "candidate",
    "in_review",
    "approved",
];
const TYPES: [&str; 4] = ["image", "prop_2d", "audio", "model_3d"];

#[derive(Debug, Clone, PartialEq)]
struct Row {
    project: String,
    asset: String,
    status: Option<String>,
    kind: Option<String>,
    updated: i64,
}

impl Row {
    fn sort_value(&self, field: SortField) -> Value {
        match field {
            SortField::AssetId => json!(self.asset),
            SortField::Updated => json!(self.updated),
            SortField::Status => json!(self.status.clone().unwrap_or_default()),
            SortField::Type => json!(self.kind.clone().unwrap_or_default()),
        }
    }
}

fn cmp_values(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_i64().cmp(&y.as_i64()),
        _ => a.as_str().unwrap().cmp(b.as_str().unwrap()),
    }
}

#[tokio::test] // spec: APP-025, APP-138
async fn assets_query_pages_every_asset_exactly_once_in_order() {
    let fx = fx();
    let projects = ["alpha", "beta", "gamma"];
    let (mut no_status, mut no_type) = (0, 0);
    let mut rows = Vec::new();
    for i in 0..2500_usize {
        let project = projects[i % 3];
        let asset = format!("a{:04}", i / 3);
        let status = if i % 7 == 0 && no_status < 40 {
            no_status += 1;
            None
        } else {
            Some(STATUSES[i % 5])
        };
        let kind = if i % 11 == 1 && no_type < 40 {
            no_type += 1;
            None
        } else {
            Some(TYPES[(i / 3) % 4])
        };
        let updated = 1_700_000_000 + i64::try_from(i % 13).unwrap();
        let mut m = json!({"asset_id": asset, "project": project});
        if let Some(s) = status {
            m["status"] = json!(s);
        }
        if let Some(t) = kind {
            m["type"] = json!(t);
        }
        let rel = format!("projects/{project}/assets/{asset}/{asset}.manifest.json");
        fx.write(&rel, m.to_string().as_bytes());
        set_mtime(&fx.file(&rel), updated);
        rows.push(Row {
            project: project.into(),
            asset,
            status: status.map(str::to_string),
            kind: kind.map(str::to_string),
            updated,
        });
    }
    assert_eq!((no_status, no_type), (40, 40));
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();

    for field in [
        SortField::AssetId,
        SortField::Updated,
        SortField::Status,
        SortField::Type,
    ] {
        for dir in [SortDir::Asc, SortDir::Desc] {
            let mut want = rows.clone();
            want.sort_by(|a, b| {
                let by_value = cmp_values(&a.sort_value(field), &b.sort_value(field));
                let by_value = if dir == SortDir::Desc {
                    by_value.reverse()
                } else {
                    by_value
                };
                by_value
                    .then_with(|| a.project.cmp(&b.project))
                    .then_with(|| a.asset.cmp(&b.asset))
            });
            let want: Vec<(String, String)> =
                want.into_iter().map(|r| (r.project, r.asset)).collect();

            let mut q = query();
            q.sort = (field, dir);
            q.limit = 97;
            let mut got: Vec<(String, String)> = Vec::new();
            let mut cursor: Option<String> = None;
            let mut pages = 0;
            loop {
                q.after = cursor.as_deref().map(|c| decode_cursor(&q, c).unwrap());
                let page = index.assets(q.clone()).await.unwrap();
                assert_eq!(page.total, 2500, "{field:?} {dir:?}");
                assert!(page.rows.len() <= 97);
                got.extend(
                    page.rows
                        .iter()
                        .map(|r| (r.project.clone(), r.asset_id.clone())),
                );
                pages += 1;
                match page.next {
                    Some(k) => cursor = Some(encode_cursor(&q, &k)),
                    None => break,
                }
            }
            assert_eq!(pages, 26, "{field:?} {dir:?}");
            let unique: HashSet<&(String, String)> = got.iter().collect();
            assert_eq!(unique.len(), got.len(), "repeats for {field:?} {dir:?}");
            assert!(
                got == want,
                "{field:?} {dir:?}: the pages differ from the sorted list"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: APP-025
async fn assets_query_cursor_allows_a_new_limit() {
    let env = TestEnv::new();
    let list: Vec<(String, String)> = (0..300)
        .map(|i| ("p".to_string(), format!("a{i:03}")))
        .collect();
    let specs: Vec<Spec<'_>> = list
        .iter()
        .map(|(p, a)| (p.as_str(), a.as_str(), Some("planned"), Some("image"), ""))
        .collect();
    let ws = small_workspace(&env, &specs);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let first = call_ok(&c, "assets.query", json!({"limit": 97})).await;
    assert_eq!(ids(&first).len(), 97);
    assert_eq!(first["total"], 300);
    let cursor = first["next_cursor"].as_str().expect("a cursor").to_string();
    let second = call_ok(&c, "assets.query", json!({"limit": 50, "cursor": cursor})).await;
    let want: Vec<String> = (97..147).map(|i| format!("p/a{i:03}")).collect();
    assert_eq!(ids(&second), want);
    let rest = call_ok(
        &c,
        "assets.query",
        json!({"limit": 1000, "cursor": second["next_cursor"]}),
    )
    .await;
    assert_eq!(ids(&rest).len(), 153);
    assert_eq!(
        rest["next_cursor"],
        Value::Null,
        "the last page has no cursor"
    );
    drop(open);
    hub.close_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: APP-025, ARCH-089
async fn assets_query_cursor_survives_an_unrelated_write() {
    let env = TestEnv::new();
    let names: Vec<String> = (0..10).map(|i| format!("a{i:02}")).collect();
    let specs: Vec<Spec<'_>> = names
        .iter()
        .map(|a| ("p", a.as_str(), Some("planned"), Some("image"), ""))
        .collect();
    let ws = small_workspace(&env, &specs);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let all = call_ok(&c, "assets.query", json!({"limit": 8})).await;
    let want: Vec<String> = ids(&all)[4..8].to_vec();
    let first = call_ok(&c, "assets.query", json!({"limit": 4})).await;
    let cursor = first["next_cursor"].as_str().unwrap().to_string();

    // A write to an asset already returned, a manifest edit that keeps the sort value, and a
    // rebuild of the whole index.
    open.store
        .write(
            &p("projects/p/assets/a01/notes.txt"),
            b"n".to_vec(),
            Expect::New,
            Writer::Other,
        )
        .await
        .unwrap();
    open.store
        .edit_manifest(
            &p("projects/p/assets/a05/a05.manifest.json"),
            &|m| {
                m.set("status", json!("in_progress"));
                Ok(())
            },
            Writer::Other,
        )
        .await
        .unwrap();
    open.index.rebuild().await.unwrap();
    let second = call_ok(&c, "assets.query", json!({"limit": 4, "cursor": cursor})).await;
    assert_eq!(ids(&second), want);
    assert_eq!(second["total"], 10);
    drop(open);
    hub.close_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: APP-025
async fn assets_query_cursor_of_another_query_is_params_invalid() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("cursor"));
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let first = call_ok(
        &c,
        "assets.query",
        json!({"status": "candidate", "limit": 1}),
    )
    .await;
    let cursor = first["next_cursor"].as_str().expect("a cursor").to_string();
    let ok = call_ok(
        &c,
        "assets.query",
        json!({"status": "candidate", "limit": 1, "cursor": cursor}),
    )
    .await;
    assert_eq!(ids(&ok), ["sketchbook/prop_signal_lamp"]);

    let truncated = &cursor[..cursor.len() - 4];
    for args in [
        json!({"status": "planned", "cursor": cursor}),
        json!({"status": "candidate", "sort": {"field": "updated", "dir": "asc"}, "cursor": cursor}),
        json!({"status": "candidate", "cursor": truncated}),
        json!({"status": "candidate", "cursor": "not a cursor"}),
    ] {
        let refused = call(&c, "assets.query", args.clone()).await.unwrap_err();
        assert_eq!(refused.code, "params.invalid", "{args}: {refused:?}");
    }
    // The pure check agrees.
    let mut q = query();
    q.status = Some(Choice::One("candidate".into()));
    assert!(decode_cursor(&q, &cursor).is_ok());
    q.status = Some(Choice::One("planned".into()));
    assert!(decode_cursor(&q, &cursor).is_err());
    drop(open);
    hub.close_all().await;
}

#[test] // spec: CORE-010, CORE-041
fn kind_of_reads_the_path_alone() {
    let cases = [
        ("projects/p/assets/a/a.manifest.json", FileKind::Manifest),
        (
            "projects/p/assets/a/other.manifest.json",
            FileKind::Manifest,
        ),
        (
            "projects/p/assets/a/candidates/r_20270101_0800/x.png",
            FileKind::Candidate,
        ),
        ("projects/p/assets/a/v1.0.0/x.png", FileKind::Sealed),
        ("projects/p/assets/a/V2.1.0/sub/x.png", FileKind::Sealed),
        ("projects/p/assets/a/work/x.psd", FileKind::Work),
        ("projects/p/assets/a/prompts/x.txt", FileKind::Other),
        ("projects/p/project.yaml", FileKind::Other),
        ("notes/a.manifest.json", FileKind::Other),
    ];
    for (path, want) in cases {
        assert_eq!(kind_of(&p(path)), want, "{path}");
    }
}

#[test] // spec: APP-025
fn cursor_round_trips_and_is_bound_to_the_query() {
    let mut q = query();
    q.sort = (SortField::Updated, SortDir::Desc);
    let k = lil_core::index::Keyset {
        sort_value: json!(1_700_000_005),
        project: "p".into(),
        asset_id: "a".into(),
    };
    let cursor = encode_cursor(&q, &k);
    assert!(
        cursor
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert_eq!(decode_cursor(&q, &cursor), Ok(k.clone()));
    let mut other = q.clone();
    other.limit = 5;
    assert_eq!(
        decode_cursor(&other, &cursor),
        Ok(k),
        "limit isn't part of it"
    );
    other.text = Some("x".into());
    assert!(decode_cursor(&other, &cursor).is_err());
}
