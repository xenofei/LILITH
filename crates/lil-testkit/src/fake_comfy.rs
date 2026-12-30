//! `FakeComfy`: an in-process ComfyUI for tests (QA-066), HTTP and websocket on
//! `127.0.0.1:<free port>`. The `lil-fake-comfyui` binary serves the same fake for tests that
//! need a separate process.
//!
//! It answers the endpoints the core uses, in ComfyUI 0.41.0's shapes as far as the core reads
//! them (spec Appendix B.3): `GET /system_stats`, `POST /prompt`, `GET /queue`, `GET /api/jobs`,
//! `GET /api/jobs/{id}`, `POST /api/jobs/{id}/cancel`, `POST /api/jobs/cancel` (the batch
//! cancel), `POST /queue {"delete"?, "clear"?}` (takes pending prompts out of the queue, never a
//! running one, as ComfyUI 0.42.1 does), `GET /history[/{id}]`, `GET /view`,
//! `POST /upload/image`, `POST /free`, `GET /object_info[/{class}]`, `GET /node_replacements`
//! and the websocket `/ws?clientId=<id>`. Every route also answers under `/api` (except the
//! jobs routes, which live there), as ComfyUI's do. `POST /interrupt` answers 500, so a suite
//! that posts it fails visibly (ARCH-021). Every request is recorded ([`FakeComfy::requests`]).
//! As ComfyUI 0.42.1 does, `/api/jobs` answers 400 to a bad `status`, `sort_by`, `sort_order`,
//! `limit` or `offset`, and a websocket client whose first message is `feature_flags` gets the
//! server's own `feature_flags` back. The drift check against recorded ComfyUI shapes is
//! [`crate::comfy_shapes`].
//!
//! **Execution.** One prompt runs at a time, in the order accepted. Which prompt runs is decided
//! when a prompt is accepted or one ends, so `/queue` is exact as soon as a call returns. A run
//! sends `execution_start` and `execution_cached` (naming the prompt's nodes that
//! [`FakeComfy::cached_nodes`] marks cached; those run nothing and write nothing), then runs
//! the graph's branches one after another, one per `Save*` node with a `filename_prefix` input
//! (`fake_comfy/graph.rs`), so each picture is saved before the next branch starts. ComfyUI
//! promises no order of the branches; here it is the graph's, or the test's
//! ([`FakeComfy::run_branches_in`]). In a branch,
//! each node that saves nothing sends a
//! `progress_state` (`running`), `executing`, and for a node that reports steps (a class type
//! starting `KSampler`, or a numeric `steps` input) one `progress` and one `progress_state` per
//! step, then a `progress_state` (`finished`). Then (unless it is held,
//! [`FakeComfy::hold_prompts`]) the branch's save writes one PNG into
//! [`FakeComfy::output_dir`] as ComfyUI names them (`<prefix>_00001_.png`), with
//! `progress_state`, `executing` and `executed`. The prompt ends with `execution_success` and
//! `executing` with `node: null`. As ComfyUI 0.42.1 does, `/history` keeps only the
//! `execution_*` messages and a `meta` entry per output node, output images carry media
//! `metadata`, and job items carry `previewable_outputs_count` and `preview_output`. Events go to the websocket clients whose `clientId` is the
//! prompt's `client_id` (every client when it has none); `status` goes to every client.
//!
//! **Pictures.** A picture's bytes follow from what leads to it in the graph;
//! [`FakeComfy::picture`] gives the same bytes to a test.
//!
//! **Stopping.** A prompt that is cancelled or fails keeps the outputs it had saved, in its
//! `/history` entry too. [`FakeComfy::hold_next_after`] keeps a prompt waiting after an output,
//! for a cancel at a known point; [`FakeComfy::fail_next_after`] lets it fail there.
//! [`FakeComfy::hold_cancels`] makes a cancel take its time, and [`FakeComfy::hold_history`] the
//! history of a prompt that ended.
//!
//! Prompts are never real work: no time passes in the fake except what the scheduling of its
//! own task takes.

mod controls;
mod files;
mod graph;
mod http;
pub mod node_classes;
mod picture;
mod prompt;
mod queue;
mod run;
mod state;
mod websocket;

use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use serde_json::Value;
use tokio::sync::{Notify, oneshot};

use state::State;

/// How the fake goes quiet after a delete ([`FakeComfy::stall_after_delete`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stall {
    /// Every HTTP request but the websocket's is answered 503 ([`FakeComfy::refuse_http`]).
    Refuse,
    /// Every HTTP request but the websocket's is left unanswered ([`FakeComfy::hang_http`]).
    Hang,
}

