//! What the fake knows while it serves: its prompts, its clients and what a test has set, with
//! the events it sends and the end of a prompt.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use super::prompt::{Phase, Prompt};
use super::{FakeFailure, FakeRequest, PromptHook, Stall};

pub(super) struct Client {
    pub(super) serial: u64,
    pub(super) client_id: String,
    pub(super) tx: mpsc::UnboundedSender<Message>,
    pub(super) preview_metadata: Arc<AtomicBool>,
}

/// An output of [`FakeComfy::report_extra_output_in`](super::FakeComfy::report_extra_output_in).
pub(super) struct ExtraOutput {
    pub(super) subfolder: String,
    pub(super) filename: String,
    /// The fake writes the file first.
    pub(super) write: bool,
}

#[derive(Default)]
pub(super) struct State {
    /// Every prompt this run of the fake knows, in the order accepted.
    pub(super) prompts: Vec<Prompt>,
    /// Pending prompts after the running one, in order.
    pub(super) queue: Vec<String>,
    /// Never `None` while `queue` holds anything.
    pub(super) running: Option<String>,
    pub(super) hold: bool,
    /// Step-reporting nodes send no `progress`, only `progress_state`
    /// ([`FakeComfy::only_progress_state`](super::FakeComfy::only_progress_state)).
    pub(super) only_progress_state: bool,
    /// The node ids served from the cache
    /// ([`FakeComfy::cached_nodes`](super::FakeComfy::cached_nodes)).
    pub(super) cached: Vec<String>,
    /// [`FakeComfy::run_branches_in`](super::FakeComfy::run_branches_in).
    pub(super) branch_order: Vec<String>,
    /// What each save node has reported, by its `filename_prefix` and picture.
    pub(super) saved: HashMap<(String, Vec<u8>), Value>,
    /// The prompt [`FakeComfy::start_after_queue_read`](super::FakeComfy::start_after_queue_read)
    /// starts after the next `GET /queue`.
    pub(super) start_after_read: Option<String>,
    /// With the number of outputs each lets the prompt save first.
    pub(super) fail_next: VecDeque<(u32, FakeFailure)>,
    pub(super) hold_next: VecDeque<u32>,
    pub(super) on_prompt: Option<PromptHook>,
    pub(super) extra_outputs: Vec<ExtraOutput>,
    pub(super) refuse_http: bool,
    pub(super) hold_uploads: bool,
    pub(super) hang_http: bool,
    /// Part of the paths that are left unanswered.
    pub(super) hang_at: Option<String>,
    pub(super) refuse_ws: bool,
    pub(super) hold_cancels: bool,
    pub(super) hold_history: bool,
    pub(super) stall_after_delete: Option<Stall>,
    pub(super) drop_after_accept: bool,
    pub(super) restart_after: Option<u32>,
    pub(super) outputs_since_armed: u32,
    /// Bumped by each restart; a run started before it stops.
    pub(super) generation: u64,
    pub(super) requests: Vec<FakeRequest>,
    pub(super) object_info: Value,
    /// `system.argv` (`None`: `["main.py"]`).
    pub(super) argv: Option<Vec<String>>,
    /// `GET /api/features`'s status and body (`None`: the default,
    /// [`FakeComfy::set_features`](super::FakeComfy::set_features)).
    pub(super) features: Option<(u16, String)>,
    /// [`FakeComfy::add_to_job_details`](super::FakeComfy::add_to_job_details).
    pub(super) job_extra: Map<String, Value>,
    pub(super) clients: Vec<Client>,
    pub(super) next_number: u64,
    pub(super) next_id: u64,
    pub(super) next_serial: u64,
}

impl State {
    /// Whether a request for `path` is left unanswered.
    pub(super) fn hangs(&self, path: &str) -> bool {
        let at = self.hang_at.as_ref();
        self.hang_http || at.is_some_and(|part| path.contains(part))
    }

    pub(super) fn prompt_mut(&mut self, id: &str) -> Option<&mut Prompt> {
        self.prompts.iter_mut().find(|p| p.id == id)
    }

    pub(super) fn prompt(&self, id: &str) -> Option<&Prompt> {
        self.prompts.iter().find(|p| p.id == id)
    }

    /// The finished prompt `id`, once `/history` has it.
    pub(super) fn in_history(&self, id: &str) -> Option<&Prompt> {
        self.prompt(id)
            .filter(|p| p.finished() && !self.hold_history)
    }

