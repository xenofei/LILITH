//! The routes that take prompts in, list them and cancel them: `/prompt`, `/queue` and
//! `/api/jobs`.

use std::io;
use std::sync::Arc;

use hyper::{Response, StatusCode};
use serde_json::{Value, json};

use super::http::{Full, bad_request, is_canonical_uuid, json_response, query_param, respond};
use super::prompt::{Phase, Prompt};
use super::{FakeFailure, Shared, Stall};

pub(super) fn post_prompt(
    shared: &Arc<Shared>,
    body: Option<Value>,
) -> Result<Response<Full>, io::Error> {
    let Some(body) = body else {
        return Ok(bad_request("invalid_json", "The body is not JSON"));
    };
    let hook = shared.lock().on_prompt.clone();
    if let Some(hook) = hook {
        hook(&body);
    }
    let mut st = shared.lock();
    match st.fail_next.front() {
        Some((_, FakeFailure::Refuse503)) => {
            st.fail_next.pop_front();
            return Ok(json_response(
                StatusCode::SERVICE_UNAVAILABLE,
                &json!({"error": "the fake ComfyUI refused the prompt"}),
            ));
        }
        Some((_, FakeFailure::Reject400 { node_errors })) => {
            let mut answer = json!({"error": {"type": "prompt_outputs_failed_validation"}});
            if !node_errors.is_null() {
                answer["node_errors"] = node_errors.clone();
            }
            st.fail_next.pop_front();
            return Ok(json_response(StatusCode::BAD_REQUEST, &answer));
        }
        Some((_, FakeFailure::AcceptLate)) => {
            st.fail_next.pop_front();
            drop(st);
            let late = Arc::clone(shared);
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                let _ = accept(&late, &body);
            });
            return Err(io::Error::other(
                "the fake ComfyUI drops the connection before it accepts the prompt",
            ));
        }
        _ => {}
    }
    drop(st);
    let (id, number) = match accept(shared, &body) {
        Ok(accepted) => accepted,
        Err(refused) => return Ok(*refused),
    };
    let dropped = shared.lock().drop_after_accept;
    if dropped {
        return Err(io::Error::other(
            "the fake ComfyUI drops the connection after accepting the prompt",
        ));
    }
    Ok(json_response(
        StatusCode::OK,
        &json!({"prompt_id": id, "number": number, "node_errors": {}}),
    ))
}

/// Queues the prompt of a `POST /prompt` body: `(prompt id, number)`, or the 400 answer.
fn accept(shared: &Shared, body: &Value) -> Result<(String, u64), Box<Response<Full>>> {
    let mut st = shared.lock();
    let graph = match body.get("prompt") {
        Some(g @ Value::Object(_)) => g.clone(),
        _ => return Err(Box::new(bad_request("no_prompt", "No prompt provided"))),
    };
    let id = match body.get("prompt_id") {
        None | Some(Value::Null) => st.mint_id(),
        Some(Value::String(id)) if is_canonical_uuid(id) => id.clone(),
        Some(_) => {
            return Err(Box::new(bad_request(
                "invalid_prompt_id",
                "prompt_id must be a canonical lowercase UUID",
            )));
        }
    };
    let client_id = body
        .get("client_id")
        .and_then(Value::as_str)
        .map(String::from);
    let extra = body.get("extra_data").cloned().unwrap_or(json!({}));
    let mut prompt = Prompt::new(&mut st, id.clone(), graph, client_id, extra);
    prompt.held = st.hold;
    prompt.fail = match st.fail_next.front() {
        Some((_, f)) if !f.at_post() => st.fail_next.pop_front(),
        _ => None,
    };
    prompt.hold_after = st.hold_next.pop_front();
    let number = prompt.number;
    st.prompts.push(prompt);
    if st.running.is_none() {
        st.set_running(&id);
    } else {
        st.queue.push(id.clone());
    }
    st.broadcast_status();
    drop(st);
    shared.wake.notify_one();
    Ok((id, number))
}

/// [`FakeComfy::start_after_queue_read`](super::FakeComfy::start_after_queue_read): lets the
/// running prompt finish and waits until `id`, next in the queue, has started (at most 10 s).
pub(super) async fn start_now(shared: &Shared, id: &str) {
    {
        let mut st = shared.lock();
        if let Some(running) = st.running.clone()
            && let Some(p) = st.prompt_mut(&running)
        {
            p.held = false;
        }
    }
    shared.wake.notify_one();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    let started = |shared: &Shared| {
        shared
            .lock()
            .prompt(id)
            .is_none_or(|p| p.phase != Phase::Pending)
    };
    while !started(shared) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
}

