//! One prompt of the fake: what it knows about it, and how `/queue`, `/history` and
//! `/api/jobs` show it.

use serde_json::{Map, Value, json};

use super::FakeFailure;
use super::graph::save_nodes;
use super::state::{State, now_ms};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Pending,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl Phase {
    /// The `/api/jobs` status.
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Phase::Pending => "pending",
            Phase::Running => "in_progress",
            Phase::Completed => "completed",
            Phase::Failed => "failed",
            Phase::Cancelled => "cancelled",
        }
    }
}

pub(super) struct Prompt {
    pub(super) id: String,
    pub(super) number: u64,
    pub(super) graph: Value,
    extra_data: Value,
    pub(super) client_id: Option<String>,
    pub(super) phase: Phase,
    /// The executor has sent its `execution_start`.
    pub(super) started: bool,
    pub(super) held: bool,
    pub(super) outside: bool,
    pub(super) cancel: bool,
    /// Held once it has saved that many outputs
    /// ([`FakeComfy::hold_next_after`](super::FakeComfy::hold_next_after)).
    pub(super) hold_after: Option<u32>,
    /// Fails once it has saved that many outputs
    /// ([`FakeComfy::fail_next_after`](super::FakeComfy::fail_next_after)).
    pub(super) fail: Option<(u32, FakeFailure)>,
    /// Node id → `{images: [{filename, subfolder, type}]}`.
    pub(super) outputs: Map<String, Value>,
    /// `[event, data]` pairs, as `/history` reports them: the `execution_*` events only.
    pub(super) messages: Vec<Value>,
    /// Node id -> its `progress_state` entry, for the nodes that are no longer pending.
    pub(super) node_states: Map<String, Value>,
    create_time: u64,
    pub(super) start_time: Option<u64>,
    pub(super) end_time: Option<u64>,
    pub(super) error: Option<Value>,
}

impl Prompt {
    pub(super) fn new(
        st: &mut State,
        id: String,
        graph: Value,
        client_id: Option<String>,
        extra_data: Value,
    ) -> Prompt {
        let number = st.next_number;
        st.next_number += 1;
        let create_time = now_ms();
        let mut extra = match extra_data {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        extra.insert("client_id".into(), json!(client_id));
        extra.insert("create_time".into(), json!(create_time));
        Prompt {
            id,
            number,
            graph,
            extra_data: Value::Object(extra),
            client_id,
            phase: Phase::Pending,
            started: false,
            held: false,
            outside: false,
            cancel: false,
            hold_after: None,
            fail: None,
            outputs: Map::new(),
            messages: Vec::new(),
            node_states: Map::new(),
            create_time,
            start_time: None,
            end_time: None,
            error: None,
        }
    }

    pub(super) fn finished(&self) -> bool {
        matches!(
            self.phase,
            Phase::Completed | Phase::Failed | Phase::Cancelled
        )
    }

    /// `[number, prompt_id, prompt, extra_data, outputs_to_execute]`, as `/queue` and
    /// `/history` hold it.
    pub(super) fn queue_entry(&self) -> Value {
        let outputs: Vec<String> = save_nodes(&self.graph)
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        json!([self.number, self.id, self.graph, self.extra_data, outputs])
    }

    fn outputs_count(&self) -> usize {
        self.outputs
            .values()
            .map(|o| o["images"].as_array().map_or(0, Vec::len))
            .sum()
    }

    /// The first saved image with its node id and media type, as ComfyUI 0.42.1's job items
    /// show it (`null`, so pruned, without one).
    fn preview_output(&self) -> Value {
        self.outputs
            .iter()
            .find_map(|(node, o)| {
                let mut image = o["images"].as_array()?.first()?.clone();
                image["nodeId"] = json!(node);
                image["mediaType"] = json!("images");
                Some(image)
            })
            .unwrap_or(Value::Null)
    }

    pub(super) fn job(&self, detail: bool) -> Value {
        let mut job = json!({
            "id": self.id,
            "status": self.phase.as_str(),
            "priority": self.number,
            "create_time": self.create_time,
            "execution_start_time": self.start_time,
            "execution_end_time": self.end_time,
            "outputs_count": self.outputs_count(),
            "previewable_outputs_count": self.outputs_count(),
            "preview_output": self.preview_output(),
            "workflow_id": Value::Null,
        });
        if let Some(error) = &self.error {
            job["execution_error"] = error.clone();
        }
        // As ComfyUI 0.41.0: only a finished job's detail has these (a pending or running
        // prompt's graph is in `/queue` only).
        if detail && self.finished() {
            job["workflow"] = json!({"prompt": self.graph, "extra_data": self.extra_data});
            job["outputs"] = Value::Object(self.outputs.clone());
            job["execution_status"] = self.status();
            job["execution_meta"] = self.meta();
        }
        // ComfyUI prunes fields that are `None`.
        if let Value::Object(fields) = &mut job {
            fields.retain(|_, v| !v.is_null());
        }
        job
    }

    /// The history `status`: `{status_str, completed, messages}`.
    fn status(&self) -> Value {
        json!({
            "status_str": if self.phase == Phase::Completed { "success" } else { "error" },
            "completed": self.phase == Phase::Completed,
            "messages": self.messages,
        })
    }

    pub(super) fn history(&self) -> Value {
        json!({
            "prompt": self.queue_entry(),
            "outputs": self.outputs,
            "status": self.status(),
            "meta": self.meta(),
        })
    }

    /// The history `meta`, and `execution_meta` of a job's detail: one entry per output node.
    fn meta(&self) -> Value {
        let meta: Map<String, Value> = self
            .outputs
            .keys()
            .map(|node| {
                let entry = json!({"node_id": node, "display_node": node,
                                   "parent_node": null, "real_node_id": node});
                (node.clone(), entry)
            })
            .collect();
        Value::Object(meta)
    }
}
