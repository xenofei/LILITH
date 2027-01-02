//! The routes to the files in the fake's folder: `/view` and `/upload/image`.

use std::path::{Component, Path, PathBuf};

use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use serde_json::json;

use super::http::{Full, json_response, query_param, respond};

/// A relative path made only of normal components.
pub(super) fn safe_join(base: &Path, parts: &[&str]) -> Option<PathBuf> {
    let mut path = base.to_path_buf();
    for part in parts.iter().filter(|p| !p.is_empty()) {
        let rel = Path::new(part);
        if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
            return None;
        }
        path.push(rel);
    }
    Some(path)
}

/// `GET /view?filename=&subfolder=&type=`: a file from `<root>\<type>\<subfolder>`.
pub(super) fn view(root: &Path, query: &str) -> Response<Full> {
    let filename = query_param(query, "filename").unwrap_or_default();
    let subfolder = query_param(query, "subfolder").unwrap_or_default();
    let kind = query_param(query, "type").unwrap_or_else(|| "output".into());
    if !matches!(kind.as_str(), "output" | "input" | "temp") || filename.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"error": "bad view request"}),
        );
    }
    match safe_join(root, &[&kind, &subfolder, &filename]).map(std::fs::read) {
        Some(Ok(bytes)) => respond(StatusCode::OK, "image/png", bytes),
        _ => json_response(StatusCode::NOT_FOUND, &json!({"error": "not found"})),
    }
}

/// `POST /upload/image` (multipart): the `image` part is written to `<root>\input`.
pub(super) fn upload(root: &Path, req: &Request<Incoming>, body: &[u8]) -> Response<Full> {
    let boundary = req
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split("boundary=").nth(1))
        .map(|b| b.trim_matches('"').to_string());
    let Some(boundary) = boundary else {
        return json_response(StatusCode::BAD_REQUEST, &json!({"error": "not multipart"}));
    };
    let delimiter = format!("--{boundary}");
    let text_parts = split_bytes(body, delimiter.as_bytes());
    for part in text_parts {
        let Some(split) = find_bytes(part, b"\r\n\r\n") else {
            continue;
        };
        let headers = String::from_utf8_lossy(&part[..split]);
        let data = &part[split + 4..];
        let data = data.strip_suffix(b"\r\n").unwrap_or(data);
        if !headers.contains("name=\"image\"") {
            continue;
        }
        let Some(name) = headers
            .split("filename=\"")
            .nth(1)
            .and_then(|r| r.split('"').next())
        else {
            continue;
        };
        let Some(path) = safe_join(&root.join("input"), &[name]) else {
            return json_response(StatusCode::BAD_REQUEST, &json!({"error": "bad file name"}));
        };
        if std::fs::write(&path, data).is_err() {
            return json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"error": "write"}),
            );
        }
        return json_response(
            StatusCode::OK,
            &json!({"name": name, "subfolder": "", "type": "input"}),
        );
    }
    json_response(StatusCode::BAD_REQUEST, &json!({"error": "no image part"}))
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn split_bytes<'a>(hay: &'a [u8], delimiter: &[u8]) -> Vec<&'a [u8]> {
    let mut parts = Vec::new();
    let mut rest = hay;
    while let Some(at) = find_bytes(rest, delimiter) {
        parts.push(&rest[..at]);
        rest = &rest[at + delimiter.len()..];
    }
    parts.push(rest);
    parts
}
