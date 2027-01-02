//! What a prompt job is given: its arguments and spec, its estimate key, the filename prefix its
//! outputs get, and the nodes that `all_cached` judges.

use std::collections::HashSet;
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::Value;

use super::PROMPT_KIND;
use crate::jobs::{EngineKind, JobId, JobSpec, Lane, Priority};

/// `extra_data.preview_method` unless the arguments say otherwise (CORE-130).
pub const DEFAULT_PREVIEW_METHOD: &str = "taesd";
/// The `expected_secs` of a prompt whose submitter gives none (the watchdog's yardstick).
pub const DEFAULT_EXPECTED_SECS: u32 = 300;
/// The `expected_output_bytes` [`prompt_spec`] sets (the disk preflight's estimate); a caller
/// that knows better sets the field itself.
pub const DEFAULT_EXPECTED_OUTPUT_BYTES: u64 = 256 * 1024 * 1024;

/// One input file of a prompt.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PromptInput {
    /// The node id in the graph.
    pub node: String,
    /// The input name, set to the upload's name.
    pub input: String,
    /// The file: an absolute path inside the job's workspace or its cache folder.
    pub path: PathBuf,
    /// The SHA-256 the file has to have when it is sent, for a job of the core's own that has
    /// looked at it before: a file that is gone or another one by then is `ref.hash_mismatch`.
    #[serde(skip)]
    pub sha256: Option<String>,
}

/// The job's arguments.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PromptArgs {
    /// The API-format graph.
    pub graph: Value,
    #[serde(default)]
    pub preview_method: Option<String>,
    #[serde(default)]
    pub inputs: Vec<PromptInput>,
}

/// The inputs a `comfy.prompt` estimate key leaves out of its graph (Appendix G): the ones
/// that change each run, and the free text, neither of which changes the work.
const UNKEYED_INPUTS: [&str; 8] = [
    "seed",
    "noise_seed",
    "filename_prefix",
    "text",
    "text_g",
    "text_l",
    "prompt",
    "negative",
];

/// The estimate key of an API-format `graph` (CORE-161; Appendix G, plan 4a ruling
/// 2026-10-24): the first 16 hex of SHA-256 over its canonical JSON (keys sorted, no
/// whitespace) without each node's `_meta`, every input named in [`UNKEYED_INPUTS`], and every
/// string input of a node whose `class_type` contains `TextEncode`. Model names, sizes and
/// numbers stay in.
pub fn comfy_estimate_key(graph: &Value) -> String {
    let mut graph = graph.clone();
    if let Some(nodes) = graph.as_object_mut() {
        for node in nodes.values_mut() {
            let Some(node) = node.as_object_mut() else {
                continue;
            };
            lil_schema::remove_key(node, "_meta");
            let encoder = node
                .get("class_type")
                .and_then(Value::as_str)
                .is_some_and(|c| c.contains("TextEncode"));
            if let Some(inputs) = node.get_mut("inputs").and_then(Value::as_object_mut) {
                for name in UNKEYED_INPUTS {
                    lil_schema::remove_key(inputs, name);
                }
                if encoder {
                    let text: Vec<String> = inputs
                        .iter()
                        .filter(|(_, v)| v.is_string())
                        .map(|(k, _)| k.clone())
                        .collect();
                    for name in text {
                        lil_schema::remove_key(inputs, &name);
                    }
                }
            }
        }
    }
    let mut key = lil_protocol::args_hash(&graph);
    key.truncate(16);
    key
}

/// The `JobSpec` of a `comfy.prompt` job with `args` (`{graph, preview_method?, inputs?}`).
pub fn prompt_spec(
    args: Value,
    priority: Priority,
    module: &str,
    project: Option<String>,
    expected_secs: u32,
) -> JobSpec {
    JobSpec {
        kind: PROMPT_KIND,
        lane: Lane::GpuHeavy,
        priority,
        module: module.to_string(),
        args,
        project,
        asset_id: None,
        doc_id: None,
        expected_secs,
        expected_output_bytes: DEFAULT_EXPECTED_OUTPUT_BYTES,
        vram_need_mib: None,
        engine: Some(EngineKind::ComfyUi),
        group: None,
        external_side_effects: false,
    }
}

/// Sets every `SaveImage`-type node's `filename_prefix` (every node with a `filename_prefix`
/// input, a string or a link to another node) to the job's prefix and returns it:
/// `lil_<first 16 hex of the job id>_` (CORE-130).
pub fn prefix_outputs(graph: &mut Value, job: &JobId) -> String {
    let prefix = job_prefix(job);
    if let Some(nodes) = graph.as_object_mut() {
        for node in nodes.values_mut() {
            if let Some(slot) = node
                .get_mut("inputs")
                .and_then(|i| i.get_mut("filename_prefix"))
            {
                *slot = Value::from(prefix.as_str());
            }
        }
    }
    prefix
}

