//! The `diagnostics.*` tools, module `diagnostics` (always available, P4a-R24; the table in
//! the module docs of [`super`]). `tools` names no type of this module: the server calls
//! [`register_diagnostics_tools`].

use std::sync::Arc;

use lil_protocol::{EffectClass, ErrorBody, codes};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{DEFAULT_RECENT, DIAGNOSTICS_MODULE, Diagnostics, ErrorGroup, MAX_RECENT};
use crate::jobs::JobId;
use crate::tools::{Registry, typed_tool};

const RECENT_DESCRIPTION: &str = "Returns the core's recent errors grouped by code, the code \
    whose last error is newest first: for each, the code, how many of the core's last 1,000 \
    error outcomes had it, when the first and the last of them were (RFC 3339 UTC), the last \
    one's message (redacted as a diagnostics bundle is) and the tool it came from, or for a \
    job's failure the job's kind and id. `limit` is 1-200 (default 50).";

const BUNDLE_DESCRIPTION: &str = "Writes a diagnostics bundle, one zip in the suite's \
    diagnostics folder, and returns its path, its size in bytes, the files in it and how many \
    values were redacted. It holds the component versions, the redacted suite.toml, the recent \
    errors, a hardware snapshot, the engines' status and environment, and the newest 5 MiB of \
    each process's newest log; with job_id, that job's summary and its tool arguments \
    (untrusted). Secrets, Claude Code profile labels, e-mail addresses and Credential Manager \
    names, Windows SIDs, well-known token formats and open/ link targets are redacted, the \
    user-profile folder becomes %USERPROFILE%, the account name <user> and the computer name \
    <machine>. Still in it: the names of other programs and network adapters (the hardware \
    snapshot), the job's arguments with any prompt text, your folder names and any file a log \
    or an error mentions (only the start of a path in the user-profile folder is replaced), \
    ComfyUI's folder and node packs, and your hardware. It never holds a workspace file; a bundle \
    made in the same second as another gets a name of its own, the folder keeps the newest 10 \
    (and every bundle made in the last minute, and the one before the newest), and nothing is \
    sent anywhere: the bundle leaves \
    this PC only when you hand it on.";

const HEALTH_DESCRIPTION: &str = "Returns Diagnostics' own health: how many events the core \
    dropped since it started, by reason (client_queue_full: a subscriber's event queue was full; \
    payload_too_large: an event too large to send; store_queue_full: an event the diagnostics \
    store's queue didn't take), and how many events it published of a kind the event registry \
    doesn't declare.";

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RecentArgs {
    /// 1–200 (default 50).
    #[serde(default)]
    #[schemars(range(min = 1, max = 200))]
    limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RecentResult {
    errors: Vec<ErrorGroup>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BundleArgs {
    /// A job (`j_<16 hex>`) whose summary and tool arguments the bundle adds.
    #[serde(default)]
    job_id: Option<String>,
}

/// Registers `diagnostics.recent`, `diagnostics.bundle` and `diagnostics.health` on `reg`.
pub fn register_diagnostics_tools(reg: &mut Registry, diagnostics: &Arc<Diagnostics>) {
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.recent",
        RECENT_DESCRIPTION,
        EffectClass::Read,
        DIAGNOSTICS_MODULE,
        move |ctx, args: RecentArgs| {
            let d = d.clone();
            Box::pin(async move {
                let limit = args.limit.unwrap_or(DEFAULT_RECENT);
                if !(1..=MAX_RECENT).contains(&limit) {
                    return Err(ErrorBody::new(
                        &codes::PARAMS_INVALID,
                        format!("limit is 1-{MAX_RECENT}, not {limit}"),
                        ctx.trace_id.clone(),
                    ));
                }
                // The read waits for the store's writer: off the runtime's workers.
                let errors = tokio::task::spawn_blocking(move || d.recent(limit))
                    .await
                    .map_err(|e| {
                        ErrorBody::new(
                            &codes::CORE_BUG,
                            format!("diagnostics.recent stopped: {e}. This is a bug in LILITH."),
                            ctx.trace_id.clone(),
                        )
                    })?;
                let summary = format!("{} error code(s)", errors.len());
                Ok((RecentResult { errors }, summary))
            })
        },
    ));
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.bundle",
        BUNDLE_DESCRIPTION,
        EffectClass::Write,
        DIAGNOSTICS_MODULE,
        move |ctx, args: BundleArgs| {
            let d = d.clone();
            Box::pin(async move {
                let job = args.job_id.map(JobId);
                let result = d.bundle(ctx, job.as_ref()).await?;
                let summary = format!(
                    "diagnostics bundle {} ({} files, {} redactions)",
                    result.path,
                    result.files.len(),
                    result.redactions
                );
                Ok((result, summary))
            })
        },
    ));
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.health",
        HEALTH_DESCRIPTION,
        EffectClass::Read,
        DIAGNOSTICS_MODULE,
        move |_ctx, _args: NoArgs| {
            let d = d.clone();
            Box::pin(async move {
                let health = d.health();
                let dropped: u64 = health.dropped.values().sum();
                let summary = format!(
                    "{dropped} event(s) dropped, {} of an unknown kind",
                    health.unknown_kinds
                );
                Ok((health, summary))
            })
        },
    ));
}
