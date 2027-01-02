//! The errors of a prompt job: ComfyUI's own text kept as untrusted detail of a bounded size, and
//! what counts as out of memory.

use lil_protocol::{CodeSpec, Detail, ErrorBody, codes};
use serde_json::{Value, json};

use super::quoted::written;
use crate::engines::comfyui::client::ComfyError;
use crate::jobs::{JobCtx, JobFailure};

/// The most bytes of engine text an error's detail holds.
pub const MAX_DETAIL_BYTES: usize = 2048;
/// The most node errors a rejected prompt's detail lists.
pub const MAX_NODE_ERRORS: usize = 20;

/// ComfyUI's own tip, added to the message of every out of memory it recognises.
const COMFY_OOM_TIP: &str = "This error means you ran out of memory on your GPU.";

/// CUDA out of memory (Appendix F; plan 4a ruling, 2026-10-24): `exception_type` contains
/// `OutOfMemoryError`, or the message contains `CUDA out of memory` or ComfyUI's own tip, or
/// `exception_type` contains `AcceleratorError` and the message contains `out of memory`, as
/// ComfyUI 0.42's `is_oom` counts them.
pub fn is_oom(exception_type: &str, message: &str) -> bool {
    exception_type.contains("OutOfMemoryError")
        || message.contains("CUDA out of memory")
        || message.contains(COMFY_OOM_TIP)
        || (exception_type.contains("AcceleratorError") && message.contains("out of memory"))
}

/// `s` cut to at most `max` bytes, on a character boundary.
fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// The detail of a `POST /prompt` answered `400` (Appendix F): with `node_errors`, compact JSON
/// of up to [`MAX_NODE_ERRORS`] entries `{node_id, class_type, input, message}`, one per error,
/// whole entries only, at most [`MAX_DETAIL_BYTES`]; otherwise the body cut at that size.
pub fn rejection_detail(body: &str) -> String {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let nodes = parsed
        .as_ref()
        .and_then(|v| v.get("node_errors"))
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty());
    let Some(nodes) = nodes else {
        return cut(body, MAX_DETAIL_BYTES).to_string();
    };
    let text_of = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").to_string();
    let mut entries: Vec<Value> = Vec::new();
    let mut text = "[]".to_string();
    'nodes: for (node_id, node) in nodes {
        let class_type = text_of(node.get("class_type"));
        for error in node
            .get("errors")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if entries.len() == MAX_NODE_ERRORS {
                break 'nodes;
            }
            entries.push(json!({
                "node_id": node_id,
                "class_type": class_type,
                "input": text_of(error.get("extra_info").and_then(|e| e.get("input_name"))),
                "message": text_of(error.get("message")),
            }));
            let next = serde_json::to_string(&entries).expect("JSON values serialise");
            if next.len() > MAX_DETAIL_BYTES {
                entries.pop();
                break 'nodes;
            }
            text = next;
        }
    }
    text
}

pub(super) fn error(spec: &CodeSpec, message: impl Into<String>, job: &JobCtx) -> ErrorBody {
    ErrorBody::new(spec, message, job.trace_id.clone())
}

/// Untrusted detail from a process's last output lines (ComfyUI's at a failed start, comfy-cli's
/// at a failed install; ARCH-060), held to the same [`MAX_DETAIL_BYTES`] as every other engine
/// text, since it lands in the jobs row, its log line and every `job:` event: the newest whole
/// lines that fit, joined by `\n` (the error is usually last), or the end of the last line when
/// that alone is longer. `None` for no output.
pub(crate) fn output_tail_detail(lines: &[String]) -> Option<Detail> {
    let last = lines.last()?;
    let mut used = 0;
    let mut first = lines.len();
    for (i, line) in lines.iter().enumerate().rev() {
        let len = line.len() + usize::from(i + 1 < lines.len());
        if used + len > MAX_DETAIL_BYTES {
            break;
        }
        used += len;
        first = i;
    }
    let text = if first == lines.len() {
        let mut start = last.len() - MAX_DETAIL_BYTES;
        while !last.is_char_boundary(start) {
            start += 1;
        }
        last[start..].to_string()
    } else {
        lines[first..].join("\n")
    };
    Some(Detail {
        text,
        untrusted: true,
    })
}

/// `e` with `text` (an engine's or the outside world's, ARCH-060) as untrusted detail.
pub(super) fn untrusted(mut e: ErrorBody, text: &str) -> ErrorBody {
    e.detail = Some(Detail {
        text: cut(text, MAX_DETAIL_BYTES).to_string(),
        untrusted: true,
    });
    e
}

/// What stands in an error for a text of the graph.
const HIDDEN: &str = "[a text of the workflow]";