/// `POST /queue {"delete": [ids], "clear": bool}`: each pending prompt named is taken out of the
/// queue and forgotten, `clear` empties the queue; a running prompt is never touched. 200 with
/// no body, whatever it did (ComfyUI 0.42.1).
pub(super) fn post_queue(shared: &Shared, body: Option<&Value>) -> Response<Full> {
    let mut st = shared.lock();
    if body.and_then(|b| b.get("clear")).and_then(Value::as_bool) == Some(true) {
        let pending = std::mem::take(&mut st.queue);
        st.prompts.retain(|p| !pending.contains(&p.id));
    }
    for id in body
        .and_then(|b| b.get("delete"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if st.queue.iter().any(|q| q == id) {
            st.queue.retain(|q| q != id);
            st.prompts.retain(|p| p.id != id);
        }
    }
    if body.and_then(|b| b.get("delete")).is_some() {
        match st.stall_after_delete.take() {
            Some(Stall::Refuse) => st.refuse_http = true,
            Some(Stall::Hang) => st.hang_http = true,
            None => {}
        }
    }
    st.broadcast_status();
    drop(st);
    shared.wake.notify_one();
    respond(StatusCode::OK, "text/plain", "")
}

/// `POST /api/jobs/{id}/cancel`: a pending prompt is dequeued and forgotten (it never reaches
/// `/history`, as in ComfyUI), a running one interrupted.
pub(super) fn cancel(shared: &Shared, id: &str) -> bool {
    let mut st = shared.lock();
    let Some(phase) = st.prompt(id).map(|p| p.phase) else {
        return false;
    };
    let cancelled = match phase {
        Phase::Pending if st.queue.iter().any(|q| q == id) => {
            st.queue.retain(|q| q != id);
            st.prompts.retain(|p| p.id != id);
            st.broadcast_status();
            true
        }
        Phase::Pending | Phase::Running => {
            if let Some(p) = st.prompt_mut(id) {
                p.cancel = true;
            }
            true
        }
        Phase::Completed | Phase::Failed | Phase::Cancelled => false,
    };
    drop(st);
    shared.wake.notify_one();
    cancelled
}

/// `POST /api/jobs/cancel {"job_ids": [...]}`: every id must be a canonical lowercase UUID
/// (else 400 naming them); each running or pending one is cancelled as by the per-job cancel,
/// and `{"cancelled": true}` says at least one was (ComfyUI 0.42.1).
pub(super) fn cancel_batch(shared: &Shared, bytes: &[u8]) -> Response<Full> {
    let Ok(body) = serde_json::from_slice::<Value>(bytes) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"error": "Request body must be valid JSON"}),
        );
    };
    let Some(ids) = body.get("job_ids").and_then(Value::as_array) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"error": "job_ids must be a list"}),
        );
    };
    let invalid: Vec<Value> = ids
        .iter()
        .filter(|id| !id.as_str().is_some_and(is_canonical_uuid))
        .map(|id| match id {
            Value::String(s) => Value::from(s.as_str()),
            other => Value::from(other.to_string()),
        })
        .collect();
    if !invalid.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"error": "job_ids contains invalid id(s)", "invalid_ids": invalid}),
        );
    }
    let mut cancelled = false;
    for id in ids.iter().filter_map(Value::as_str) {
        cancelled |= cancel(shared, id);
    }
    json_response(StatusCode::OK, &json!({"cancelled": cancelled}))
}

/// The `/api/jobs` statuses.
const JOB_STATUSES: [&str; 5] = ["pending", "in_progress", "completed", "failed", "cancelled"];

/// `GET /api/jobs`, or why its parameters are refused (a 400, as ComfyUI 0.42.1 answers a bad
/// `status`, `sort_by`, `sort_order`, `limit` or `offset`).
pub(super) fn list_jobs(shared: &Shared, query: &str) -> Result<Value, String> {
    let statuses: Option<Vec<String>> = query_param(query, "status").map(|s| {
        s.split(',')
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect()
    });
    let bad: Vec<String> = statuses
        .iter()
        .flatten()
        .filter(|s| !JOB_STATUSES.contains(&s.as_str()))
        .cloned()
        .collect();
    if !bad.is_empty() {
        return Err(format!(
            "Invalid status value(s): {}. Valid values: {}",
            bad.join(", "),
            JOB_STATUSES.join(", ")
        ));
    }
    let lower = |key: &str, default: &str| {
        query_param(query, key).map_or_else(|| default.to_string(), |s| s.to_lowercase())
    };
    let sort_by = lower("sort_by", "created_at");
    if !matches!(sort_by.as_str(), "created_at" | "execution_duration") {
        return Err("sort_by must be 'created_at' or 'execution_duration'".into());
    }
    let sort_order = lower("sort_order", "desc");
    if !matches!(sort_order.as_str(), "asc" | "desc") {
        return Err("sort_order must be 'asc' or 'desc'".into());
    }
    let limit = match query_param(query, "limit") {
        None => None,
        Some(l) => match l.trim().parse::<i64>() {
            Ok(n) if n > 0 => Some(usize::try_from(n).unwrap_or(usize::MAX)),
            Ok(_) => return Err("limit must be a positive integer".into()),
            Err(_) => return Err("limit must be an integer".into()),
        },
    };
    let offset = match query_param(query, "offset") {
        None => 0,
        Some(o) => match o.trim().parse::<i64>() {
            Ok(n) => usize::try_from(n).unwrap_or(0),
            Err(_) => return Err("offset must be an integer".into()),
        },
    };
    let st = shared.lock();
    let mut jobs: Vec<Value> = st
        .prompts
        .iter()
        .filter(|p| {
            statuses
                .as_ref()
                .is_none_or(|s| s.iter().any(|s| s == p.phase.as_str()))
        })
        .map(|p| p.job(false))
        .collect();
    if sort_order != "asc" {
        jobs.reverse();
    }
    let total = jobs.len();
    let page: Vec<Value> = jobs
        .into_iter()
        .skip(offset)
        .take(limit.unwrap_or(usize::MAX))
        .collect();
    let has_more = offset + page.len() < total;
    Ok(
        json!({"jobs": page, "pagination": {"offset": offset, "limit": limit, "total": total,
                                        "has_more": has_more}}),
    )
}
