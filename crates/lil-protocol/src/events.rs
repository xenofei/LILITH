//! Event subscriptions and notifications (ARCH-032).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// History kept per topic, by monotonic time.
pub const HISTORY_SECS: u64 = 600;
/// Events queued per client before it gets `resync_required`.
pub const CLIENT_QUEUE: usize = 1024;
/// Bytes of event lines queued per client before it gets `resync_required`, beside
/// [`CLIENT_QUEUE`]'s count: a queue is bounded in bytes too (ARCH-025, ARCH-032).
pub const CLIENT_QUEUE_BYTES: usize = 32 * 1024 * 1024;
/// History kept per topic, by count (ARCH-032 clarification): the newest events, at most.
pub const HISTORY_MAX_EVENTS: usize = 1024;

/// `lil/subscribe` params. A topic missing from `since_seq` means live events only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubscribeParams {
    pub topics: Vec<String>,
    #[serde(default)]
    pub since_seq: BTreeMap<String, u64>,
}

/// `lil/subscribe` result: each topic with its current sequence number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SubscribeResult {
    pub topics: Vec<TopicState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TopicState {
    pub topic: String,
    pub seq: u64,
}

/// `lil/unsubscribe` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UnsubscribeParams {
    pub topics: Vec<String>,
}

/// `lil/unsubscribe` result: the topics removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UnsubscribeResult {
    pub topics: Vec<String>,
}

/// `lil/event` notification params (core → client). From protocol 1.5 an event may carry `v`
/// and `span` (QA-107; Appendix M "Protocol 1.5"); an older client ignores them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EventParams {
    pub topic: String,
    pub seq: u64,
    pub kind: EventKind,
    pub data: serde_json::Value,
    /// The event registry's version the event was written under (`REGISTRY_VERSION`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v: Option<u32>,
    /// The span the event was published in, when it was published in one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<SpanFields>,
}

/// An event's span fields, in OpenTelemetry's words (QA-107, PDF-R5; Appendix M "Spans"):
/// its id (16 lowercase hex digits), its parent's id, the spans that caused it without
/// containing it, its kind and its status when the event was published.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SpanFields {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    pub kind: SpanKind,
    pub status: SpanStatus,
}

/// A span's kind (OpenTelemetry's five).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpanKind {
    Internal,
    Server,
    Client,
    Producer,
    Consumer,
}

impl SpanKind {
    /// The wire word: `internal`, `server`, `client`, `producer` or `consumer`.
    pub fn as_str(self) -> &'static str {
        match self {
            SpanKind::Internal => "internal",
            SpanKind::Server => "server",
            SpanKind::Client => "client",
            SpanKind::Producer => "producer",
            SpanKind::Consumer => "consumer",
        }
    }
}

/// A span's status (OpenTelemetry's three): `unset` until it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpanStatus {
    Unset,
    Ok,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Event,
    Snapshot,
    ResyncRequired,
}

/// The topic `lil/subscribe` and `lil/unsubscribe` take for every topic: each event the
/// diagnostics store keeps, so all but APP-134's leave-outs
/// ([`crate::events_registry::left_out_of_event_log`]). No event is published on it, and it takes
/// no cursor (since [`crate::ALL_TOPICS_SINCE`], Appendix M).
pub const ALL_TOPICS: &str = "*";

/// A topic `lil/subscribe` and `lil/unsubscribe` take: a valid name or [`ALL_TOPICS`].
pub fn is_subscribable_topic(t: &str) -> bool {
    t == ALL_TOPICS || is_valid_topic(t)
}

