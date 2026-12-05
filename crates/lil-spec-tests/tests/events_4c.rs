//! Plan 4c's `asset_changed` announcement: every event the core publishes on an asset's topic is
//! followed by `workspace {kind: "asset_changed", project, asset_id, change}`, where `change` is
//! that event's `kind`, queued back to back so that a client following both topics gets the
//! asset's event first; and an asset's first manifest write publishes `{kind: "created"}` on its
//! topic before any other event of that write (spec ARCH-032, ARCH-044; Appendix J "Events").
//! Driven through the asset tools from a `cli` connection and the events of `lil/subscribe`
//! (QA-018).

mod p4b;
mod support;

use std::collections::BTreeMap;
use std::time::Instant;

use p4b::*;
use serde_json::{Value, json};
use support::*;

const KITE: &str = "prop_kite";

/// The `asset:` topic of the sketchbook asset `asset_id`.
fn asset_topic(s: &Served, asset_id: &str) -> String {
    format!("asset:lil://{}/{PROJECT}/{asset_id}", s.ws_id())
}

/// Subscribes `c` to `topics` for live events; returns each topic's current `seq`.
fn subscribe_seqs(c: &mut impl Caller, topics: &[&str]) -> BTreeMap<String, u64> {
    let response = c.call("lil/subscribe", json!({"topics": topics, "since_seq": {}}));
    assert_eq!(
        response["result"]["status"], "ok",
        "subscribe {topics:?}: {response}"
    );
    response["result"]["topics"]
        .as_array()
        .unwrap_or_else(|| panic!("no topics in the subscription: {response}"))
        .iter()
        .map(|t| {
            let topic = t["topic"].as_str().unwrap_or_default().to_string();
            let seq = t["seq"]
                .as_u64()
                .unwrap_or_else(|| panic!("no seq: {response}"));
            (topic, seq)
        })
        .collect()
}

/// Each topic's current `seq`, as a fresh `cli` session's subscription names it.
fn current_seqs(s: &Served, topics: &[&str]) -> BTreeMap<String, u64> {
    subscribe_seqs(&mut session(&s.env, Some(&s.ws)), topics)
}

/// A `cli` session following `topics` live, and the seqs they had when it subscribed.
struct Listener {
    pipe: lil_testkit::RawPipe,
    topics: Vec<String>,
    last: BTreeMap<String, u64>,
}

impl Listener {
    fn start(s: &Served, topics: &[&str]) -> Listener {
        let mut pipe = session(&s.env, Some(&s.ws));
        let last = subscribe_seqs(&mut pipe, topics);
        Listener {
            pipe,
            topics: topics.iter().map(|t| (*t).to_string()).collect(),
            last,
        }
    }

    /// Every `event` on the listened topics, in the order they arrive, up to the topics' current
    /// seqs. After those, while the newest seqs differ from the ones just reached, it reads on,
    /// so a pair published while the seqs were read is never cut in two. The whole wait is
    /// bounded by [`DEADLINE`].
    fn drain(&mut self, s: &Served) -> Vec<Value> {
        let deadline = Instant::now() + DEADLINE;
        let topics: Vec<&str> = self.topics.iter().map(String::as_str).collect();
        let mut seen = Vec::new();
        loop {
            let target = current_seqs(s, &topics);
            if target
                .iter()
                .all(|(t, seq)| self.last.get(t).copied().unwrap_or(0) >= *seq)
            {
                return seen;
            }
            while target
                .iter()
                .any(|(t, seq)| self.last.get(t).copied().unwrap_or(0) < *seq)
            {
                let left = deadline.saturating_duration_since(Instant::now());
                let event = self.pipe.next_event(left).unwrap_or_else(|| {
                    panic!("no event up to {target:?} within {DEADLINE:?}; got {seen:?}")
                });
                let Some(topic) = event["topic"].as_str() else {
                    continue;
                };
                if let (Some(last), Some(seq)) = (self.last.get_mut(topic), event["seq"].as_u64()) {
                    *last = (*last).max(seq);
                }
                if event["kind"] == "event" && self.topics.iter().any(|t| t == topic) {
                    seen.push(event);
                }
            }
        }
    }
}

/// The `asset_changed` announcement of an asset event of kind `change` on KITE.
fn announcement(change: &str) -> Value {
    json!({"kind": "asset_changed", "project": PROJECT, "asset_id": KITE, "change": change})
}

/// Whether `event` is an `asset_changed` on `workspace` about KITE.
fn announces_kite(event: &Value) -> bool {
    event["topic"] == "workspace"
        && event["data"]["kind"] == "asset_changed"
        && event["data"]["asset_id"] == KITE
}

