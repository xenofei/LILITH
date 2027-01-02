//! The HTTP side: connections, answers, and which route answers a request.

use std::convert::Infallible;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Map, Value, json};

use super::files::{upload, view};
use super::prompt::Prompt;
use super::queue::{cancel, cancel_batch, list_jobs, post_prompt, post_queue, start_now};
use super::websocket::{server_features, upgrade_ws};
use super::{FakeRequest, Shared};

/// A whole response body.
pub(super) struct Full(pub(super) Option<Bytes>);

impl Full {
    fn new(bytes: impl Into<Bytes>) -> Full {
        Full(Some(bytes.into()))
    }
}

impl Body for Full {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        Poll::Ready(self.get_mut().0.take().map(|b| Ok(Frame::data(b))))
    }

    fn is_end_stream(&self) -> bool {
        self.0.is_none()
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.0.as_ref().map_or(0, |b| b.len() as u64))
    }
}

pub(super) fn respond(
    status: StatusCode,
    content_type: &str,
    body: impl Into<Bytes>,
) -> Response<Full> {
    Response::builder()
        .status(status)
        .header("content-type", content_type)
        .body(Full::new(body))
        .expect("a valid response")
}

pub(super) fn json_response(status: StatusCode, v: &Value) -> Response<Full> {
    respond(status, "application/json", v.to_string())
}

pub(super) async fn accept_loop(listener: tokio::net::TcpListener, shared: Arc<Shared>) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        let shared = Arc::clone(&shared);
        tokio::spawn(async move {
            let service = service_fn(move |req| handle(Arc::clone(&shared), req));
            let _ = http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .with_upgrades()
                .await;
        });
    }
}

async fn read_body(body: &mut Incoming) -> Vec<u8> {
    let mut bytes = Vec::new();
    while let Some(frame) = std::future::poll_fn(|cx| Pin::new(&mut *body).poll_frame(cx)).await {
        let Ok(frame) = frame else { break };
        if let Ok(data) = frame.into_data() {
            bytes.extend_from_slice(&data);
        }
    }
    bytes
}

/// One request. An `Err` closes the connection without a response
/// ([`FakeComfy::drop_after_accept`](super::FakeComfy::drop_after_accept)).
async fn handle(
    shared: Arc<Shared>,
    mut req: Request<Incoming>,
) -> Result<Response<Full>, io::Error> {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let bytes = read_body(req.body_mut()).await;
    let body: Option<Value> = serde_json::from_slice(&bytes).ok();
    shared.lock().requests.push(FakeRequest {
        method: method.to_string(),
        path: path.clone(),
        query: query.clone(),
        body: body.clone(),
    });
    // ComfyUI serves every route under `/api` too; its jobs routes live only there.
    let route = match path.strip_prefix("/api") {
        Some(rest) if rest.starts_with('/') && !rest.starts_with("/jobs") => rest,
        _ => path.as_str(),
    };
    let segments: Vec<&str> = route.trim_start_matches('/').split('/').collect();
    if shared.lock().refuse_http && segments.as_slice() != ["ws"] {
        return Ok(json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"error": "the fake ComfyUI is not answering"}),
        ));
    }
    while segments.as_slice() != ["ws"] {
        let released = shared.hang.notified();
        if !shared.lock().hangs(&path) {
            break;
        }
        released.await;
    }
    let response = match (&method, segments.as_slice()) {
        (&Method::GET, ["ws"]) if shared.lock().refuse_ws => json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"error": "the fake ComfyUI takes no websocket"}),
        ),
        (&Method::GET, ["ws"]) => upgrade_ws(&shared, &mut req, &query),
        (&Method::GET, ["system_stats"]) => {
            let argv = shared
                .lock()
                .argv
                .clone()
                .unwrap_or_else(|| vec!["main.py".to_string()]);
            json_response(StatusCode::OK, &system_stats(&argv))
        }
        (&Method::POST, ["prompt"]) => return post_prompt(&shared, body),
        (&Method::GET, ["queue"]) => {
            let (answer, start) = {
                let mut st = shared.lock();
                let entry = |id: &String| st.prompt(id).map(Prompt::queue_entry);
                let running: Vec<Value> = st.running.iter().filter_map(entry).collect();
                let pending: Vec<Value> = st.queue.iter().filter_map(entry).collect();
                let answer = json!({"queue_running": running, "queue_pending": pending});
                // Only the bare `/queue` (the outside-jobs poll reads `/api/queue`).
                let next = st.queue.first().cloned().filter(|_| path == "/queue");
                let start = st.start_after_read.take_if(|id| next.as_ref() == Some(id));
                (answer, start)
            };
            if let Some(id) = start {
                start_now(&shared, &id).await;
            }
            json_response(StatusCode::OK, &answer)
        }
        (&Method::POST, ["queue"]) => post_queue(&shared, body.as_ref()),
        (&Method::GET, ["api", "jobs"]) => match list_jobs(&shared, &query) {
            Ok(list) => json_response(StatusCode::OK, &list),
            Err(why) => json_response(StatusCode::BAD_REQUEST, &json!({"error": why})),
        },
        (&Method::POST, ["api", "jobs", "cancel"]) => cancel_batch(&shared, &bytes),
        (&Method::GET, ["api", "jobs", id]) => {
            let st = shared.lock();
            // ComfyUI knows a finished job from its history.
            let found = st
                .prompt(id)
                .filter(|p| !p.finished() || st.in_history(id).is_some());
            match found {
                Some(p) => {
                    let mut job = p.job(true);
                    if let (true, Some(fields)) = (p.finished(), job.as_object_mut()) {
                        fields.extend(st.job_extra.clone());
                        fields.retain(|_, v| !v.is_null());
                    }
                    json_response(StatusCode::OK, &job)
                }
                None => json_response(StatusCode::NOT_FOUND, &json!({"error": "Job not found"})),
            }
        }
        (&Method::POST, ["api", "jobs", id, "cancel"]) => {
            let cancelled = cancel(&shared, id);
            json_response(StatusCode::OK, &json!({"cancelled": cancelled}))
        }
        (&Method::GET, ["history"]) => {
            let st = shared.lock();
            let all: Map<String, Value> = st
                .prompts
                .iter()
                .filter(|p| st.in_history(&p.id).is_some())
                .map(|p| (p.id.clone(), p.history()))
                .collect();
            json_response(StatusCode::OK, &Value::Object(all))
        }
        (&Method::GET, ["history", id]) => {
            let st = shared.lock();
            let one: Map<String, Value> = st
                .in_history(id)
                .map(|p| (p.id.clone(), p.history()))
                .into_iter()
                .collect();
            json_response(StatusCode::OK, &Value::Object(one))
        }
        (&Method::GET, ["view"]) => view(&shared.root, &query),
        (&Method::POST, ["upload", "image"]) => {
            loop {
                let released = shared.uploads.notified();
                if !shared.lock().hold_uploads {
                    break;
                }
                released.await;
            }
            upload(&shared.root, &req, &bytes)
        }
        (&Method::POST, ["interrupt"]) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"error": "the fake ComfyUI refuses a bare /interrupt"}),
        ),
        (&Method::POST, ["free"]) => json_response(StatusCode::OK, &json!({})),
        (&Method::GET, ["object_info"]) => {
            json_response(StatusCode::OK, &shared.lock().object_info.clone())
        }
        (&Method::GET, ["object_info", class]) => {
            let info = shared.lock().object_info.get(*class).cloned();
            let mut one = Map::new();
            if let Some(info) = info {
                one.insert((*class).to_string(), info);
            }
            json_response(StatusCode::OK, &Value::Object(one))
        }
        (&Method::GET, ["node_replacements"]) => json_response(StatusCode::OK, &json!({})),
        (&Method::GET, ["features"]) => {
            let (status, body) = {
                let st = shared.lock();
                let set = st.features.clone();
                set.unwrap_or_else(|| (200, server_features(st.generation).to_string()))
            };
            respond(
                StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                "application/json",
                body,
            )
        }
        _ => json_response(StatusCode::NOT_FOUND, &json!({"error": "not found"})),
    };
    Ok(response)
}

