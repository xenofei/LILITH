//! The Record stage (CORE-015 stage 9, CORE-020, CORE-025): [`WorkspaceRecord`], the plan-2b
//! [`RecordStage`].
//!
//! It runs only when the outcome is `ok` and the tool left a
//! [`RecordPlan`](crate::pipeline::RecordPlan): it calls [`apply_record`] in the call's
//! workspace, on the store clock's UTC day, and sets the result's `structured.handoff` from
//! the returned [`HandOff`](crate::pipeline::HandOff), and `structured.warnings` from what
//! failed after the manifest edit (ruling P2b-R31; an empty list when nothing did), after the
//! warnings the tool's own result already listed (such as `asset.import`'s creation warning,
//! ARCH-125). A commit error
//! before the manifest edit replaces the outcome with the store error (outputs already moved
//! stay as listed orphans, ARCH-075); nothing after the manifest edit does. A plan left by a
//! call that didn't end `ok` is dropped unwritten, and with it any version-lock guard. Once
//! [`apply_record`] returns `Ok`, the work the tool left with `RecordSlot::after` starts in its
//! own task; otherwise it is dropped, and the work left with `RecordSlot::on_failed` runs with
//! the error's code.
//! Repairs and QA (CORE-025's middle steps) are the empty stages between ingest (Execute) and
//! this one.

use std::future::Future;
use std::pin::Pin;

use lil_protocol::{ErrorBody, Outcome, ToolDescriptor, ToolOutput, codes};
use serde_json::Value;

use super::registry::CallCtx;
use super::stages::RecordStage;
use crate::events::{CORE_PROCESS, Op, PlaceComponent};
use crate::pipeline::{RecordPlan, apply_record, merge_warnings};

/// The workspace Record stage (module docs).
#[derive(Debug, Clone, Copy, Default)]
pub struct WorkspaceRecord;

impl RecordStage for WorkspaceRecord {
    fn record<'a>(
        &'a self,
        ctx: &'a CallCtx,
        d: &'a ToolDescriptor,
        plan: Option<RecordPlan>,
        out: &'a mut Outcome<ToolOutput>,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let Some(plan) = plan else {
                return;
            };
            let Outcome::Ok(output) = out else {
                tracing::debug!(tool = %d.name, "a call that didn't end ok records nothing");
                return;
            };
            let Some(open) = ctx.workspace.as_ref() else {
                tracing::error!(answered = true, tool = %d.name, "a record plan without a workspace");
                *out = Outcome::Error {
                    error: ErrorBody::new(
                        &codes::CORE_BUG,
                        format!(
                            "{} left a record without a workspace. This is a bug in LILITH.",
                            d.name
                        ),
                        ctx.trace_id.clone(),
                    ),
                };
                return;
            };
            let today = lil_schema::time::date(open.store.now_utc());
            match apply_record(
                &open.store,
                &open.index,
                &ctx.events,
                &open.ws.id,
                &today,
                plan,
            )
            .await
            {
                Ok(recorded) => {
                    // The tool's work for after its Record step, in its own task: it never
                    // delays the result (the pick log's sign-off lines, CORE-176).
                    if let Some(after) = ctx.record.take_after() {
                        tokio::spawn(after);
                    }
                    let handoff = serde_json::to_value(&recorded.handoff)
                        .expect("a hand-off block serialises");
                    if !recorded.warnings.is_empty() {
                        tracing::warn!(tool = %d.name, trace_id = %ctx.trace_id, warnings = recorded.warnings.len(), "the call is recorded with warnings");
                    }
                    let sink = ctx.events.diagnostics_sink();
                    let op = Op::new("tools.record_stage", &d.name);
                    match &mut output.structured {
                        Value::Object(map) => {
                            map.insert("handoff".into(), handoff);
                            merge_warnings(map, recorded.warnings);
                            sink.passed(
                                &codes::CORE_BUG,
                                PlaceComponent::Process,
                                CORE_PROCESS,
                                op,
                            );
                        }
                        other => {
                            tracing::error!(tool = %d.name, "a recorded result that isn't an object gets no hand-off block");
                            sink.report(
                                &codes::CORE_BUG,
                                PlaceComponent::Process,
                                CORE_PROCESS, op,
                                &format!("The tool {} recorded a result that isn't an object, so it gets no hand-off block.", d.name),
                                serde_json::json!({"tool": d.name}),
                            );
                            let _ = other;
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(answered = true, tool = %d.name, trace_id = %ctx.trace_id, error = %e, "the Record stage failed");
                    let error = e.to_error(&ctx.trace_id);
                    if let Some(failed) = ctx.record.take_on_failed() {
                        failed(&error.code);
                    }
                    *out = Outcome::Error { error };
                }
            }
        })
    }
}
