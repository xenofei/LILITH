//! Plan 4c's region notes: `note.add`, `note.update` and `note.remove` and their results, the note
//! in `asset.get` with `counted` and `untrusted`, the limits, whose note an agent may edit, ids
//! that are never reused, `notes_changed` on the asset's and the project's topics, sign-off moving
//! the chosen files' notes to the version, snapshots without notes, and `assets.query`'s `notes`
//! filter, `facets.notes` and `AssetSummary.open_notes` (spec CORE-180, ARCH-044, ARCH-060;
//! Appendix J "Notes in the manifest", "Note tools", "Notes in results", "Events", "Sign-off and
//! maintenance"). Driven through the note, asset and query tools from the `ui:test` app (your
//! own calls), `lil-mcp` under the fake `claude` (an agent), a `cli` connection, events and the
//! manifests on disk (QA-018).

mod p4b;
mod support;

use std::time::Instant;

use lil_testkit::{McpStdio, TestApp};
use p4b::*;
use serde_json::{Value, json};
use support::*;

const KITE: &str = "prop_kite";
const MOTH: &str = "prop_moth";

/// `{project, asset_id}` of a sketchbook asset plus the members of `extra`.
fn args(asset_id: &str, extra: Value) -> Value {
    let mut all = json!({"project": PROJECT, "asset_id": asset_id});
    for (k, v) in extra.as_object().into_iter().flatten() {
        all[k] = v.clone();
    }
    all
}

/// `tool` (a note tool) on `asset_id` with `extra`, checked to succeed: its `structured`.
fn note_ok(c: &mut impl Caller, tool: &str, asset_id: &str, extra: Value) -> Value {
    write_ok(c, tool, args(asset_id, extra))
}

/// The `error` of `tool` on `asset_id` with `extra`, which must fail.
fn note_refused(c: &mut impl Caller, tool: &str, asset_id: &str, extra: Value) -> Value {
    let outcome = c.tool(tool, args(asset_id, extra.clone()), Some(&key()));
    assert_eq!(
        outcome["status"], "error",
        "{tool} {extra} did not fail: {outcome}"
    );
    outcome["error"].clone()
}

/// The `id` of a `note.add` result.
fn id_of(added: &Value) -> String {
    added["id"]
        .as_str()
        .unwrap_or_else(|| panic!("no id: {added}"))
        .to_string()
}

/// `note.add` of a whole-file note with `text` on `target`, checked to succeed: the note's id.
fn add(c: &mut impl Caller, asset_id: &str, target: Value, text: &str) -> String {
    id_of(&note_ok(
        c,
        "note.add",
        asset_id,
        json!({"target": target, "text": text}),
    ))
}

/// `asset.get`'s `notes`.
fn notes(c: &mut impl Caller, asset_id: &str) -> Vec<Value> {
    let detail = asset_get(c, asset_id);
    detail["notes"]
        .as_array()
        .unwrap_or_else(|| panic!("asset.get has no notes list: {detail}"))
        .clone()
}

/// The manifest's `notes` list.
fn stored_notes(manifest: &Value) -> &Vec<Value> {
    manifest["notes"]
        .as_array()
        .unwrap_or_else(|| panic!("no notes list in the manifest: {manifest}"))
}

