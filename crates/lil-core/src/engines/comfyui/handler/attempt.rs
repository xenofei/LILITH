//! One attempt up to its POST: the earlier prompt taken up, the graph's checks, the prompt id
//! written down before it is sent, and the prompt posted once.

use lil_protocol::codes;
use serde_json::{Value, json};

use super::Attempt;
use super::args::{DEFAULT_PREVIEW_METHOD, PromptArgs, prefix_outputs};
use super::earlier::earlier_prompt;
use super::errors::{
    MAX_DETAIL_BYTES, MAX_NODE_ERRORS, error, rejection_detail, stopping, unreachable, untrusted,
    without_texts,
};
use super::ingest::succeeded;
use super::keep::Left;
use super::run::PromptRun;
use crate::engines::comfyui::client::{ComfyError, RemoteState};
use crate::engines::comfyui::graph;
use crate::jobs::{JobFailure, Substatus, cancelled_error};

impl Attempt<'_> {
    pub(super) async fn run(&mut self, args: PromptArgs) -> Result<PromptRun, JobFailure> {
        // CORE-120: an earlier attempt's prompt is asked about before anything is posted. A
        // row that can't be read says nothing about one, so nothing is posted (fail closed; paid
        // work may have been sent).
        self.left = Left::Stays;
        let row = earlier_prompt(self.job).await?;
        let earlier = match (row.external_id, row.withdrawn_id) {
            (Some(prompt_id), _) => Some(prompt_id),
            (None, None) => None,
            (None, Some(old)) => {
                self.settle_withdrawn(&old, row.inherited, row.inherited_external)
                    .await?
            }
        };
        if let Some(prompt_id) = earlier {
            // Known to the shutdown step and to a cancel at once, registered before the shutdown
            // check: a step that ran meanwhile missed it, so it is cancelled here (`run` cancels
            // an unknown or abandoned attempt's prompt), and paid work that may be running is
            // unknown, never plain interrupted (P3-R21).
            self.comfy.prompts().claim(&prompt_id);
            self.live.posted.lock().await.prompt_id = Some(prompt_id.clone());
            if self.shut() {
                if self.external {
                    return Err(self.unknown(
                        &codes::COMFYUI_UNREACHABLE,
                        "The core stopped while it took up the job's earlier prompt, which has \
                         external side effects: whether it ran (and was charged) is unknown.",
                        None,
                    ));
                }
                self.abandoned = true;
                return Err(stopping(self.job));
            }
            match self.client.state(&prompt_id).await {
                Ok(state @ (RemoteState::Queued | RemoteState::Running)) => {
                    tracing::info!(
                        prompt_id,
                        "the job's earlier prompt is still in ComfyUI; it is followed"
                    );
                    self.accepted = true;
                    if state == RemoteState::Running {
                        self.ran = true;
                        // Its execution_start went by unseen: the watchdog starts now.
                        self.execution_started();
                        self.job.set_substatus(Substatus::Executing).await;
                    } else {
                        self.job.set_substatus(Substatus::QueuedInEngine).await;
                    }
                    return self.follow(&prompt_id, None).await;
                }
                Ok(RemoteState::Done(history)) if succeeded(&history) => {
                    tracing::info!(
                        prompt_id,
                        "the job's earlier prompt succeeded; its outputs are taken"
                    );
                    self.accepted = true;
                    return self.ingest(&prompt_id, Some(history)).await;
                }
                _ if self.external => {
                    // Paid or hosted work is never posted again (CORE-128, ruling P3-R21).
                    return Err(self.unknown(
                        &codes::COMFYUI_EXECUTION_FAILED,
                        "The job's earlier prompt didn't finish in ComfyUI, and it has external \
                         side effects: whether it ran (and was charged) is unknown, so it is \
                         not sent again. Check it, then resolve the job.",
                        None,
                    ));
                }
                Ok(_) => {
                    self.live.posted.lock().await.prompt_id = None;
                }
                Err(e) => return Err(unreachable(&e, self.job)),
            }
        }
        self.left = Left::AsBefore;
        let mut graph = args.graph;
        if !graph.is_object() {
            return Err(JobFailure::Final(error(
                &codes::PARAMS_INVALID,
                "comfy.prompt's graph must be an API-format object of nodes",
                self.job,
            )));
        }
        self.check_graph(&graph).await?;
        self.prefix = prefix_outputs(&mut graph, &self.job.id);
        self.upload_inputs(&mut graph, &args.inputs).await?;
        // Open before the POST, so no event of the prompt is missed.
        let socket = self
            .client
            .connect_ws()
            .await
            .map_err(|e| unreachable(&e, self.job))?;
        let prompt_id = self.job.uuid();
        self.comfy.prompts().claim(&prompt_id);
        // Persisted before it is sent (CORE-120).
        self.job
            .set_external_id(&prompt_id)
            .await
            .map_err(JobFailure::Final)?;
        let method = args
            .preview_method
            .as_deref()
            .unwrap_or(DEFAULT_PREVIEW_METHOD);
        self.post(&prompt_id, &graph, method).await?;
        if let Err(e) = self.job.failpoint("jobs.after_post") {
            self.abandoned = true;
            return Err(JobFailure::Final(error(
                &codes::STORE_IO,
                format!("a fail point stopped the job: {e}"),
                self.job,
            )));
        }
        self.job.set_substatus(Substatus::QueuedInEngine).await;
        self.follow(&prompt_id, Some(socket)).await
    }

    /// The graph checks before anything is uploaded or posted (CORE-018, ARCH-057; module
    /// docs of [`graph`]), on a copy with ComfyUI's node replacements applied (for the
    /// classes ComfyUI doesn't have, as it applies them; the graph is posted as it came):
    /// partner nodes fail with `comfyui.partner_nodes` (until plan 6b), their classes as
    /// untrusted detail; model references the inventory doesn't hold fail with
    /// `comfyui.execution_failed`, checked only when `root` is known, the inventory was
    /// refreshed since the engine became ready and read everything there is, and ComfyUI's own
    /// model folders are in `root` (models may be elsewhere otherwise).
    async fn check_graph(&self, graph: &Value) -> Result<(), JobFailure> {
        let info = self
            .comfy
            .graph_info(&self.client)
            .await
            .map_err(|e| unreachable(&e, self.job))?;
        // As ComfyUI: only for a class it doesn't have, and only to one it has.
        let (checked, applied) = info.replaced(graph);
        for (old, new) in applied {
            tracing::info!(job_id = %self.job.id, old, new, "a node of the graph is replaced as ComfyUI will replace it");
        }
        let partners = graph::partner_nodes(&checked, &info.object_info);
        if !partners.is_empty() {
            return Err(JobFailure::Final(untrusted(
                error(
                    &codes::COMFYUI_PARTNER_NODES,
                    "The graph has partner (paid API) nodes, listed in the detail; the suite \
                     doesn't run them yet (plan 6b). Remove them, or run the graph in \
                     ComfyUI itself.",
                    self.job,
                ),
                &partners.join(", "),
            )));
        }
        let Some(root) = &self.endpoint.root else {
            return Ok(());
        };
        let Some(inventory) = self.comfy.current_inventory() else {
            return Ok(());
        };
        // The model may be where the inventory didn't look.
        let extra_args = self
            .comfy
            .config()
            .map(|c| c.extra_args.clone())
            .unwrap_or_default();
        if !inventory.unread.is_empty()
            || graph::moves_the_model_folders(&extra_args)
            || graph::moves_the_model_folders(&inventory.argv)
        {
            return Ok(());
        }
        let refs = graph::model_refs(&checked);
        let mut missing = graph::missing_models(&refs, &inventory.paths());
        if !missing.is_empty() {
            // A model added since the inventory: the folders are looked at again, names only,
            // before anything is refused. A look that can't tell, or panics, refuses nothing.
            let (root, args) = (root.clone(), self.comfy.model_args());
            let now = tokio::task::spawn_blocking(move || {
                crate::engines::comfyui::inventory::list_paths(&root, &args)
            })
            .await;
            let Ok(Some(now)) = now else {
                return Ok(());
            };
            missing = graph::missing_models(&refs, &now);
        }
        if missing.is_empty() {
            return Ok(());
        }
        let shown = graph::lines_within(&missing, MAX_NODE_ERRORS, MAX_DETAIL_BYTES);
        let mut e = untrusted(
            error(
                &codes::COMFYUI_EXECUTION_FAILED,
                format!(
                    "The graph names {} model file(s) that none of ComfyUI's model folders \
                     holds (listed in the detail); nothing was sent. engines.status shows the \
                     inventory.",
                    missing.len()
                ),
                self.job,
            ),
            &shown,
        );
        e.fix = Some(lil_protocol::Fix {
            ui_action: lil_protocol::UiAction {
                id: "engines.status".to_string(),
                label: "Show ComfyUI's models".to_string(),
            },
            agent_hint: Some(lil_protocol::AgentHint {
                tool: "engines.status".to_string(),
                arguments: json!({}),
            }),
            user_hint: None,
        });
        Err(JobFailure::Final(e))
    }

    /// `POST /prompt`, under the cancel lock (module docs, step 2). A pause of the job's lane
    /// that came before it is posted holds it instead (CORE-160): nothing is posted.
    async fn post(
        &mut self,
        prompt_id: &str,
        graph: &Value,
        method: &str,
    ) -> Result<(), JobFailure> {
        let live = self.live.clone();
        let mut posted = live.posted.lock().await;
        if self.shut() {
            return Err(stopping(self.job));
        }
        if self.cancelled() {
            return Err(JobFailure::Final(cancelled_error(&self.job.trace_id)));
        }
        if self.job.hold_if_paused().await {
            return Err(JobFailure::Retryable(error(
                &codes::COMFYUI_UNREACHABLE,
                "The job's lane was paused before its prompt was sent; it waits again.",
                self.job,
            )));
        }
        self.left = Left::Stays;
        for resubmit in [false, true] {
            if resubmit {
                tracing::warn!(
                    prompt_id,
                    "the prompt didn't reach ComfyUI; it is posted once more"
                );
            }
            let failed = match self
                .client
                .submit(prompt_id, graph, method, &self.job.trace_id)
                .await
            {
                Ok(()) => {
                    posted.prompt_id = Some(prompt_id.to_string());
                    self.accepted = true;
                    return Ok(());
                }
                Err(ComfyError::Http(400, body)) => {
                    self.left = Left::AsBefore;
                    return Err(JobFailure::Final(untrusted(
                        error(
                            &codes::COMFYUI_EXECUTION_FAILED,
                            "ComfyUI refused the prompt: the detail lists the nodes it found \
                             wrong.",
                            self.job,
                        ),
                        &rejection_detail(&without_texts(&body, &self.graph)),
                    )));
                }
                Err(ComfyError::Http(status, body)) if status != 429 && status < 500 => {
                    self.left = Left::AsBefore;
                    return Err(JobFailure::Final(untrusted(
                        error(
                            &codes::COMFYUI_EXECUTION_FAILED,
                            format!("ComfyUI refused the prompt with HTTP {status}."),
                            self.job,
                        ),
                        &without_texts(&body, &self.graph),
                    )));
                }
                Err(e) => e,
            };
            // Provably not processed: no connection, or refused before acceptance (CORE-128).
            let unsent = matches!(
                failed,
                ComfyError::Refused(_) | ComfyError::Http(429 | 503, _)
            );
            // It may have arrived: ask before anything else (CORE-120).
            match self.client.state(prompt_id).await {
                Ok(RemoteState::Gone) | Err(_) if unsent => {}
                Ok(RemoteState::Gone) if !self.external => {}
                Ok(RemoteState::Gone) | Err(_) if self.external => {
                    posted.prompt_id = Some(prompt_id.to_string());
                    return Err(self.unknown(
                        &codes::COMFYUI_UNREACHABLE,
                        "The prompt may have reached ComfyUI, and it has external side effects: \
                         whether it ran (and was charged) is unknown, so it is not sent again.",
                        Some(&failed.to_string()),
                    ));
                }
                Err(_) => return Err(unreachable(&failed, self.job)),
                Ok(_) => {
                    tracing::info!(prompt_id, "the POST failed but ComfyUI has the prompt");
                    posted.prompt_id = Some(prompt_id.to_string());
                    self.accepted = true;
                    return Ok(());
                }
            }
            if resubmit {
                if self.external {
                    // It never left: a later attempt may send a new one.
                    let _ = self.job.clear_external_id().await;
                }
                self.left = Left::AsBefore;
                return Err(unreachable(&failed, self.job));
            }
        }
        unreachable!("the loop returns")
    }
}
