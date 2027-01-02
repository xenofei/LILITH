//! The websocket `/ws`: its handshake, and the two sides of a client's connection.

use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::{SinkExt as _, StreamExt as _};
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;

use super::Shared;
use super::http::{Full, json_response, query_param};
use super::state::Client;

/// The websocket handshake. The client is registered before the 101 goes out, so an event
/// sent once the client's handshake has returned always reaches it.
pub(super) fn upgrade_ws(
    shared: &Arc<Shared>,
    req: &mut Request<Incoming>,
    query: &str,
) -> Response<Full> {
    let Some(key) = req
        .headers()
        .get("sec-websocket-key")
        .map(|k| k.as_bytes().to_vec())
    else {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"error": "not a websocket"}),
        );
    };
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
    let reply_tx;
    let features;
    let preview_metadata = Arc::new(AtomicBool::new(false));
    let serial = {
        let mut st = shared.lock();
        let client_id = query_param(query, "clientId")
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| st.mint_id());
        st.next_serial += 1;
        let serial = st.next_serial;
        let status = json!({"type": "status", "data": {
            "status": {"exec_info": {"queue_remaining": st.queue_remaining()}},
            "sid": client_id}});
        let _ = tx.send(Message::text(status.to_string()));
        st.clients.retain(|c| c.client_id != client_id);
        // Weak: a restart drops the client's sender, which must close its socket.
        reply_tx = tx.downgrade();
        features = server_features(st.generation);
        st.clients.push(Client {
            serial,
            client_id,
            tx,
            preview_metadata: Arc::clone(&preview_metadata),
        });
        serial
    };
    let on_upgrade = hyper::upgrade::on(req);
    let shared = Arc::clone(shared);
    tokio::spawn(async move {
        if let Ok(upgraded) = on_upgrade.await {
            let ws =
                WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, None).await;
            let (mut sink, mut stream) = ws.split();
            let reader = async {
                let mut first = true;
                while let Some(Ok(message)) = stream.next().await {
                    match message {
                        Message::Text(text) => {
                            let flags: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                            // Only a first message announces flags, and the server answers
                            // with its own (ComfyUI 0.42.1).
                            if first && flags["type"] == "feature_flags" {
                                if flags["data"]["supports_preview_metadata"] == true {
                                    preview_metadata.store(true, Ordering::SeqCst);
                                }
                                let reply = json!({"type": "feature_flags", "data": features});
                                if let Some(tx) = reply_tx.upgrade() {
                                    let _ = tx.send(Message::text(reply.to_string()));
                                }
                            }
                            first = false;
                        }
                        Message::Close(_) => break,
                        _ => {}
                    }
                }
            };
            let writer = async {
                while let Some(message) = rx.recv().await {
                    if sink.send(message).await.is_err() {
                        break;
                    }
                }
                let _ = sink.close().await;
            };
            futures_util::future::select(pin!(reader), pin!(writer)).await;
        }
        shared.lock().clients.retain(|c| c.serial != serial);
    });
    Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header("connection", "Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-accept", derive_accept_key(&key))
        .body(Full(None))
        .expect("a valid response")
}

/// The server's flags, in its `feature_flags` reply and as `GET /api/features`: ComfyUI 0.49.3's,
/// with its default 100 MB upload size and its asset catalogue off. `generation` counts the
/// fake's restarts: `server_boot_id` is new after each.
pub(super) fn server_features(generation: u64) -> Value {
    json!({
        "show_signin_button": false,
        "enable_telemetry": false,
        "partner_run_gate_enabled": true,
        "partner_node_token": true,
        "local_web_sso": true,
        "local_mcp_connect": false,
        "supports_preview_metadata": true,
        "supports_progress_text_metadata": true,
        "supports_model_type_tags": true,
        "max_upload_size": 100 * 1024 * 1024,
        "extension": {"manager": {"supports_v4": true}},
        "node_replacements": true,
        "assets": false,
        "server_boot_id": format!("{generation:032x}"),
        "deploy_to_cloud": false,
    })
}