/// `^[a-z][a-z0-9_]*(:.+)?$`, where `.` is any character but a newline.
pub fn is_valid_topic(t: &str) -> bool {
    let (name, suffix) = match t.split_once(':') {
        Some((name, suffix)) => (name, Some(suffix)),
        None => (t, None),
    };
    let mut bytes = name.bytes();
    let head_ok = bytes.next().is_some_and(|b| b.is_ascii_lowercase());
    let name_ok =
        head_ok && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    let suffix_ok = suffix.is_none_or(|s| !s.is_empty() && !s.contains('\n'));
    name_ok && suffix_ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test] // spec: ARCH-032
    fn topic_syntax() {
        for good in [
            "a",
            "jobs",
            "test:a",
            "asset:img/1.png",
            "a_1:x:y",
            "z9:Ünïcödé space",
        ] {
            assert!(is_valid_topic(good), "{good}");
        }
        for bad in [
            "", "A", "1a", "_a", "a-b", "a:", ":a", "a b", "Jobs:x", "a:\n", "é",
        ] {
            assert!(!is_valid_topic(bad), "{bad:?}");
        }
        assert_eq!(HISTORY_SECS, 600);
        assert_eq!(CLIENT_QUEUE, 1024);
        assert_eq!(HISTORY_MAX_EVENTS, 1024);

        // Wire shapes of the event messages.
        let ev = EventParams {
            topic: "test:a".into(),
            seq: 3,
            kind: EventKind::ResyncRequired,
            data: json!(null),
            v: None,
            span: None,
        };
        assert_eq!(
            serde_json::to_value(&ev).unwrap(),
            json!({"topic": "test:a", "seq": 3, "kind": "resync_required", "data": null})
        );
        for (k, w) in [
            (EventKind::Event, "event"),
            (EventKind::Snapshot, "snapshot"),
            (EventKind::ResyncRequired, "resync_required"),
        ] {
            assert_eq!(serde_json::to_value(k).unwrap(), json!(w));
        }
        let sub: SubscribeParams = serde_json::from_value(json!({"topics": ["jobs"]})).unwrap();
        assert!(sub.since_seq.is_empty());
        let sub: SubscribeParams =
            serde_json::from_value(json!({"topics": ["test:a"], "since_seq": {"test:a": 0}}))
                .unwrap();
        assert_eq!(sub.since_seq["test:a"], 0);
        assert!(
            serde_json::from_value::<SubscribeParams>(json!({"topics": [], "extra": 1})).is_err()
        );
        assert!(
            serde_json::from_value::<UnsubscribeParams>(json!({"topics": [], "extra": 1})).is_err()
        );
    }

    /// A 1.5 event parsed by a 1.4 client: protocol 1.4's `EventParams`, which had no `v` and
    /// no `span`, reads the new line and ignores both (QA-107; Appendix M "Protocol 1.5").
    #[test] // spec: QA-107
    fn a_1_4_client_ignores_the_new_fields() {
        /// `lil/event` params as protocol 1.4 had them.
        #[derive(Debug, PartialEq, Deserialize)]
        struct EventParams14 {
            topic: String,
            seq: u64,
            kind: EventKind,
            data: serde_json::Value,
        }
        let new = EventParams {
            topic: "jobs".into(),
            seq: 7,
            kind: EventKind::Event,
            data: json!({"kind": "job", "job": {"job_id": "j_1"}}),
            v: Some(2),
            span: Some(SpanFields {
                id: "0123456789abcdef".into(),
                parent: Some("fedcba9876543210".into()),
                links: vec!["00112233445566ff".into()],
                kind: SpanKind::Consumer,
                status: SpanStatus::Unset,
            }),
        };
        let wire = serde_json::to_value(&new).unwrap();
        assert_eq!(
            wire,
            json!({"topic": "jobs", "seq": 7, "kind": "event",
                   "data": {"kind": "job", "job": {"job_id": "j_1"}}, "v": 2,
                   "span": {"id": "0123456789abcdef", "parent": "fedcba9876543210",
                            "links": ["00112233445566ff"], "kind": "consumer",
                            "status": "unset"}})
        );
        let line = serde_json::to_string(&wire).unwrap();
        let old: EventParams14 = serde_json::from_str(&line).expect("a 1.4 client reads it");
        assert_eq!(
            old,
            EventParams14 {
                topic: new.topic.clone(),
                seq: new.seq,
                kind: new.kind,
                data: new.data.clone(),
            }
        );
        // And the other way: a 1.4 core's event, with neither field, reads as `None`s.
        let from_1_4: EventParams = serde_json::from_value(
            json!({"topic": "jobs", "seq": 7, "kind": "event", "data": null}),
        )
        .unwrap();
        assert_eq!((from_1_4.v, from_1_4.span), (None, None));
        // A span with no parent and no links leaves both out.
        let root = SpanFields {
            id: "0123456789abcdef".into(),
            parent: None,
            links: Vec::new(),
            kind: SpanKind::Server,
            status: SpanStatus::Error,
        };
        assert_eq!(
            serde_json::to_value(&root).unwrap(),
            json!({"id": "0123456789abcdef", "kind": "server", "status": "error"})
        );
        for k in [
            SpanKind::Internal,
            SpanKind::Server,
            SpanKind::Client,
            SpanKind::Producer,
            SpanKind::Consumer,
        ] {
            assert_eq!(serde_json::to_value(k).unwrap(), json!(k.as_str()));
        }
    }
}