/// The nodes `all_cached` judges (CORE-117; Appendix G, plan 4a ruling, 2026-10-24): every
/// node ComfyUI executes, which is the graph's output nodes and their ancestors through its
/// `[node_id, slot]` links, except the nodes whose `filename_prefix` the suite sets
/// ([`prefix_outputs`]): only the suite's own prefix (part of the cache key) makes those run
/// again. An output node without that input (a sampler marked `output_node`, a preview) is
/// judged like any other, and a node with no path to an output is left out. Output nodes are
/// those whose class `object_info` marks `output_node`; for a class it doesn't list (or no
/// `object_info`), a node with a `filename_prefix` input.
///
/// The limit (plan 4a): the nodes left out are not looked at, so a run that changes only what
/// such a node saves (a Save node's quality, fps or format) is still `all_cached`, though it
/// wrote a new, different file. `all_cached` therefore means "every judged node was reused",
/// never "nothing changed", and the words shown for it (`NOTHING_CHANGED`) say only that.
pub fn judged_nodes(graph: &Value, object_info: Option<&Value>) -> HashSet<String> {
    let Some(nodes) = graph.as_object() else {
        return HashSet::new();
    };
    let prefixed = |n: &Value| {
        n.get("inputs")
            .and_then(|i| i.get("filename_prefix"))
            .is_some()
    };
    let output = |n: &Value| {
        let class = n
            .get("class_type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match object_info.and_then(|o| o.get(class)) {
            Some(info) => info.get("output_node").and_then(Value::as_bool) == Some(true),
            None => prefixed(n),
        }
    };
    let mut todo: Vec<&str> = nodes
        .iter()
        .filter(|(_, n)| output(n))
        .map(|(id, _)| id.as_str())
        .collect();
    let mut executed: HashSet<&str> = todo.iter().copied().collect();
    while let Some(id) = todo.pop() {
        let inputs = nodes
            .get(id)
            .and_then(|n| n.get("inputs"))
            .and_then(Value::as_object);
        // A linked `filename_prefix` is replaced by the suite's own string before the POST,
        // so what it links to never runs.
        let links = inputs
            .into_iter()
            .flatten()
            .filter(|(name, _)| name.as_str() != "filename_prefix")
            .map(|(_, link)| link);
        for link in links {
            let Some([from, slot]) = link.as_array().map(Vec::as_slice) else {
                continue;
            };
            let (Some(from), true) = (from.as_str(), slot.is_u64()) else {
                continue;
            };
            if nodes.contains_key(from) && executed.insert(from) {
                todo.push(from);
            }
        }
    }
    executed
        .into_iter()
        .filter(|id| !prefixed(&nodes[*id]))
        .map(str::to_string)
        .collect()
}

/// `lil_<first 16 hex of the job id>_`.
pub(crate) fn job_prefix(job: &JobId) -> String {
    let hex = job.as_str().strip_prefix("j_").unwrap_or(job.as_str());
    format!("lil_{}_", &hex[..hex.len().min(16)])
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn set(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| (*s).to_string()).collect()
    }

    /// Every node ComfyUI executes is judged (CORE-117; Appendix G), an output node without a
    /// `filename_prefix` included; only the nodes whose prefix the suite sets, and nodes with no
    /// path to an output, are left out.
    #[test] // spec: CORE-117
    fn judged_nodes_are_the_executed_ones_but_the_prefixed() {
        let graph = json!({
            "1": {"class_type": "Loader", "inputs": {}},
            "2": {"class_type": "Sampler", "inputs": {"model": ["1", 0], "seed": 7, "save_prefix": "x"}},
            "3": {"class_type": "SaveImage", "inputs": {"images": ["2", 0], "filename_prefix": "p"}},
            "4": {"class_type": "Preview", "inputs": {"images": ["2", 0]}},
            "5": {"class_type": "Loader", "inputs": {}},
            "6": {"class_type": "Unlisted", "inputs": {"images": ["2", 0], "filename_prefix": "p"}},
            "7": {"class_type": "SaveImage", "inputs": {"images": ["2", 0], "filename_prefix": ["8", 0]}},
            "8": {"class_type": "StringConcat", "inputs": {}},
        });
        let info = json!({
            "Loader": {"output_node": false},
            "Sampler": {"output_node": true},
            "SaveImage": {"output_node": true},
            "Preview": {"output_node": true},
        });
        // The sampler and the preview are output nodes without a prefix: judged. The Save
        // and the unlisted prefixed node may re-run; loader 5 is used by nothing; string 8 only
        // feeds a `filename_prefix`, which the suite replaces, so it never runs.
        assert_eq!(judged_nodes(&graph, Some(&info)), set(&["1", "2", "4"]));
        // Without object_info only the prefixed nodes are outputs: what they need is judged.
        assert_eq!(judged_nodes(&graph, None), set(&["1", "2"]));
        assert!(judged_nodes(&json!([]), None).is_empty());
    }

    #[test] // spec: CORE-130
    fn every_save_node_gets_the_job_prefix() {
        let mut graph = json!({
            "1": {"class_type": "EmptyImage", "inputs": {"width": 8}},
            "2": {"class_type": "SaveImage", "inputs": {"filename_prefix": "ComfyUI"}},
            "3": {"class_type": "SaveAnimatedWEBP", "inputs": {"filename_prefix": "x/y"}},
            "4": {"class_type": "SaveImage", "inputs": {"filename_prefix": ["5", 0]}},
        });
        let prefix = prefix_outputs(&mut graph, &JobId("j_0123456789abcdef".into()));
        assert_eq!(prefix, "lil_0123456789abcdef_");
        // A linked prefix is replaced too: every output carries the job's prefix.
        for node in ["2", "3", "4"] {
            assert_eq!(graph[node]["inputs"]["filename_prefix"], prefix.as_str());
        }
        assert_eq!(graph["1"]["inputs"], json!({"width": 8}));
    }
}