/// A failure [`FakeComfy::fail_next`] or [`FakeComfy::fail_next_after`] injects into the next
/// prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeFailure {
    /// The prompt runs and ends with an `execution_error` whose `exception_type` is
    /// `torch.OutOfMemoryError` and whose message contains `CUDA out of memory`.
    Oom,
    /// The prompt runs and ends with an `execution_error` with this message.
    Execution { message: String },
    /// `POST /prompt` answers 503 and queues nothing.
    Refuse503,
    /// `POST /prompt` answers 400 with `{"error": {"type": "prompt_outputs_failed_validation"},
    /// "node_errors": <node_errors>}` (no `node_errors` key when it is `null`) and queues
    /// nothing.
    Reject400 { node_errors: Value },
    /// `POST /prompt` drops the connection before answering, with nothing queued yet; the
    /// prompt is queued 1.5 s later, as a ComfyUI still validating a prompt whose client gave
    /// up would.
    AcceptLate,
}

impl FakeFailure {
    /// Whether it answers the `POST /prompt` itself instead of failing the run.
    fn at_post(&self) -> bool {
        matches!(
            self,
            FakeFailure::Refuse503 | FakeFailure::Reject400 { .. } | FakeFailure::AcceptLate
        )
    }
}

/// What [`FakeComfy::on_prompt`] calls with each `POST /prompt` body.
type PromptHook = Arc<dyn Fn(&Value) + Send + Sync>;

/// One HTTP request the fake received.
#[derive(Debug, Clone, PartialEq)]
pub struct FakeRequest {
    pub method: String,
    /// The path as sent, without the query.
    pub path: String,
    /// The query string, without `?` (empty when there is none).
    pub query: String,
    /// The body, when it is JSON.
    pub body: Option<Value>,
}

/// The fake ComfyUI. Dropping it stops the server; its temporary root (from
/// [`FakeComfy::start`]) is removed.
pub struct FakeComfy {
    shared: Arc<Shared>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    _root: Option<tempfile::TempDir>,
}

impl FakeComfy {
    /// Serves on `127.0.0.1` with a port the system picked, rooted in a new temporary folder
    /// holding `output\` and `input\`.
    ///
    /// # Panics
    /// If the port or the folder cannot be had.
    pub fn start() -> FakeComfy {
        let root = tempfile::Builder::new()
            .prefix("lil-fake-comfy-")
            .tempdir()
            .expect("cannot create the fake ComfyUI's folder");
        let mut fake = FakeComfy::serve(crate::ports::loopback_listener(), root.path());
        fake._root = Some(root);
        fake
    }

    /// Serves on `listener`, with ComfyUI's folder `root` (outputs go to `<root>\output`,
    /// uploads to `<root>\input`, both created). For `lil-fake-comfyui`.
    ///
    /// # Panics
    /// If the folders cannot be created or the server thread cannot start.
    pub fn serve(listener: TcpListener, root: &Path) -> FakeComfy {
        for sub in ["output", "input"] {
            std::fs::create_dir_all(root.join(sub))
                .unwrap_or_else(|e| panic!("cannot create {}: {e}", root.join(sub).display()));
        }
        let addr = listener.local_addr().expect("the listener has an address");
        listener
            .set_nonblocking(true)
            .expect("the listener can be made non-blocking");
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                object_info: node_classes::default_object_info(),
                next_number: 1,
                ..State::default()
            }),
            wake: Notify::new(),
            uploads: Notify::new(),
            hang: Notify::new(),
            root: root.to_path_buf(),
            addr,
        });
        let (stop, stopped) = oneshot::channel::<()>();
        let in_thread = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("fake-comfyui".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("the fake ComfyUI's runtime");
                rt.block_on(async move {
                    let listener = tokio::net::TcpListener::from_std(listener)
                        .expect("the fake ComfyUI's listener");
                    tokio::spawn(run::executor(Arc::clone(&in_thread)));
                    tokio::spawn(http::accept_loop(listener, in_thread));
                    let _ = stopped.await;
                });
                // Dropping the runtime here ends every connection and task.
            })
            .expect("cannot start the fake ComfyUI's thread");
        FakeComfy {
            shared,
            stop: Some(stop),
            thread: Some(thread),
            _root: None,
        }
    }

    pub fn port(&self) -> u16 {
        self.shared.addr.port()
    }

    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port())
    }

    /// ComfyUI's folder: `output\` and `input\` are in it.
    pub fn root(&self) -> PathBuf {
        self.shared.root.clone()
    }

    /// `<root>\output`, where prompts write their images.
    pub fn output_dir(&self) -> PathBuf {
        self.shared.root.join("output")
    }
}

impl Drop for FakeComfy {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// What the server thread and the [`FakeComfy`] handle share.
struct Shared {
    state: Mutex<State>,
    /// Wakes the executor: a prompt arrived, was released, cancelled or forgotten.
    wake: Notify,
    /// Wakes the uploads [`FakeComfy::hold_uploads`] holds.
    uploads: Notify,
    /// Wakes the requests [`FakeComfy::hang_http`] holds.
    hang: Notify,
    root: PathBuf,
    addr: SocketAddr,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
