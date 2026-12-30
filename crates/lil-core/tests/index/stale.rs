//! The derived `stale` flag (CORE-048, I6).

use super::*;

const DEP: &str = "projects/p/assets/dep/dep.manifest.json";

/// The derived flag: an input behind its target's approved version (by semver), unless pinned;
/// a target the index doesn't hold makes nothing stale; the stored status is left alone.
#[tokio::test] // spec: CORE-048
async fn derived_stale_follows_inputs_pins_and_indexed_targets() {
    let fx = fx();
    put_stale_assets(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let behind = index.asset("p", "behind").await.unwrap().unwrap();
    assert!(
        behind.stale,
        "an input behind the target's approved version"
    );
    assert_eq!(
        behind.status.as_deref(),
        Some("approved"),
        "the stored status is the manifest's"
    );
    assert!(!stale_of(&index, "pinned").await, "a pinned target");
    assert!(
        !stale_of(&index, "current").await,
        "the input names the approved version"
    );
    assert!(stale_of(&index, "semver").await, "9.0.0 < 10.0.0 by semver");
    assert!(
        !stale_of(&index, "unindexed").await,
        "targets the index doesn't hold"
    );
    assert!(!stale_of(&index, "target").await);
}

/// A newer approved version of the target flips its dependent at the next reconcile or store
/// change, with no write to the dependent's manifest; an input written up to it clears it.
#[tokio::test] // spec: CORE-048
async fn a_newer_approved_target_makes_its_dependent_stale_without_writing_it() {
    let fx = fx();
    fx.write(TARGET, &approved_json("p", "target", "1.0.0", &[], &[]));
    put_dependent(&fx, "dep", &["target@1.0.0"], &[]);
    let state = Arc::new(
        StateDb::open(
            &fx.root.parent().unwrap().join("local-st").join("state.db"),
            StateScope::Workspace,
            no_fatal(),
        )
        .unwrap(),
    );
    let store = Store::new(
        fx.root.clone(),
        state,
        FailPoints::none(),
        fx.clock.clone(),
        Arc::new(SeqIds::new()),
        Arc::new(SystemProbe),
    );
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    store.set_sink(index.clone());
    assert!(!stale_of(&index, "dep").await);
    let dep_bytes = std::fs::read(fx.file(DEP)).unwrap();

    // An edit outside the suite approves 2.0.0; a reconcile of the target's manifest alone flips
    // the dependent.
    fx.write(
        TARGET,
        &manifest_json(
            "p",
            "target",
            json!({"status": "approved", "approved_version": "2.0.0", "description": "again"}),
        ),
    );
    index
        .reconcile(Scope::Paths(vec![p(TARGET)]))
        .await
        .unwrap();
    assert!(stale_of(&index, "dep").await);
    let dep = index.asset("p", "dep").await.unwrap().unwrap();
    assert_eq!(dep.status.as_deref(), Some("approved"));
    assert_eq!(
        std::fs::read(fx.file(DEP)).unwrap(),
        dep_bytes,
        "the dependent's manifest isn't written"
    );

    // The store writes the dependent's input up to 2.0.0: not stale.
    store
        .write(
            &p(DEP),
            approved_json("p", "dep", "1.0.0", &["target@2.0.0"], &[]),
            Expect::Hash(sha256_bytes(&dep_bytes)),
            Writer::Other,
        )
        .await
        .unwrap();
    assert!(!stale_of(&index, "dep").await);

    // The store approves the target at 3.0.0: stale again, the dependent untouched.
    let dep_bytes = std::fs::read(fx.file(DEP)).unwrap();
    let target_bytes = std::fs::read(fx.file(TARGET)).unwrap();
    store
        .write(
            &p(TARGET),
            approved_json("p", "target", "3.0.0", &[], &[]),
            Expect::Hash(sha256_bytes(&target_bytes)),
            Writer::Other,
        )
        .await
        .unwrap();
    assert!(stale_of(&index, "dep").await);
    assert_eq!(std::fs::read(fx.file(DEP)).unwrap(), dep_bytes);
}

/// `stale` filters `true` and `false`, by AND with the other filters; absent, the query hash is
/// as before, and given, it is another query's.
#[tokio::test] // spec: CORE-048, APP-025
async fn assets_query_filters_by_derived_stale() {
    let fx = fx();
    put_stale_assets(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let with = |stale: Option<bool>| AssetQuery { stale, ..query() };
    assert_eq!(
        ids_of(&index, with(Some(true))).await,
        ["p/behind", "p/semver"]
    );
    assert_eq!(
        ids_of(&index, with(Some(false))).await,
        ["p/current", "p/pinned", "p/t10", "p/target", "p/unindexed"]
    );
    assert_eq!(ids_of(&index, with(None)).await.len(), 7);
    let and = AssetQuery {
        text: Some("behind".into()),
        ..with(Some(true))
    };
    assert_eq!(ids_of(&index, and).await, ["p/behind"]);
    let none = AssetQuery {
        text: Some("behind".into()),
        ..with(Some(false))
    };
    assert!(ids_of(&index, none).await.is_empty());

    assert_eq!(query_hash(&with(None)), "c78b31294f700b74", "as before");
    let (yes, no) = (
        query_hash(&with(Some(true))),
        query_hash(&with(Some(false))),
    );
    assert_ne!(yes, "c78b31294f700b74");
    assert_ne!(no, "c78b31294f700b74");
    assert_ne!(yes, no);
    let k = lil_core::index::Keyset {
        sort_value: json!("behind"),
        project: "p".into(),
        asset_id: "behind".into(),
    };
    let plain = encode_cursor(&with(None), &k);
    assert!(decode_cursor(&with(Some(true)), &plain).is_err());
    let stale = encode_cursor(&with(Some(true)), &k);
    assert_eq!(decode_cursor(&with(Some(true)), &stale), Ok(k));
    assert!(decode_cursor(&with(Some(false)), &stale).is_err());
}

/// Through the tools: `AssetSummary.stale` on `assets.query` and `asset.get`, the `stale`
/// argument, and a cursor of a query without it refused with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-048, APP-025
async fn the_tools_report_and_filter_derived_stale() {
    let env = TestEnv::new();
    let ws = env.make_workspace("stale");
    for (asset, bytes) in [
        (
            "target",
            approved_json("sketchbook", "target", "2.0.0", &[], &[]),
        ),
        (
            "behind",
            approved_json("sketchbook", "behind", "1.0.0", &["target@1.0.0"], &[]),
        ),
        (
            "current",
            approved_json("sketchbook", "current", "1.0.0", &["target@2.0.0"], &[]),
        ),
    ] {
        write_file(
            &native(
                &ws,
                &format!("projects/sketchbook/assets/{asset}/{asset}.manifest.json"),
            ),
            &bytes,
        );
    }
    let ws = workspace_ref(&ws);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let page = call_ok(&c, "assets.query", json!({"stale": true})).await;
    assert_eq!(ids(&page), ["sketchbook/behind"]);
    assert_eq!(page["assets"][0]["stale"], true, "{page}");
    assert_eq!(page["assets"][0]["status"], "approved", "{page}");
    let page = call_ok(&c, "assets.query", json!({"stale": false})).await;
    assert_eq!(ids(&page), ["sketchbook/current", "sketchbook/target"]);
    assert!(
        page["assets"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["stale"] == false),
        "{page}"
    );
    let behind = call_ok(
        &c,
        "asset.get",
        json!({"project": "sketchbook", "asset_id": "behind"}),
    )
    .await;
    assert_eq!(behind["stale"], true, "{behind}");
    // `runs_waiting` (CORE-023): none of these has a run, so the facet lists no count.
    let page = call_ok(
        &c,
        "assets.query",
        json!({"runs_waiting": false, "facets": true}),
    )
    .await;
    assert_eq!(page["total"], 3, "{page}");
    assert_eq!(page["facets"]["runs_waiting"], json!([]), "{page}");
    let page = call_ok(&c, "assets.query", json!({"runs_waiting": true})).await;
    assert_eq!(page["total"], 0, "{page}");

    let plain = call_ok(&c, "assets.query", json!({"limit": 1})).await;
    let cursor = plain["next_cursor"].as_str().expect("a cursor").to_string();
    let next = call_ok(&c, "assets.query", json!({"limit": 1, "cursor": cursor})).await;
    assert_eq!(ids(&next), ["sketchbook/current"]);
    let refused = call(
        &c,
        "assets.query",
        json!({"stale": false, "limit": 1, "cursor": cursor}),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "params.invalid", "{refused:?}");
    drop(open);
    hub.close_all().await;
}

/// `registry/redirects.yaml` with one entry, `p/<from>` to `p/<to>`.
fn one_redirect(from: &str, to: &str) -> Vec<u8> {
    format!(
        "redirects:\n  - from: p/{from}\n    to: p/{to}\n    moved_utc: 2026-11-01T10:00:00Z\n    by: cli\n"
    )
    .into_bytes()
}

/// The background verification reads the redirects file a store change left unverified: when it
/// takes the file's new content, the redirects the index follows are that content's, at once
/// and after the next reconcile (which finds the file unchanged).
#[tokio::test] // spec: CORE-048, ARCH-125, CORE-047
async fn verify_takes_the_redirects_it_reads() {
    const REDIRECTS: &str = "registry/redirects.yaml";
    let fx = fx();
    fx.write(TARGET, &approved_json("p", "target", "2.0.0", &[], &[]));
    fx.write(
        "projects/p/assets/older/older.manifest.json",
        &approved_json("p", "older", "1.0.0", &[], &[]),
    );
    put_dependent(&fx, "dep", &["gone@1.0.0"], &[]);
    let probe = Arc::new(SystemProbe);
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();
    assert!(!stale_of(&index, "dep").await);

    // The store writes the file and reports it without a hash: its row stays unverified.
    fx.write(REDIRECTS, &one_redirect("gone", "older"));
    index
        .applied(&[StoreEvent {
            path: p(REDIRECTS),
            kind: ChangeKind::Written,
            sha256: None,
            identity: Some(probe.identity(&fx.file(REDIRECTS)).unwrap()),
        }])
        .await;
    assert!(!stale_of(&index, "dep").await, "older is at 1.0.0");

    // The file changes with no event; the verification reads it.
    fx.write(REDIRECTS, &one_redirect("gone", "target"));
    assert!(index.verify_pending(100).await.unwrap().is_empty());
    assert!(stale_of(&index, "dep").await, "after the verification");
    index.reconcile(Scope::All).await.unwrap();
    assert!(stale_of(&index, "dep").await, "after the next reconcile");
}