/// ComfyUI's `text` without the texts of `graph` that it quotes: a prompt is private, and an error
/// goes into events, logs and Diagnostics. A text is an input that holds white space, or whose name
/// says it is one; a file's name (`ckpt_name`) and a choice (`euler`) stay readable. Hide them
/// before the text is cut, or half of one may stay.
pub(super) fn without_texts(text: &str, graph: &Value) -> String {
    let nodes = graph.as_object().into_iter().flat_map(|n| n.values());
    let inputs = nodes.filter_map(|n| n["inputs"].as_object()).flatten();
    let mut private: Vec<String> = inputs
        .filter(|(name, _)| !name.contains("name"))
        .filter_map(|(name, value)| Some((name, value.as_str()?.trim())))
        .filter(|(name, value)| {
            let named = name.contains("text") || name.contains("prompt");
            value.len() > 2 && (named || value.contains(char::is_whitespace))
        })
        .flat_map(|(_, value)| written(value))
        .collect();
    // One text may hold another.
    private.sort_by_key(|value| std::cmp::Reverse(value.len()));
    if let Ok(mut body) = serde_json::from_str(text) {
        hide_in(&mut body, &private);
        return body.to_string();
    }
    hide(text, &private)
}

fn hide(text: &str, private: &[String]) -> String {
    let hidden = |clean: String, value: &String| clean.replace(value, HIDDEN);
    private.iter().fold(text.to_string(), hidden)
}

/// [`hide`] in every text of a JSON value.
fn hide_in(value: &mut Value, private: &[String]) {
    match value {
        Value::String(text) => *text = hide(text, private),
        Value::Array(items) => items.iter_mut().for_each(|v| hide_in(v, private)),
        Value::Object(items) => items.values_mut().for_each(|v| hide_in(v, private)),
        _ => {}
    }
}

/// The failure of a request to ComfyUI that didn't answer: retried with backoff. What it
/// said is detail, untrusted.
pub(super) fn unreachable(e: &ComfyError, job: &JobCtx) -> JobFailure {
    JobFailure::Retryable(untrusted(
        error(
            &codes::COMFYUI_UNREACHABLE,
            "ComfyUI did not answer the job's request.",
            job,
        ),
        &e.to_string(),
    ))
}