/// The note `id` in `asset.get`.
fn note(c: &mut impl Caller, asset_id: &str, id: &str) -> Value {
    let all = notes(c, asset_id);
    all.iter()
        .find(|n| n["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("asset.get lists no note {id}: {all:?}"))
}

/// Whether `v` has no member `key` (or a `null` one).
fn absent(v: &Value, key: &str) -> bool {
    v.get(key).is_none_or(Value::is_null)
}

/// `{version: "1.0.0"}`: the version's display file.
fn v1() -> Value {
    json!({"version": "1.0.0"})
}

/// A note as an older or hand-written manifest holds it: open, yours, on version 1.0.0.
fn written_note(n: u32) -> Value {
    json!({"id": format!("n_{n:08x}"), "target": v1(), "text": format!("note {n}"),
           "state": "open", "by": {"kind": "owner"}, "utc": "2026-12-01T10:00:00Z"})
}

/// The `asset:` topic of the sketchbook asset `asset_id`.
fn asset_topic(s: &Served, asset_id: &str) -> String {
    format!("asset:lil://{}/{PROJECT}/{asset_id}", s.ws_id())
}

const PROJECT_TOPIC: &str = "project:sketchbook";

/// The next `notes_changed` on each of the asset's topic and the project's topic (in either
/// order), read from a connection following both; other events are skipped. The whole wait is
/// bounded by [`DEADLINE`].
fn notes_changed(c: &mut impl Caller, asset_topic: &str) -> (Value, Value) {
    let deadline = Instant::now() + DEADLINE;
    let (mut on_asset, mut on_project) = (None, None);
    while on_asset.is_none() || on_project.is_none() {
        let left = deadline.saturating_duration_since(Instant::now());
        let event = c.next_event(left).unwrap_or_else(|| {
            panic!(
                "no notes_changed on both topics within {DEADLINE:?}; got {on_asset:?} and \
                 {on_project:?}"
            )
        });
        if event["kind"] != "event" || event["data"]["kind"] != "notes_changed" {
            continue;
        }
        if event["topic"] == asset_topic && on_asset.is_none() {
            on_asset = Some(event["data"].clone());
        } else if event["topic"] == PROJECT_TOPIC && on_project.is_none() {
            on_project = Some(event["data"].clone());
        }
    }
    (on_asset.unwrap_or_default(), on_project.unwrap_or_default())
}

/// An agent: `lil-mcp` under the fake `claude`, initialized.
fn agent(s: &Served) -> McpStdio {
    let mut mcp = s.env.mcp_under_claude();
    mcp_initialize(&mut mcp);
    mcp
}

/// The agent's call of the lowered tool `tool` on the crane with `extra` and a fresh
/// `retry_token`: the `Outcome` JSON of the result.
fn agent_call(mcp: &mut McpStdio, tool: &str, extra: Value) -> Value {
    let mut all = args(CRANE, extra);
    all["retry_token"] = json!(key());
    mcp_call(mcp, tool, all).json
}

/// [`agent_call`], checked to succeed: its `structured`.
fn agent_ok(mcp: &mut McpStdio, tool: &str, extra: Value) -> Value {
    let outcome = agent_call(mcp, tool, extra.clone());
    assert_eq!(
        outcome["status"], "ok",
        "the agent's {tool} {extra} did not succeed: {outcome}"
    );
    outcome["structured"].clone()
}

/// The app for your own calls.
fn yours(s: &Served) -> TestApp {
    app_4b(&s.env, Some(&s.ws), &[])
}

#[test] // spec: CORE-180
fn add_update_remove_round_trip() {
    let s = Served::start();
    let mut app = yours(&s);

    let point = json!({"kind": "point", "x": 0.25, "y": 0.5});
    let added = note_ok(
        &mut app,
        "note.add",
        CRANE,
        json!({"target": v1(), "region": point, "text": "  Fix the wing  "}),
    );
    assert_eq!(added, json!({"id": "n_00000001", "open_notes": 1}));
    let rect = json!({"kind": "rect", "x": 0.1, "y": 0.2, "w": 0.3, "h": 0.4});
    let added = note_ok(
        &mut app,
        "note.add",
        CRANE,
        json!({"target": {"run_id": CRANE_OPEN_RUN, "file": "crane_c.png"}, "region": rect,
               "text": "Too dark"}),
    );
    assert_eq!(added, json!({"id": "n_00000002", "open_notes": 2}));
    // The version's display file named as a file is stored as `{version}`.
    let added = note_ok(
        &mut app,
        "note.add",
        CRANE,
        json!({"target": {"version": "1.0.0", "file": "crane_b.png"}, "text": "Crop it"}),
    );
    assert_eq!(added, json!({"id": "n_00000003", "open_notes": 3}));

    let first = note(&mut app, CRANE, "n_00000001");
    assert_eq!(first["target"], v1(), "{first}");
    assert_eq!(first["region"], point, "{first}");
    assert_eq!(first["text"], "Fix the wing", "stored trimmed: {first}");
    assert_eq!(first["state"], "open", "{first}");
    assert_eq!(first["by"]["kind"], "owner", "{first}");
    assert!(
        first["utc"]
            .as_str()
            .is_some_and(|u| u.contains('T') && u.ends_with('Z')),
        "{first}"
    );
    assert_eq!(first["counted"], true, "{first}");
    assert!(absent(&first, "untrusted"), "your note: {first}");
    assert!(absent(&first, "resolved"), "{first}");
    let second = note(&mut app, CRANE, "n_00000002");
    assert_eq!(
        second["target"],
        json!({"run_id": CRANE_OPEN_RUN, "file": "crane_c.png"}),
        "{second}"
    );
    assert_eq!(second["region"], rect, "{second}");
    assert_eq!(second["counted"], true, "{second}");
    assert_eq!(note(&mut app, CRANE, "n_00000003")["target"], v1());

    // `region: null` makes it a whole-file note.
    let updated = note_ok(
        &mut app,
        "note.update",
        CRANE,
        json!({"id": "n_00000001", "text": "Fix the left wing", "region": null}),
    );
    assert_eq!(updated["open_notes"], 3, "{updated}");
    let changed = &updated["note"];
    assert_eq!(changed["id"], "n_00000001", "{updated}");
    assert_eq!(changed["text"], "Fix the left wing", "{updated}");
    assert!(absent(changed, "region"), "{updated}");
    assert_eq!(changed["counted"], true, "{updated}");
    assert!(absent(changed, "untrusted"), "{updated}");

    // Resolved and opened again. The approved version is the note's own, so no `in_version`.
    let resolved = note_ok(
        &mut app,
        "note.update",
        CRANE,
        json!({"id": "n_00000001", "state": "resolved"}),
    );
    assert_eq!(resolved["open_notes"], 2, "{resolved}");
    assert_eq!(resolved["note"]["state"], "resolved", "{resolved}");
    let record = &resolved["note"]["resolved"];
    assert_eq!(record["by"]["kind"], "owner", "{resolved}");
    assert!(record["utc"].is_string(), "{resolved}");
    assert!(absent(record, "in_version"), "{resolved}");
    let reopened = note_ok(
        &mut app,
        "note.update",
        CRANE,
        json!({"id": "n_00000001", "state": "open"}),
    );
    assert_eq!(reopened["open_notes"], 3, "{reopened}");
    assert_eq!(reopened["note"]["state"], "open", "{reopened}");
    assert!(absent(&reopened["note"], "resolved"), "{reopened}");

    let removed = note_ok(&mut app, "note.remove", CRANE, json!({"id": "n_00000003"}));
    assert_eq!(removed, json!({"open_notes": 2}));
    let removed = note_ok(&mut app, "note.remove", CRANE, json!({"id": "n_00000002"}));
    assert_eq!(removed, json!({"open_notes": 1}));

    let left = notes(&mut app, CRANE);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0]["id"], "n_00000001", "{left:?}");
    assert_eq!(left[0]["text"], "Fix the left wing", "{left:?}");
    assert!(absent(&left[0], "region"), "{left:?}");

    // The live manifest holds the note and the highest number ever minted.
    let manifest = s.manifest(CRANE);
    let stored = stored_notes(&manifest);
    assert_eq!(stored.len(), 1, "{manifest}");
    assert_eq!(stored[0]["id"], "n_00000001", "{manifest}");
    assert_eq!(stored[0]["target"], v1(), "{manifest}");
    assert_eq!(stored[0]["by"]["kind"], "owner", "{manifest}");
    assert_eq!(manifest["notes_seq"], 3, "{manifest}");
}

