//! What a test sets on the fake and asks of it while it serves.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use super::prompt::Prompt;
use super::state::ExtraOutput;
use super::{FakeComfy, FakeFailure, FakeRequest, Stall, picture};

impl FakeComfy {
    /// From now on, the nodes of each prompt whose ids are in `nodes` are served from the
    /// cache, as ComfyUI does for a node whose inputs didn't change: the run's
    /// `execution_cached` names them, and they send no `executing`, `progress` or
    /// `progress_state` and write no output. A cached Save node that has saved the same picture
    /// under the same `filename_prefix` since the fake started names that file again (`executed`,
    /// `/history`), as a second attempt of one job gets it. A Save node left out runs again and
    /// writes its output, as ComfyUI's does with the suite's own `filename_prefix`, part of its
    /// cache key. An empty list ends it.
    pub fn cached_nodes(&self, nodes: &[&str]) {
        self.shared.lock().cached = nodes.iter().map(|n| (*n).to_string()).collect();
    }

    /// The next `GET /queue` (not `/api/queue`) that lists `prompt_id` first in the pending
    /// queue answers so, and then, before its
    /// answer is sent, the running prompt is let finish and `prompt_id` starts (it must be the
    /// next in the queue): the moment between a client's look at `/queue` and what it does
    /// next, in which ComfyUI starts the prompt.
    pub fn start_after_queue_read(&self, prompt_id: &str) {
        self.shared.lock().start_after_read = Some(prompt_id.to_string());
    }

    /// Step-reporting nodes send only `progress_state` and no `progress`, as a ComfyUI that has
    /// dropped the older event would.
    pub fn only_progress_state(&self, on: bool) {
        self.shared.lock().only_progress_state = on;
    }

    /// While on, every prompt the suite submits stays running (after the events of its first
    /// branch's nodes that save nothing, before any output) until [`FakeComfy::release`]. Turning
    /// it off releases them all.
    pub fn hold_prompts(&self, on: bool) {
        let mut st = self.shared.lock();
        st.hold = on;
        for p in st
            .prompts
            .iter_mut()
            .filter(|p| !p.outside && !p.finished())
        {
            p.held = on;
        }
        drop(st);
        self.shared.wake.notify_one();
    }

    /// From now on, each prompt runs the branches of the save nodes `saves` first, in this order,
    /// and then its other branches as they stand in the graph. Ids that a prompt doesn't have are
    /// ignored; an empty list ends it.
    pub fn run_branches_in(&self, saves: &[&str]) {
        self.shared.lock().branch_order = saves.iter().map(|n| (*n).to_string()).collect();
    }

    /// The next prompt the suite submits stays running once it has saved `outputs` outputs, until
    /// [`FakeComfy::release`] or a cancel: a cancel then finds exactly those outputs made. With 0
    /// it waits where [`FakeComfy::hold_prompts`] holds. Outputs count in the order the branches
    /// run. Calls queue up: each prompt accepted takes the oldest one.
    pub fn hold_next_after(&self, outputs: u32) {
        self.shared.lock().hold_next.push_back(outputs);
    }

    /// Lets a held prompt (or an outside one) finish, also one that would only wait later. Unknown
    /// ids are ignored.
    pub fn release(&self, prompt_id: &str) {
        self.release_until(prompt_id, None);
    }

    /// As [`FakeComfy::release`], and with `outputs` the prompt waits again once it has saved that
    /// many in all: a test sees each picture drawn on its own.
    pub fn release_until(&self, prompt_id: &str, outputs: Option<u32>) {
        if let Some(p) = self.shared.lock().prompt_mut(prompt_id) {
            p.held = false;
            p.hold_after = outputs;
        }
        self.shared.wake.notify_one();
    }

    /// A prompt the suite didn't submit (client id `outside`), held until
    /// [`FakeComfy::release`]: running at once when `running` is true, else queued behind the
    /// running prompt (and so running at once when there is none, as in ComfyUI). Its graph
    /// (default: a one-node `EmptyImage` graph) appears in `/queue` and in `/api/jobs/{id}`'s
    /// `workflow.prompt`. Returns its prompt id.
    ///
    /// # Panics
    /// If `running` is true while another prompt runs (ComfyUI runs one at a time).
    pub fn add_outside_prompt(&self, running: bool, graph: Option<Value>) -> String {
        let graph = graph.unwrap_or_else(|| {
            json!({"1": {"class_type": "EmptyImage",
                         "inputs": {"width": 64, "height": 64, "batch_size": 1, "color": 0}}})
        });
        let mut st = self.shared.lock();
        let id = st.mint_id();
        let mut prompt = Prompt::new(
            &mut st,
            id.clone(),
            graph,
            Some("outside".into()),
            json!({}),
        );
        prompt.outside = true;
        prompt.held = true;
        st.prompts.push(prompt);
        if running {
            assert!(
                st.running.is_none(),
                "add_outside_prompt(true, ..) while another prompt runs"
            );
            st.set_running(&id);
        } else if st.running.is_none() {
            st.set_running(&id);
        } else {
            st.queue.push(id.clone());
        }
        st.broadcast_status();
        drop(st);
        self.shared.wake.notify_one();
        id
    }