pub(super) fn bad_request(kind: &str, message: &str) -> Response<Full> {
    json_response(
        StatusCode::BAD_REQUEST,
        &json!({"error": {"type": kind, "message": message, "details": "", "extra_info": {}},
                "node_errors": {}}),
    )
}

/// A canonical lowercase hyphenated UUID, as `POST /prompt` requires of `prompt_id`.
pub(super) fn is_canonical_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
}

/// A query parameter, percent-decoded.
pub(super) fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (percent_decode(k) == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                match std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
                {
                    Some(b) => {
                        out.push(b);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn system_stats(argv: &[String]) -> Value {
    json!({
        "system": {
            "os": "nt",
            "ram_total": 34_359_738_368_u64,
            "ram_free": 17_179_869_184_u64,
            "comfyui_version": "0.49.3",
            "required_frontend_version": "1.0.0",
            "python_version": "3.12.0 (fake)",
            "pytorch_version": "2.11.0+cu130",
            "embedded_python": false,
            "argv": argv,
        },
        "devices": [{
            "name": "cuda:0 Fake GPU : cudaMallocAsync",
            "type": "cuda",
            "index": 0,
            "vram_total": 17_179_869_184_u64,
            "vram_free": 16_106_127_360_u64,
            "torch_vram_total": 0,
            "torch_vram_free": 0,
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: QA-066
    fn query_params_are_percent_decoded() {
        let q = "filename=lil_a%20b_00001_.png&subfolder=&type=output&x=%zz";
        assert_eq!(
            query_param(q, "filename").as_deref(),
            Some("lil_a b_00001_.png")
        );
        assert_eq!(query_param(q, "subfolder").as_deref(), Some(""));
        assert_eq!(query_param(q, "x").as_deref(), Some("%zz"));
        assert_eq!(query_param(q, "missing"), None);
        assert!(is_canonical_uuid("0f1e2d3c-4b5a-4968-8776-655443322110"));
        assert!(!is_canonical_uuid("0F1E2D3C-4B5A-4968-8776-655443322110"));
        assert!(!is_canonical_uuid("0f1e2d3c4b5a49688776655443322110"));
    }
}