#[test] // spec: CORE-180
fn the_limits() {
    // The crane already holds 500 notes, every one of them counted.
    let mut s = Served::start_with(
        |_, ws| {
            let held: Vec<Value> = (1..=500).map(written_note).collect();
            add_manifest_fields(ws, CRANE, &format!(r#""notes": {}"#, Value::from(held)));
        },
        &[],
    );
    let mut app = yours(&s);
    let run = run_id_of(&import(
        &mut s.pipe,
        &s.env,
        KITE,
        &[("kite.png", b"kite one")],
    ));
    let target = json!({"run_id": run, "file": "kite.png"});

    // 2,000 characters after trimming, counted in code points (each of these is two UTF-16
    // units and four bytes).
    let longest = "\u{1F642}".repeat(2000);
    let kept = add(&mut app, KITE, target.clone(), &format!("  {longest}\n"));
    assert_eq!(note(&mut app, KITE, &kept)["text"], longest.as_str());
    for text in [
        "\u{1F642}".repeat(2001),
        "  \n\t ".to_string(),
        String::new(),
    ] {
        let error = note_refused(
            &mut app,
            "note.add",
            KITE,
            json!({"target": target, "text": text}),
        );
        assert_eq!(error["code"], "params.invalid", "{error}");
    }
    let error = note_refused(
        &mut app,
        "note.update",
        KITE,
        json!({"id": kept, "text": "a".repeat(2001)}),
    );
    assert_eq!(error["code"], "params.invalid", "{error}");

    // Regions are fractions from 0 to 1, with `x + w` and `y + h` at most 1.
    let whole = json!({"kind": "rect", "x": 0, "y": 0, "w": 1, "h": 1});
    note_ok(
        &mut app,
        "note.add",
        KITE,
        json!({"target": target, "region": whole, "text": "The whole picture"}),
    );
    for region in [
        json!({"kind": "point", "x": 1.5, "y": 0.5}),
        json!({"kind": "point", "x": 0.5, "y": -0.1}),
        json!({"kind": "rect", "x": 0.5, "y": 0.2, "w": 0.6, "h": 0.1}),
        json!({"kind": "rect", "x": 0.1, "y": 0.5, "w": 0.1, "h": 0.6}),
    ] {
        let error = note_refused(
            &mut app,
            "note.add",
            KITE,
            json!({"target": target, "region": region, "text": "Here"}),
        );
        assert_eq!(error["code"], "params.invalid", "{region}: {error}");
        let error = note_refused(
            &mut app,
            "note.update",
            KITE,
            json!({"id": kept, "region": region}),
        );
        assert_eq!(error["code"], "params.invalid", "{region}: {error}");
    }

    // An unknown id.
    for (tool, extra) in [
        (
            "note.update",
            json!({"id": "n_000000ff", "state": "resolved"}),
        ),
        ("note.remove", json!({"id": "n_000000ff"})),
    ] {
        let error = note_refused(&mut app, tool, KITE, extra);
        assert_eq!(error["code"], "note.unknown", "{tool}: {error}");
        assert_eq!(error["data"]["id"], "n_000000ff", "{tool}: {error}");
    }

    // At most 500 notes an asset.
    let error = note_refused(
        &mut app,
        "note.add",
        CRANE,
        json!({"target": v1(), "text": "One too many"}),
    );
    assert_eq!(error["code"], "note.limit", "{error}");
    assert_eq!(error["data"]["limit"], 500, "{error}");
    note_ok(&mut app, "note.remove", CRANE, json!({"id": "n_00000001"}));
    add(&mut app, CRANE, v1(), "Room for one more");
}

#[test] // spec: CORE-180, ARCH-060
fn an_agent_resolves_any_note_but_edits_only_its_own() {
    let mut s = Served::start();
    let mut app = yours(&s);
    let mut mcp = agent(&s);

    // Your note has a region, so that each refused call below is a real change to its text,
    // its region or its existence.
    let mine = id_of(&note_ok(
        &mut app,
        "note.add",
        CRANE,
        json!({"target": v1(), "region": {"kind": "point", "x": 0.25, "y": 0.25},
               "text": "Yours"}),
    ));
    let theirs = id_of(&agent_ok(
        &mut mcp,
        "note_add",
        json!({"target": v1(), "text": "An agent's"}),
    ));

    // An agent's note is tagged untrusted; yours isn't.
    let listed = note(&mut s.pipe, CRANE, &theirs);
    assert_eq!(listed["untrusted"], true, "{listed}");
    assert_eq!(listed["by"]["kind"], "claude_code", "{listed}");
    let listed = note(&mut s.pipe, CRANE, &mine);
    assert!(absent(&listed, "untrusted"), "{listed}");
    assert_eq!(listed["by"]["kind"], "owner", "{listed}");

    // It may not change the text or region of, or remove, your note.
    for extra in [
        json!({"id": mine, "text": "Changed"}),
        json!({"id": mine, "region": {"kind": "point", "x": 0.5, "y": 0.5}}),
        json!({"id": mine, "region": null}),
    ] {
        let refused = agent_call(&mut mcp, "note_update", extra.clone());
        assert_eq!(error_code(&refused), "caller.not_allowed", "{extra}");
    }
    let refused = agent_call(&mut mcp, "note_remove", json!({"id": mine}));
    assert_eq!(error_code(&refused), "caller.not_allowed", "{refused}");
    let kept = note(&mut s.pipe, CRANE, &mine);
    assert_eq!(kept["text"], "Yours", "{kept}");
    assert_eq!(
        kept["region"],
        json!({"kind": "point", "x": 0.25, "y": 0.25}),
        "{kept}"
    );

    // It may resolve and reopen any note.
    let resolved = agent_ok(
        &mut mcp,
        "note_update",
        json!({"id": mine, "state": "resolved"}),
    );
    assert_eq!(resolved["note"]["state"], "resolved", "{resolved}");
    assert_eq!(
        resolved["note"]["resolved"]["by"]["kind"], "claude_code",
        "{resolved}"
    );
    let reopened = agent_ok(
        &mut mcp,
        "note_update",
        json!({"id": mine, "state": "open"}),
    );
    assert_eq!(reopened["note"]["state"], "open", "{reopened}");

    // It may edit and remove its own.
    let edited = agent_ok(
        &mut mcp,
        "note_update",
        json!({"id": theirs, "text": "An agent's, edited", "region": {"kind": "point", "x": 0.1, "y": 0.9}}),
    );
    assert_eq!(edited["note"]["text"], "An agent's, edited", "{edited}");
    assert_eq!(edited["note"]["untrusted"], true, "{edited}");
    agent_ok(&mut mcp, "note_remove", json!({"id": theirs}));

    // Your own calls may edit, resolve and remove any note.
    let other = id_of(&agent_ok(
        &mut mcp,
        "note_add",
        json!({"target": v1(), "text": "Another"}),
    ));
    let changed = note_ok(
        &mut app,
        "note.update",
        CRANE,
        json!({"id": other, "text": "Changed by you"}),
    );
    assert_eq!(changed["note"]["text"], "Changed by you", "{changed}");
    note_ok(
        &mut app,
        "note.update",
        CRANE,
        json!({"id": other, "state": "resolved"}),
    );
    note_ok(&mut app, "note.remove", CRANE, json!({ "id": other }));
    let left: Vec<Value> = notes(&mut s.pipe, CRANE)
        .iter()
        .map(|n| n["id"].clone())
        .collect();
    assert_eq!(left, [json!(mine)], "{left:?}");
}

#[test] // spec: CORE-180, ARCH-044
fn notes_changed_reaches_both_topics() {
    let s = Served::start();
    let mut app = yours(&s);
    let topic = asset_topic(&s, CRANE);
    let mut listener = session(&s.env, Some(&s.ws));
    subscribe_live(&mut listener, &[&topic, PROJECT_TOPIC]);

    let id = add(&mut app, CRANE, v1(), "Fix the wing");
    let expect = |change: &str, open_notes: u64| {
        let on_asset = json!({"kind": "notes_changed", "id": id, "change": change,
                              "open_notes": open_notes});
        let mut on_project = on_asset.clone();
        on_project["asset_id"] = json!(CRANE);
        (on_asset, on_project)
    };
    assert_eq!(notes_changed(&mut listener, &topic), expect("added", 1));

    note_ok(
        &mut app,
        "note.update",
        CRANE,
        json!({"id": id, "text": "Fix the left wing"}),
    );
    assert_eq!(notes_changed(&mut listener, &topic), expect("updated", 1));
    note_ok(
        &mut app,
        "note.update",
        CRANE,
        json!({"id": id, "state": "resolved"}),
    );
    assert_eq!(notes_changed(&mut listener, &topic), expect("updated", 0));
    note_ok(&mut app, "note.remove", CRANE, json!({ "id": id }));
    assert_eq!(notes_changed(&mut listener, &topic), expect("removed", 0));
}

#[test] // spec: CORE-180
fn signoff_moves_the_chosen_files_notes_to_the_version() {
    let mut s = Served::start();
    let mut app = yours(&s);
    let run = run_id_of(&import(
        &mut s.pipe,
        &s.env,
        KITE,
        &[
            ("kite_a.png", b"kite a"),
            ("kite_b.png", b"kite b"),
            ("kite_c.png", b"kite c"),
        ],
    ));
    let on = |name: &str| json!({"run_id": run, "file": name});
    let a = add(&mut app, KITE, on("kite_a.png"), "On the display file");
    let rect = json!({"kind": "rect", "x": 0.1, "y": 0.1, "w": 0.5, "h": 0.5});
    let b = id_of(&note_ok(
        &mut app,
        "note.add",
        KITE,
        json!({"target": on("kite_b.png"), "region": rect, "text": "On the second file"}),
    ));
    let c = add(&mut app, KITE, on("kite_c.png"), "On a file left out");

    let topic = asset_topic(&s, KITE);
    let mut listener = session(&s.env, Some(&s.ws));
    subscribe_live(&mut listener, &[&topic, PROJECT_TOPIC]);
    let sealed = signoff(&mut s.pipe, KITE, &run, &["kite_a.png", "kite_b.png"]);
    assert_eq!(sealed["version"], "1.0.0", "{sealed}");

    // The chosen files' notes move to the version: `{version}` on its display file (the first
    // selected), `{version, file}` on the other.
    let display = note(&mut s.pipe, KITE, &a);
    assert_eq!(display["target"], v1(), "{display}");
    assert_eq!(display["counted"], true, "{display}");
    let other = note(&mut s.pipe, KITE, &b);
    assert_eq!(
        other["target"],
        json!({"version": "1.0.0", "file": "kite_b.png"}),
        "{other}"
    );
    assert_eq!(other["region"], rect, "{other}");
    assert_eq!(other["counted"], true, "{other}");
    // The note on the file left out stays with its run, which is closed: it no longer counts.
    let left_out = note(&mut s.pipe, KITE, &c);
    assert_eq!(left_out["target"], on("kite_c.png"), "{left_out}");
    assert_eq!(left_out["counted"], false, "{left_out}");
    assert_eq!(left_out["state"], "open", "{left_out}");

    let manifest = s.manifest(KITE);
    let stored = stored_notes(&manifest);
    let target_of = |id: &str| {
        stored
            .iter()
            .find(|n| n["id"] == id)
            .map(|n| n["target"].clone())
            .unwrap_or_else(|| panic!("the manifest has no note {id}: {manifest}"))
    };
    assert_eq!(target_of(&a), v1());
    assert_eq!(
        target_of(&b),
        json!({"version": "1.0.0", "file": "kite_b.png"})
    );
    assert_eq!(target_of(&c), on("kite_c.png"));

    // One `notes_changed` on each topic, with no id.
    let expected = json!({"kind": "notes_changed", "change": "updated", "open_notes": 2});
    let (on_asset, on_project) = notes_changed(&mut listener, &topic);
    assert_eq!(on_asset, expected);
    let mut with_asset = expected.clone();
    with_asset["asset_id"] = json!(KITE);
    assert_eq!(on_project, with_asset);
}

#[test] // spec: CORE-180
fn the_snapshot_holds_no_notes() {
    let mut s = Served::start();
    let mut app = yours(&s);
    let run = run_id_of(&import(
        &mut s.pipe,
        &s.env,
        KITE,
        &[("kite.png", b"kite one")],
    ));
    let id = add(
        &mut app,
        KITE,
        json!({"run_id": run, "file": "kite.png"}),
        "Before the seal",
    );
    signoff(&mut s.pipe, KITE, &run, &["kite.png"]);

    // The live manifest holds the note, now on the version.
    let manifest = s.manifest(KITE);
    let stored = stored_notes(&manifest);
    assert!(
        stored
            .iter()
            .any(|n| n["id"] == id.as_str() && n["target"] == v1()),
        "{manifest}"
    );
    // The sealed snapshot holds no region notes and no `notes_seq`.
    let path = s.asset_dir(KITE).join(r"v1.0.0\manifest.snapshot.json");
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let snapshot: Value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|e| panic!("{} is not JSON: {e}", path.display()));
    assert!(!snapshot["notes"].is_array(), "{snapshot}");
    assert!(snapshot.get("notes_seq").is_none(), "{snapshot}");
}

#[test] // spec: CORE-180
fn a_removed_notes_id_never_returns() {
    // An older manifest: one note numbered 10 and a `notes_seq` of 3.
    let s = Served::start_with(
        |_, ws| {
            add_manifest_fields(
                ws,
                CRANE,
                &format!(r#""notes": [{}], "notes_seq": 3"#, written_note(10)),
            );
        },
        &[],
    );
    let mut app = yours(&s);

    // One more than the larger of `notes_seq` and the highest stored id.
    let first = add(&mut app, CRANE, v1(), "First");
    assert_eq!(first, "n_0000000b");
    assert_eq!(s.manifest(CRANE)["notes_seq"], 11);
    note_ok(&mut app, "note.remove", CRANE, json!({ "id": first }));
    let second = add(&mut app, CRANE, v1(), "Second");
    assert_eq!(second, "n_0000000c", "a removed note's id never returns");

    // Removing every note doesn't bring an old id back either.
    for id in ["n_0000000a", "n_0000000c"] {
        note_ok(&mut app, "note.remove", CRANE, json!({ "id": id }));
    }
    assert!(notes(&mut app, CRANE).is_empty());
    let third = add(&mut app, CRANE, v1(), "Third");
    assert_eq!(third, "n_0000000d");
    assert_eq!(s.manifest(CRANE)["notes_seq"], 13);
}

#[test] // spec: CORE-180
fn the_notes_filter_and_facet() {
    let mut s = Served::start();
    let mut app = yours(&s);
    // The crane: a counted open note.
    add(&mut app, CRANE, v1(), "Open");
    // The kite: a counted note, resolved.
    let run = run_id_of(&import(
        &mut s.pipe,
        &s.env,
        KITE,
        &[("kite.png", b"kite one")],
    ));
    let resolved = add(
        &mut app,
        KITE,
        json!({"run_id": run, "file": "kite.png"}),
        "Resolved",
    );
    note_ok(
        &mut app,
        "note.update",
        KITE,
        json!({"id": resolved, "state": "resolved"}),
    );
    // The moth: an open note on a file its sign-off left out, so it no longer counts.
    let run = run_id_of(&import(
        &mut s.pipe,
        &s.env,
        MOTH,
        &[("moth_a.png", b"moth a"), ("moth_b.png", b"moth b")],
    ));
    add(
        &mut app,
        MOTH,
        json!({"run_id": run, "file": "moth_b.png"}),
        "Left out",
    );
    signoff(&mut s.pipe, MOTH, &run, &["moth_a.png"]);
    // The lamp: no region notes (its older free-text `notes` isn't a list).

    let open = query(&mut s.pipe, json!({"notes": "open"}));
    assert_eq!(ids_of(&open), [CRANE], "{open}");
    let any = query(&mut s.pipe, json!({"notes": "any"}));
    assert_eq!(ids_of(&any), [CRANE, KITE], "{any}");
    let none = query(&mut s.pipe, json!({"notes": "none"}));
    assert_eq!(ids_of(&none), [MOTH, LAMP], "{none}");
    assert_eq!(none["total"], 2, "{none}");

    // The facet counts assets with a counted open note, over every filter but `notes`.
    let all = query(&mut s.pipe, json!({"facets": true}));
    assert_eq!(
        all["facets"]["notes"],
        json!([{"value": "open", "count": 1}]),
        "{all}"
    );
    let filtered = query(&mut s.pipe, json!({"notes": "none", "facets": true}));
    assert_eq!(ids_of(&filtered), [MOTH, LAMP], "{filtered}");
    assert_eq!(
        filtered["facets"]["notes"],
        json!([{"value": "open", "count": 1}]),
        "{filtered}"
    );
    // No zero count is listed.
    let props = query(&mut s.pipe, json!({"type": "prop_2d", "facets": true}));
    assert_eq!(ids_of(&props), [LAMP], "{props}");
    assert_eq!(props["facets"]["notes"], json!([]), "{props}");
}

#[test] // spec: CORE-180
fn open_notes_is_on_the_summary() {
    let mut s = Served::start();
    let mut app = yours(&s);
    // The crane: three notes, one of them resolved.
    add(&mut app, CRANE, v1(), "One");
    add(
        &mut app,
        CRANE,
        json!({"run_id": CRANE_OPEN_RUN, "file": "crane_c.png"}),
        "Two",
    );
    let three = add(&mut app, CRANE, v1(), "Three");
    note_ok(
        &mut app,
        "note.update",
        CRANE,
        json!({"id": three, "state": "resolved"}),
    );
    // The kite: a note on each of two takes.
    let run = run_id_of(&import(
        &mut s.pipe,
        &s.env,
        KITE,
        &[("kite_a.png", b"kite a"), ("kite_b.png", b"kite b")],
    ));
    for name in ["kite_a.png", "kite_b.png"] {
        add(&mut app, KITE, json!({"run_id": run, "file": name}), name);
    }

    let page = query(&mut s.pipe, json!({}));
    assert_eq!(summary_of(&page, CRANE)["open_notes"], 2, "{page}");
    assert_eq!(summary_of(&page, KITE)["open_notes"], 2, "{page}");
    assert_eq!(summary_of(&page, LAMP)["open_notes"], 0, "{page}");

    // Signed off with one take: the other take's note no longer counts.
    signoff(&mut s.pipe, KITE, &run, &["kite_a.png"]);
    let page = query(&mut s.pipe, json!({}));
    assert_eq!(summary_of(&page, KITE)["open_notes"], 1, "{page}");
}