    /// The next prompt the suite submits fails as `kind` says ([`FakeFailure`]). Calls queue
    /// up: each `POST /prompt` takes the oldest one.
    pub fn fail_next(&self, kind: FakeFailure) {
        self.fail_next_after(0, kind);
    }

    /// [`FakeComfy::fail_next`], once the prompt has saved `outputs` outputs: the next node to run
    /// starts and fails, and `/history` keeps the outputs made. A prompt with no node left to run
    /// after that many outputs succeeds.
    ///
    /// # Panics
    /// If `outputs` isn't 0 for a `kind` that answers the `POST /prompt` itself.
    pub fn fail_next_after(&self, outputs: u32, kind: FakeFailure) {
        assert!(
            outputs == 0 || !kind.at_post(),
            "{kind:?} comes before any output"
        );
        self.shared.lock().fail_next.push_back((outputs, kind));
    }

    /// The next `n` prompts the suite submits run out of GPU memory ([`FakeFailure::Oom`]).
    pub fn oom_next(&self, n: u32) {
        for _ in 0..n {
            self.fail_next(FakeFailure::Oom);
        }
    }

    /// What `GET /api/features` answers: `status` with the JSON `body` (default: 200 with
    /// the flags of the websocket's `feature_flags` reply, as ComfyUI 0.49.3 with its asset
    /// catalogue off).
    pub fn set_features(&self, status: u16, body: Value) {
        self.shared.lock().features = Some((status, body.to_string()));
    }

    /// What `GET /api/features` answers: `status` with `body` as it is, JSON or not (an answer
    /// cut short, say).
    pub fn set_features_text(&self, status: u16, body: &str) {
        self.shared.lock().features = Some((status, body.to_string()));
    }

    /// The next suite prompt that runs also reports an output named `filename` (under a node
    /// `extra<n>`), as a custom save node might; with `write` the fake writes that file into
    /// `<root>\output` first, otherwise it only reports it.
    pub fn report_extra_output(&self, filename: &str, write: bool) {
        self.report_extra_output_in("", filename, write);
    }

    /// [`FakeComfy::report_extra_output`] of a file in `subfolder` of `<root>\output` (with `/`, as
    /// ComfyUI reports it). `..` leads out of that folder: the file is written there all the same,
    /// and `/view` never serves it.
    pub fn report_extra_output_in(&self, subfolder: &str, filename: &str, write: bool) {
        self.shared.lock().extra_outputs.push(ExtraOutput {
            subfolder: subfolder.to_string(),
            filename: filename.to_string(),
            write,
        });
    }

    /// While on, every HTTP request but the websocket's is answered 503 (ComfyUI busy or
    /// stalled); the websocket stays connected.
    pub fn refuse_http(&self, on: bool) {
        self.shared.lock().refuse_http = on;
    }

    /// While on, every HTTP request but the websocket's is recorded and then left unanswered
    /// until it is turned off: a ComfyUI that takes connections but doesn't answer.
    pub fn hang_http(&self, on: bool) {
        self.shared.lock().hang_http = on;
        self.shared.hang.notify_waiters();
    }

    /// While set, every HTTP request whose path contains `part` is recorded and left unanswered:
    /// a ComfyUI that goes silent in the middle of a row of requests. `None` answers them.
    pub fn hang_at(&self, part: Option<&str>) {
        self.shared.lock().hang_at = part.map(String::from);
        self.shared.hang.notify_waiters();
    }

    /// While on, there is no websocket: the open ones are closed and new ones are answered 503.
    /// HTTP goes on.
    pub fn refuse_ws(&self, on: bool) {
        let mut st = self.shared.lock();
        st.refuse_ws = on;
        if on {
            // Dropping the senders ends the connections.
            st.clients.clear();
        }
    }

    /// While on, a cancel of a running prompt is answered as usual and the prompt stays running
    /// until this is turned off: ComfyUI in the middle of a long step. A prompt that waits after an
    /// output ([`FakeComfy::hold_next_after`]) stops there, with that output made.
    pub fn hold_cancels(&self, on: bool) {
        self.shared.lock().hold_cancels = on;
        self.shared.wake.notify_one();
    }

    /// While on, a prompt that ended has left `/queue` and is not in `/history` or
    /// `/api/jobs/{id}` yet; its last events were sent.
    pub fn hold_history(&self, on: bool) {
        self.shared.lock().hold_history = on;
    }

    /// The next `POST /queue {"delete"}` is carried out and answered, and then the fake stops
    /// answering as `how` says ([`Stall`]): what a withdrawal sees when ComfyUI takes its delete
    /// and then goes quiet. Undo it with [`FakeComfy::refuse_http`] or [`FakeComfy::hang_http`].
    pub fn stall_after_delete(&self, how: Stall) {
        self.shared.lock().stall_after_delete = Some(how);
    }