/// The job stops because the core is stopping (the shutdown step ran): interrupted.
pub(super) fn stopping(job: &JobCtx) -> JobFailure {
    JobFailure::Interrupted {
        error: error(
            &codes::COMFYUI_UNREACHABLE,
            "The core stopped before the prompt was sent.",
            job,
        ),
        salvaged: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failed start's or install's output tail is held to the same 2,048 bytes as every other
    /// engine text: the newest whole lines, or the end of a longer last line.
    #[test] // spec: ARCH-060
    fn output_tails_keep_the_newest_lines_within_2048_bytes() {
        assert_eq!(output_tail_detail(&[]), None);
        let lines: Vec<String> = (0..60)
            .map(|i| format!("{i:02}{}", "x".repeat(98)))
            .collect();
        let detail = output_tail_detail(&lines).unwrap();
        assert!(detail.untrusted);
        assert!(
            detail.text.len() <= MAX_DETAIL_BYTES,
            "{}",
            detail.text.len()
        );
        assert_eq!(
            detail.text,
            lines[40..].join("\n"),
            "the newest 20 whole lines"
        );
        let long = vec![
            "first".to_string(),
            format!("é{}end", "y".repeat(16 * 1024)),
        ];
        let detail = output_tail_detail(&long).unwrap();
        assert!(detail.text.len() <= MAX_DETAIL_BYTES && detail.text.ends_with("end"));
    }

    #[test] // spec: ARCH-072
    fn out_of_memory_is_recognised_by_type_or_message() {
        assert!(is_oom("torch.OutOfMemoryError", "anything"));
        assert!(is_oom(
            "RuntimeError",
            "CUDA out of memory. Tried to allocate"
        ));
        assert!(!is_oom("RuntimeError", "out of memory"));
        // ComfyUI's own tip, and its AcceleratorError form (plan 4a ruling, 2026-10-24).
        assert!(is_oom(
            "RuntimeError",
            "CUDA error: out of memory\n\nThis error means you ran out of memory on your GPU."
        ));
        assert!(is_oom(
            "torch.AcceleratorError",
            "CUDA error: out of memory"
        ));
        assert!(!is_oom(
            "torch.AcceleratorError",
            "CUDA error: illegal address"
        ));
    }

    #[test] // spec: ARCH-060, QA-084
    fn a_text_of_the_graph_is_hidden() {
        let graph = json!({
            "1": {"inputs": {"text": "a \"red\" cube, café", "clip": ["4", 0]}},
            "2": {"inputs": {"text": "cube"}},
            "3": {"inputs": {"note": "a red cube\non a table", "seed": 7, "sampler_name": "euler"}},
            "4": {"inputs": {"ckpt_name": "my model.safetensors", "text": ""}},
        });
        for (said, left) in [
            (
                "bad: a \"red\" cube, café!",
                "bad: [a text of the workflow]!",
            ),
            ("no 'cube' here", "no '[a text of the workflow]' here"),
            (
                r"repr 'a red cube\non a table'",
                "repr '[a text of the workflow]'",
            ),
            (
                r#"{"error":"a \"red\" cube, caf\u00e9"}"#,
                r#"{"error":"[a text of the workflow]"}"#,
            ),
            (
                "euler can't use my model.safetensors",
                "euler can't use my model.safetensors",
            ),
        ] {
            assert_eq!(without_texts(said, &graph), left);
        }
        assert_eq!(without_texts("as it is", &Value::Null), "as it is");
    }

    /// Python 3 writes a text into a message with `repr` or `json.dumps`, as these are, and the
    /// message may stand in JSON.
    #[test] // spec: ARCH-060, QA-084
    fn a_text_is_hidden_however_it_is_written() {
        for (text, repr, dumps) in [
            (
                "a \"stop\" sign\nat night",
                r#"'a "stop" sign\nat night'"#,
                r#""a \"stop\" sign\nat night""#,
            ),
            (
                "it's a \"stop\"\tsign",
                r#"'it\'s a "stop"\tsign'"#,
                r#""it's a \"stop\"\tsign""#,
            ),
            (r"a C:\ prompt", r"'a C:\\ prompt'", r#""a C:\\ prompt""#),
            (
                "a cup\u{a0}of café",
                r"'a cup\xa0of café'",
                r#""a cup\u00a0of caf\u00e9""#,
            ),
            // An emoji joined of two, and one with tags.
            (
                "a \u{1f469}\u{200d}\u{1f4bb} at a desk",
                "'a \u{1f469}\\u200d\u{1f4bb} at a desk'",
                r#""a \ud83d\udc69\u200d\ud83d\udcbb at a desk""#,
            ),
            (
                "a \u{1f3f4}\u{e0067}\u{e007f} flag",
                "'a \u{1f3f4}\\U000e0067\\U000e007f flag'",
                r#""a \ud83c\udff4\udb40\udc67\udb40\udc7f flag""#,
            ),
            (
                "a\u{7}b \u{7f} end",
                r"'a\x07b \x7f end'",
                r#""a\u0007b \u007f end""#,
            ),
        ] {
            let graph = json!({"1": {"inputs": {"text": text}}});
            let hidden = format!("KeyError: '{HIDDEN}'");
            let said = format!("KeyError: {repr}");
            assert_eq!(without_texts(&said, &graph), hidden);
            let body = json!({"error": {"message": said}}).to_string();
            let left = json!({"error": {"message": hidden}}).to_string();
            assert_eq!(without_texts(&body, &graph), left);
            let said = format!("no such text: {dumps}");
            let hidden = format!("no such text: \"{HIDDEN}\"");
            assert_eq!(without_texts(&said, &graph), hidden);
        }
    }

    #[test] // spec: ARCH-060
    fn rejection_detail_keeps_whole_entries_within_2048_bytes() {
        let body =
            |nodes: Vec<(String, String)>| {
                let map: serde_json::Map<String, Value> = nodes
                .into_iter()
                .map(|(id, msg)| {
                    (id, json!({"class_type": "KSampler", "errors": [{"type": "t", "message": msg,
                        "extra_info": {"input_name": "seed"}}]}))
                })
                .collect();
                json!({"error": {"type": "prompt_outputs_failed_validation"}, "node_errors": map})
                    .to_string()
            };
        let many = rejection_detail(&body(
            (1..=25).map(|i| (i.to_string(), "m".into())).collect(),
        ));
        assert_eq!(serde_json::from_str::<Vec<Value>>(&many).unwrap().len(), 20);
        let big = "x".repeat(900);
        let three = rejection_detail(&body(
            (1..=3).map(|i| (i.to_string(), big.clone())).collect(),
        ));
        assert!(three.len() <= MAX_DETAIL_BYTES, "{}", three.len());
        assert_eq!(serde_json::from_str::<Vec<Value>>(&three).unwrap().len(), 2);
        // No node errors: the body itself, cut on a character boundary.
        let plain = format!("{{\"error\": \"{}\"}}", "é".repeat(2000));
        let cut_text = rejection_detail(&plain);
        assert!(cut_text.len() <= MAX_DETAIL_BYTES && plain.starts_with(&cut_text));
    }
}
