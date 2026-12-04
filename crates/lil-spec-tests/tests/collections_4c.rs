//! Plan 4c's replaced list: a `collection.save` that changes an entry's `refs` or `rule` puts the
//! old entry in the trash first (reason `collection.save`) and returns `replaced_entry_id`, and a
//! `trash.restore` of that entry swaps the two lists, the quick collection included; `add`,
//! `remove`, a rename and a save that changes nothing make no trash entry (spec CORE-155;
//! Appendix J "`collection.save`", Appendix H "Organising tools", "`registry/collections.yaml`").
//! Driven through the collection and trash tools from a `cli` connection and the `workspace`
//! topic's `collection` events (QA-018).

mod p4b;
mod support;

use lil_testkit::RawPipe;
use p4b::*;
use serde_json::{Value, json};
use support::*;

/// The quick collection's id: the nil UUID.
const QUICK: &str = "00000000-0000-0000-0000-000000000000";
const CRANE_REF: &str = "sketchbook/chr_paper_crane";
const LAMP_REF: &str = "sketchbook/prop_signal_lamp";

/// The `collections.list` entry with `id`.
fn listed(c: &mut impl Caller, id: &str) -> Value {
    let list = ok(c, "collections.list", json!({}), None);
    list["collections"]
        .as_array()
        .and_then(|all| all.iter().find(|e| e["id"] == id))
        .cloned()
        .unwrap_or_else(|| panic!("collections.list has no {id}: {list}"))
}

/// The refs of an entry, without their states.
fn refs_of(entry: &Value) -> Vec<String> {
    entry["refs"]
        .as_array()
        .unwrap_or_else(|| panic!("no refs: {entry}"))
        .iter()
        .map(|r| {
            r["ref"]
                .as_str()
                .unwrap_or_else(|| panic!("a ref without a name: {entry}"))
                .to_string()
        })
        .collect()
}

/// The `id` of a `collection.save` result.
fn id_of(saved: &Value) -> String {
    saved["collection"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("no collection.id: {saved}"))
        .to_string()
}

/// The `replaced_entry_id` of a `collection.save` result or a `collection` event.
fn replaced_of(v: &Value) -> String {
    v["replaced_entry_id"]
        .as_str()
        .unwrap_or_else(|| panic!("no replaced_entry_id: {v}"))
        .to_string()
}

/// Asserts that a `collection.save` result or a `collection` event names no replaced entry.
fn assert_nothing_replaced(v: &Value) {
    assert!(
        v.get("replaced_entry_id").is_none_or(Value::is_null),
        "nothing was replaced: {v}"
    );
}

/// `trash.list`'s entries.
fn trash_entries(c: &mut impl Caller) -> Vec<Value> {
    let list = ok(c, "trash.list", json!({}), None);
    list["entries"]
        .as_array()
        .unwrap_or_else(|| panic!("no entries: {list}"))
        .clone()
}

/// Asserts that the trash holds `entry_id`, a list replaced by a save: reason `collection.save`,
/// from `registry/collections.yaml`, as for a deleted entry.
fn assert_replaced_list_in_trash(c: &mut impl Caller, entry_id: &str) {
    let entries = trash_entries(c);
    let entry = entries
        .iter()
        .find(|e| e["entry_id"] == entry_id)
        .unwrap_or_else(|| panic!("trash.list has no {entry_id}: {entries:?}"));
    assert_eq!(entry["reason"], "collection.save", "{entry}");
    assert_eq!(
        entry["original_path"], "registry/collections.yaml",
        "{entry}"
    );
}

/// A new `cli` session following the `workspace` topic, live.
fn listen(s: &Served) -> RawPipe {
    let mut listener = session(&s.env, Some(&s.ws));
    subscribe_live(&mut listener, &["workspace"]);
    listener
}

/// `collection.save` with `args`, checked to succeed.
fn save(s: &mut Served, args: Value) -> Value {
    write_ok(&mut s.pipe, "collection.save", args)
}

/// `trash.restore` of `entry_id`, checked to succeed: the `{path, warnings?}` answer and the
/// `collection` event it publishes on `workspace`.
fn restore(s: &mut Served, entry_id: &str) -> (Value, Value) {
    let mut listener = listen(s);
    let restored = write_ok(
        &mut s.pipe,
        "trash.restore",
        json!({ "entry_id": entry_id }),
    );
    assert!(restored["path"].is_string(), "{restored}");
    let event = wait_for_kind(&mut listener, "workspace", "collection");
    (restored, event)
}

#[test] // spec: CORE-155
fn a_replaced_list_goes_to_the_trash_first() {
    let mut s = Served::start();
    let coll = id_of(&save(
        &mut s,
        json!({"name": "Cranes", "refs": [CRANE_REF]}),
    ));
    assert!(
        trash_entries(&mut s.pipe)
            .iter()
            .all(|e| e["reason"] != "collection.save"),
        "a new entry replaces nothing"
    );

    let mut listener = listen(&s);
    let saved = save(&mut s, json!({"id": coll, "refs": [LAMP_REF]}));
    assert_eq!(id_of(&saved), coll, "{saved}");
    let entry_id = replaced_of(&saved);
    assert_replaced_list_in_trash(&mut s.pipe, &entry_id);

    // The event names the same trash entry.
    let event = wait_for_kind(&mut listener, "workspace", "collection");
    assert_eq!(event["id"], coll.as_str(), "{event}");
    assert_eq!(replaced_of(&event), entry_id, "{event}");

    // The entry now holds the new list, under the same id and name.
    let entry = listed(&mut s.pipe, &coll);
    assert_eq!(entry["name"], "Cranes", "{entry}");
    assert_eq!(refs_of(&entry), [LAMP_REF], "{entry}");
}