/// Asserts that every event on `topic` in `events` (with a string `kind`) is followed by its
/// announcement on `workspace`, before the topic's next event; returns the kinds announced.
fn assert_each_announced(events: &[Value], topic: &str) -> Vec<String> {
    let mut kinds = Vec::new();
    let mut waiting: Option<String> = None;
    for event in events {
        if event["topic"] == topic {
            let Some(kind) = event["data"]["kind"].as_str() else {
                continue;
            };
            assert!(
                waiting.is_none(),
                "{waiting:?} on {topic} was not announced before the next event: {events:#?}"
            );
            waiting = Some(kind.to_string());
        } else if announces_kite(event) {
            let Some(kind) = waiting.take() else {
                panic!("an announcement with no event before it: {event}\n{events:#?}");
            };
            assert_eq!(event["data"], announcement(&kind), "{events:#?}");
            kinds.push(kind);
        }
    }
    assert!(
        waiting.is_none(),
        "{waiting:?} on {topic} was never announced: {events:#?}"
    );
    kinds
}

#[test] // spec: ARCH-032, ARCH-044
fn every_asset_event_is_followed_by_asset_changed() {
    let mut s = Served::start();
    import(&mut s.pipe, &s.env, KITE, &[("kite.png", b"kite one")]);
    let topic = asset_topic(&s, KITE);
    let mut listener = Listener::start(&s, &[&topic, "workspace"]);

    // An import (a second run), a mark, a status change and a sign-off, in that order.
    let mut steps: Vec<(&str, Vec<Value>)> = Vec::new();
    let run = run_id_of(&import(
        &mut s.pipe,
        &s.env,
        KITE,
        &[("kite_two.png", b"kite two")],
    ));
    steps.push(("import", listener.drain(&s)));
    write_ok(
        &mut s.pipe,
        "asset.mark",
        json!({"project": PROJECT, "asset_id": KITE, "rating": 3}),
    );
    steps.push(("mark", listener.drain(&s)));
    write_ok(
        &mut s.pipe,
        "asset.request_signoff",
        json!({"project": PROJECT, "asset_id": KITE}),
    );
    steps.push(("status change", listener.drain(&s)));
    signoff(&mut s.pipe, KITE, &run, &["kite_two.png"]);
    steps.push(("sign-off", listener.drain(&s)));

    // Every event on the asset's topic with a string `kind` is announced (one without isn't).
    let mut announced: Vec<Vec<String>> = Vec::new();
    for (step, events) in &steps {
        let on_asset = events
            .iter()
            .filter(|e| e["topic"] == topic.as_str() && e["data"]["kind"].is_string())
            .count();
        assert!(
            on_asset > 0,
            "the {step} published nothing on {topic}: {events:#?}"
        );
        let kinds = assert_each_announced(events, &topic);
        assert_eq!(kinds.len(), on_asset, "{step}: {events:#?}");
        announced.push(kinds);
    }
    assert!(
        announced[1].iter().any(|k| k == "mark"),
        "the mark is announced as mark: {announced:?}"
    );
    assert!(
        announced[3].iter().any(|k| k == "version_sealed"),
        "the sign-off is announced as version_sealed: {announced:?}"
    );
}

#[test] // spec: ARCH-044, ARCH-032
fn a_new_asset_is_announced_as_created() {
    let mut s = Served::start();
    let mut listener = Listener::start(&s, &["workspace"]);
    import(&mut s.pipe, &s.env, KITE, &[("kite.png", b"kite one")]);
    let announced: Vec<Value> = listener
        .drain(&s)
        .into_iter()
        .filter(announces_kite)
        .map(|e| e["data"].clone())
        .collect();

    // The asset's topic, read from its start: `created` first, then the write's other events.
    let topic = asset_topic(&s, KITE);
    let mut reader = session(&s.env, Some(&s.ws));
    let seq = subscribe_replay(&mut reader, &topic);
    let on_asset = replayed(&mut reader, &topic, seq);
    let first = on_asset
        .first()
        .unwrap_or_else(|| panic!("nothing on {topic}"));
    assert_eq!(first, &json!({"kind": "created"}), "{on_asset:#?}");

    // Each of them is announced on `workspace`, in the same order.
    let expected: Vec<Value> = on_asset
        .iter()
        .filter_map(|e| e["kind"].as_str())
        .map(announcement)
        .collect();
    assert_eq!(announced, expected, "{on_asset:#?}");
}