    /// A canonical lowercase UUID no prompt of this fake has.
    pub(super) fn mint_id(&mut self) -> String {
        self.next_id += 1;
        format!("00000000-0000-4000-8000-{:012x}", self.next_id)
    }

    /// Sends `{type, data}` to the clients with `client_id` `to`, or to every client.
    fn send(&self, to: Option<&str>, kind: &str, data: Value) {
        let text = json!({"type": kind, "data": data}).to_string();
        for client in &self.clients {
            if to.is_none_or(|id| id == client.client_id) {
                let _ = client.tx.send(Message::text(text.clone()));
            }
        }
    }

    pub(super) fn queue_remaining(&self) -> usize {
        self.queue.len() + usize::from(self.running.is_some())
    }

    pub(super) fn broadcast_status(&self) {
        let data = json!({"status": {"exec_info": {"queue_remaining": self.queue_remaining()}}});
        self.send(None, "status", data);
    }

    /// Sends `kind` to the prompt's client; an `execution_*` event is also kept in the
    /// prompt's history messages, as ComfyUI keeps only those.
    pub(super) fn event(&mut self, id: &str, kind: &str, data: Value) {
        let to = self.prompt(id).and_then(|p| p.client_id.clone());
        self.send(to.as_deref(), kind, data.clone());
        if kind.starts_with("execution_")
            && let Some(p) = self.prompt_mut(id)
        {
            p.messages.push(json!([kind, data]));
        }
    }

    /// Ends the running prompt `id` in `phase` and starts the next one.
    pub(super) fn finish(&mut self, id: &str, phase: Phase) {
        if let Some(p) = self.prompt_mut(id) {
            p.phase = phase;
            p.end_time = Some(now_ms());
        }
        self.event(
            id,
            "executing",
            // ComfyUI's last message of a prompt has no `display_node`.
            json!({"node": Value::Null, "prompt_id": id}),
        );
        if self.running.as_deref() == Some(id) {
            self.running = None;
            if !self.queue.is_empty() {
                let next = self.queue.remove(0);
                self.set_running(&next);
            }
        }
        self.broadcast_status();
    }

    /// Makes `id` the running prompt: `in_progress` from now on, though the executor sends its
    /// `execution_start` a moment later.
    pub(super) fn set_running(&mut self, id: &str) {
        self.running = Some(id.to_string());
        if let Some(p) = self.prompt_mut(id) {
            p.phase = Phase::Running;
        }
    }

    pub(super) fn fail(&mut self, id: &str, failure: &FakeFailure, node: (String, String)) {
        let (exception_type, message) = match failure {
            FakeFailure::Oom => (
                "torch.OutOfMemoryError",
                "Allocation on device 0 would exceed allowed memory. CUDA out of memory. Tried to allocate 2.00 GiB".to_string(),
            ),
            FakeFailure::Execution { message } => ("RuntimeError", message.clone()),
            FakeFailure::Refuse503 | FakeFailure::Reject400 { .. } | FakeFailure::AcceptLate => {
                ("RuntimeError", "refused".to_string())
            }
        };
        // ComfyUI sends the inputs of the failing node; here they are those of every node.
        let inputs = self.prompt(id).map(|p| p.graph.clone());
        let data = json!({
            "prompt_id": id, "node_id": node.0, "node_type": node.1, "executed": [],
            "exception_message": message, "exception_type": exception_type, "traceback": [],
            "current_inputs": inputs, "current_outputs": {}, "timestamp": now_ms(),
        });
        if let Some(p) = self.prompt_mut(id) {
            p.error = Some(data.clone());
        }
        self.event(id, "execution_error", data);
        self.finish(id, Phase::Failed);
    }

    pub(super) fn interrupt(&mut self, id: &str, node: (String, String)) {
        let data = json!({"prompt_id": id, "node_id": node.0, "node_type": node.1,
                          "executed": [], "timestamp": now_ms()});
        self.event(id, "execution_interrupted", data);
        self.finish(id, Phase::Cancelled);
    }

    pub(super) fn restart_now(&mut self) {
        self.generation += 1;
        self.prompts.clear();
        self.queue.clear();
        self.running = None;
        self.saved.clear();
        // Dropping the senders ends every websocket connection.
        self.clients.clear();
        self.restart_after = None;
        self.outputs_since_armed = 0;
    }
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