    /// While on, each `POST /upload/image` is recorded and then left unanswered until it is
    /// turned off (a test holds an attempt between its start and its `POST /prompt`).
    pub fn hold_uploads(&self, on: bool) {
        self.shared.lock().hold_uploads = on;
        self.shared.uploads.notify_waiters();
    }

    /// Calls `hook` with the body of each `POST /prompt` when it arrives, before the fake
    /// does anything with it (on the fake's thread: keep it short).
    pub fn on_prompt(&self, hook: impl Fn(&Value) + Send + Sync + 'static) {
        self.shared.lock().on_prompt = Some(Arc::new(hook));
    }

    /// While on, each `POST /prompt` is queued as usual, then the connection is closed before
    /// any response is written (no status line).
    pub fn drop_after_accept(&self, on: bool) {
        self.shared.lock().drop_after_accept = on;
    }

    /// The bytes of the picture that the node `save` of `graph` (a posted one, from
    /// [`FakeComfy::requests`]) saves: a valid PNG of 8 × 8 pixels. It depends on every input that
    /// leads to the save (seed, texts, size, denoise, an input picture's bytes), not on node ids
    /// or on the `filename_prefix`: branches with equal inputs give equal pictures.
    pub fn picture(&self, graph: &Value, save: &str) -> Vec<u8> {
        picture::picture(graph, save, &self.shared.root.join("input"))
    }

    /// From now on `GET /api/jobs/{id}` of a finished prompt has the key `key` too, with `value`:
    /// what a newer ComfyUI adds there. With `null` it doesn't have the key at all: what an older
    /// one lacks.
    pub fn add_to_job_details(&self, key: &str, value: Value) {
        self.shared.lock().job_extra.insert(key.into(), value);
    }

    /// Sends the text message `message` (`{"type", "data"}`) to every websocket client as it is,
    /// after everything sent so far: what a newer ComfyUI says and the fake doesn't.
    pub fn send_message(&self, message: &Value) {
        for client in &self.shared.lock().clients {
            let _ = client.tx.send(Message::text(message.to_string()));
        }
    }

    /// Sends one binary frame of `payload_len` bytes of image data to every websocket client:
    /// event type 1 (4 bytes, big-endian), the image type (4 bytes: 1 JPEG, 2 PNG), then the
    /// payload, to a client that hasn't announced `supports_preview_metadata`; event type 4
    /// (4-byte metadata length, JSON metadata, then the payload) to one that has, as ComfyUI
    /// 0.41.0 does.
    pub fn send_preview(&self, image_type: u32, payload_len: usize) {
        let payload: Vec<u8> = (0..payload_len).map(|i| (i % 251) as u8).collect();
        let mime = if image_type == 2 {
            "image/png"
        } else {
            "image/jpeg"
        };
        let metadata = json!({"image_type": mime}).to_string();
        let st = self.shared.lock();
        for client in &st.clients {
            let mut frame = Vec::with_capacity(payload.len() + 8 + metadata.len());
            if client.preview_metadata.load(Ordering::SeqCst) {
                frame.extend_from_slice(&4_u32.to_be_bytes());
                frame.extend_from_slice(&(metadata.len() as u32).to_be_bytes());
                frame.extend_from_slice(metadata.as_bytes());
            } else {
                frame.extend_from_slice(&1_u32.to_be_bytes());
                frame.extend_from_slice(&image_type.to_be_bytes());
            }
            frame.extend_from_slice(&payload);
            let _ = client.tx.send(Message::binary(frame));
        }
    }

    /// Restarts the fake: forgets every prompt (queued, running and finished) and drops every
    /// websocket client; files already written stay. With `after_outputs` 0 it happens now;
    /// otherwise once that many more outputs have been written (by a prompt that is running
    /// or starts later), before that prompt ends.
    pub fn restart(&self, after_outputs: u32) {
        let mut st = self.shared.lock();
        if after_outputs == 0 {
            st.restart_now();
        } else {
            st.restart_after = Some(after_outputs);
            st.outputs_since_armed = 0;
        }
        drop(st);
        self.shared.wake.notify_one();
    }

    /// Every request so far, in arrival order.
    pub fn requests(&self) -> Vec<FakeRequest> {
        self.shared.lock().requests.clone()
    }

    /// What `GET /object_info` answers (default: `EmptyImage` and `SaveImage`;
    /// [`node_classes::for_pictures`](super::node_classes::for_pictures) has those that make and
    /// enlarge pictures).
    pub fn set_object_info(&self, v: Value) {
        self.shared.lock().object_info = v;
    }

    /// The `system.argv` `GET /system_stats` reports (default: `["main.py"]`).
    pub fn set_argv(&self, argv: &[&str]) {
        self.shared.lock().argv = Some(argv.iter().map(|a| (*a).to_string()).collect());
    }
}