#[test] // spec: CORE-155
fn restoring_it_swaps_the_lists() {
    let mut s = Served::start();
    let coll = id_of(&save(
        &mut s,
        json!({"name": "Cranes", "refs": [CRANE_REF]}),
    ));
    let first = replaced_of(&save(&mut s, json!({"id": coll, "refs": [LAMP_REF]})));

    // The restore puts the old list back under the same id, and the list it pushes out goes to
    // the trash the same way.
    let (_, event) = restore(&mut s, &first);
    assert_eq!(event["id"], coll.as_str(), "{event}");
    let second = replaced_of(&event);
    assert_replaced_list_in_trash(&mut s.pipe, &second);
    let entry = listed(&mut s.pipe, &coll);
    assert_eq!(entry["name"], "Cranes", "{entry}");
    assert_eq!(refs_of(&entry), [CRANE_REF], "{entry}");

    // A second restore swaps again.
    let (_, event) = restore(&mut s, &second);
    assert_eq!(event["id"], coll.as_str(), "{event}");
    let third = replaced_of(&event);
    assert_replaced_list_in_trash(&mut s.pipe, &third);
    assert_eq!(refs_of(&listed(&mut s.pipe, &coll)), [LAMP_REF]);

    // And the list the second restore pushed out is the first one again.
    write_ok(&mut s.pipe, "trash.restore", json!({ "entry_id": third }));
    assert_eq!(refs_of(&listed(&mut s.pipe, &coll)), [CRANE_REF]);
}

#[test] // spec: CORE-155
fn add_remove_and_rename_make_no_trash_entry() {
    let mut s = Served::start();
    let before = trash_entries(&mut s.pipe).len();
    let coll = id_of(&save(
        &mut s,
        json!({"name": "Cranes", "refs": [CRANE_REF]}),
    ));
    let search = id_of(&save(
        &mut s,
        json!({"name": "Props", "rule": {"type": "prop_2d"}}),
    ));

    for args in [
        json!({"id": coll, "add": [LAMP_REF]}),
        json!({"id": coll, "remove": [CRANE_REF]}),
        json!({"id": coll, "name": "Lamps"}),
        // A save that changes nothing.
        json!({"id": coll, "refs": [LAMP_REF]}),
        json!({"id": search, "name": "Flat props"}),
        json!({"id": search, "rule": {"type": "prop_2d"}}),
    ] {
        let saved = save(&mut s, args.clone());
        assert_nothing_replaced(&saved);
        let entries = trash_entries(&mut s.pipe);
        assert_eq!(entries.len(), before, "{args}: {entries:?}");
    }
    let entry = listed(&mut s.pipe, &coll);
    assert_eq!(entry["name"], "Lamps", "{entry}");
    assert_eq!(refs_of(&entry), [LAMP_REF], "{entry}");
    let entry = listed(&mut s.pipe, &search);
    assert_eq!(entry["name"], "Flat props", "{entry}");
    assert_eq!(entry["rule"], json!({"type": "prop_2d"}), "{entry}");
}

#[test] // spec: CORE-155
fn the_quick_collection_swaps_too() {
    let mut s = Served::start();
    let added = save(&mut s, json!({"id": QUICK, "add": [CRANE_REF]}));
    assert_nothing_replaced(&added);

    let saved = save(&mut s, json!({"id": QUICK, "refs": [LAMP_REF]}));
    assert_eq!(id_of(&saved), QUICK, "{saved}");
    let first = replaced_of(&saved);
    assert_replaced_list_in_trash(&mut s.pipe, &first);
    let quick = listed(&mut s.pipe, QUICK);
    assert_eq!(refs_of(&quick), [LAMP_REF], "{quick}");
    assert_eq!(quick["builtin"], "quick", "{quick}");

    let (_, event) = restore(&mut s, &first);
    assert_eq!(event["id"], QUICK, "{event}");
    let second = replaced_of(&event);
    assert_replaced_list_in_trash(&mut s.pipe, &second);
    let quick = listed(&mut s.pipe, QUICK);
    assert_eq!(refs_of(&quick), [CRANE_REF], "{quick}");
    assert_eq!(quick["name"], "Quick collection", "{quick}");
    assert_eq!(quick["builtin"], "quick", "{quick}");
}

#[test] // spec: CORE-155
fn a_replaced_rule_goes_to_the_trash() {
    let mut s = Served::start();
    let search = id_of(&save(
        &mut s,
        json!({"name": "Props", "rule": {"type": "prop_2d"}}),
    ));

    let mut listener = listen(&s);
    let saved = save(&mut s, json!({"id": search, "rule": {"type": "image"}}));
    let entry_id = replaced_of(&saved);
    assert_replaced_list_in_trash(&mut s.pipe, &entry_id);
    let event = wait_for_kind(&mut listener, "workspace", "collection");
    assert_eq!(event["id"], search.as_str(), "{event}");
    assert_eq!(replaced_of(&event), entry_id, "{event}");
    let entry = listed(&mut s.pipe, &search);
    assert_eq!(entry["rule"], json!({"type": "image"}), "{entry}");
    assert_eq!(
        ids_of(&query(&mut s.pipe, json!({ "collection": search }))),
        [CRANE]
    );

    // Restored, the old rule is back under the same id and the new one is in the trash.
    let (_, event) = restore(&mut s, &entry_id);
    assert_replaced_list_in_trash(&mut s.pipe, &replaced_of(&event));
    let entry = listed(&mut s.pipe, &search);
    assert_eq!(entry["name"], "Props", "{entry}");
    assert_eq!(entry["rule"], json!({"type": "prop_2d"}), "{entry}");
    assert_eq!(
        ids_of(&query(&mut s.pipe, json!({ "collection": search }))),
        [LAMP]
    );
}
