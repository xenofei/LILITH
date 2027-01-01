//! The generation facts of a ComfyUI API-format `prompt` (CORE-179, ARCH-060; Appendix H
//! "ComfyUI inbox"): the prompt, negative prompt, model and seed, read from untrusted text
//! within fixed limits.
//!
//! The text is the JSON of a ComfyUI API graph: an object of nodes by id, each
//! `{class_type, inputs}`, where an input that is a `[node id, output index]` pair is a link.
//! It is refused when it isn't JSON, nests deeper than [`MAX_DEPTH`], or holds more than
//! [`MAX_NODES`] nodes. A node counts by its `class_type` prefix (Appendix H's "…-class
//! node"), and the first such node wins, with the graph's keys in order and numeric keys
//! compared as numbers:
//! - the sampler is the first `KSampler…` or `SamplerCustom…` node; `KSamplerSelect` only names
//!   a method and is none;
//! - `seed`: the sampler's `seed`, else its `noise_seed`, else the `noise_seed` of the node its
//!   `noise` links to (a whole number from 0 to 2^64 - 1, as ComfyUI's samplers take; a negative
//!   or fractional one is left out);
//! - `prompt` and `negative`: the text of the first text node that the sampler's `positive` and
//!   `negative` links reach, walking links depth first, each node at most once (a visited set, so
//!   a cycle ends). A sampler with a `guider` has those links there; a guider with one text has
//!   it as `conditioning`. A text node is a `CLIPTextEncode…` with its `text`, or a
//!   `TextEncode…` with its `prompt`, whose second output is its `negative_prompt`;
//! - `model`: the first `CheckpointLoader…` or `UNETLoader…` node's `ckpt_name` or `unet_name`.
//!
//! Every string is cut to [`MAX_STRING`] bytes (on a character boundary). A value of the wrong
//! type leaves its field `None`.

use std::collections::HashSet;

use serde_json::{Map, Value};

/// The deepest JSON nesting read.
pub const MAX_DEPTH: usize = 64;
/// The most nodes a graph may have.
pub const MAX_NODES: usize = 10_000;
/// The longest string kept, in bytes.
pub const MAX_STRING: usize = 8 * 1024;

/// What a ComfyUI graph says it made (module docs). Every field is untrusted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComfyMeta {
    pub prompt: Option<String>,
    pub negative: Option<String>,
    pub model: Option<String>,
    pub seed: Option<u64>,
}

/// Why a `prompt` wasn't read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetaError {
    /// Not JSON, or not an object of nodes.
    NotAGraph,
    /// Nested deeper than [`MAX_DEPTH`].
    TooDeep,
    /// More than [`MAX_NODES`] nodes.
    TooManyNodes,
}

impl std::fmt::Display for MetaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            MetaError::NotAGraph => "not a ComfyUI API graph",
            MetaError::TooDeep => "the graph nests too deeply",
            MetaError::TooManyNodes => "the graph has too many nodes",
        })
    }
}

impl std::error::Error for MetaError {}

/// The facts of the API graph `prompt_json` (module docs).
///
/// # Errors
/// [`MetaError`]: not a graph, too deep, too many nodes.
pub fn comfy_meta(prompt_json: &str) -> Result<ComfyMeta, MetaError> {
    // serde_json stops at its own recursion limit (128) with an error, never a stack overflow;
    // the tighter limit is checked on the value, without recursion.
    let graph: Value = match serde_json::from_str(prompt_json) {
        Ok(v) => v,
        Err(e) if e.to_string().contains("recursion limit") => return Err(MetaError::TooDeep),
        Err(_) => return Err(MetaError::NotAGraph),
    };
    if depth(&graph) > MAX_DEPTH {
        return Err(MetaError::TooDeep);
    }
    let Value::Object(nodes) = &graph else {
        return Err(MetaError::NotAGraph);
    };
    if nodes.len() > MAX_NODES {
        return Err(MetaError::TooManyNodes);
    }
    let order = ordered_keys(nodes);
    let first = |is: fn(&str) -> bool| {
        order
            .iter()
            .copied()
            .find(|id| class_of(nodes, id).is_some_and(is))
    };
    let mut meta = ComfyMeta::default();
    if let Some(loader) = first(loads_a_model) {
        let inputs = inputs_of(nodes, loader);
        meta.model = ["ckpt_name", "unet_name"]
            .iter()
            .find_map(|k| inputs.and_then(|i| i.get(*k)).and_then(Value::as_str))
            .map(cut);
    }
    if let Some(sampler) = first(samples) {
        let inputs = inputs_of(nodes, sampler);
        let linked = |key: &str| inputs_of(nodes, &link_target(inputs?.get(key)?)?.0);
        meta.seed = ["seed", "noise_seed"]
            .iter()
            .find_map(|k| inputs.and_then(|i| i.get(*k)).and_then(whole))
            .or_else(|| linked("noise")?.get("noise_seed").and_then(whole));
        let guided = linked("guider").or(inputs);
        let text = |key: &str| encoded_text(nodes, guided?.get(key)?);
        meta.prompt = text("positive").or_else(|| text("conditioning"));
        meta.negative = text("negative");
    }
    Ok(meta)
}

fn loads_a_model(class: &str) -> bool {
    class.starts_with("CheckpointLoader") || class.starts_with("UNETLoader")
}

fn samples(class: &str) -> bool {
    class.starts_with("SamplerCustom")
        || (class.starts_with("KSampler") && class != "KSamplerSelect")
}

/// `v` as a seed: a whole number from 0 to `u64::MAX`, read as an unsigned or a non-negative
/// signed integer.
fn whole(v: &Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_i64().and_then(|n| u64::try_from(n).ok()))
}

/// How deeply `v` nests (a scalar is 1), counted without recursion.
fn depth(v: &Value) -> usize {
    let mut deepest = 0;
    let mut todo = vec![(v, 1usize)];
    while let Some((v, d)) = todo.pop() {
        deepest = deepest.max(d);
        if d > MAX_DEPTH {
            return d;
        }
        match v {
            Value::Array(items) => todo.extend(items.iter().map(|i| (i, d + 1))),
            Value::Object(map) => todo.extend(map.values().map(|i| (i, d + 1))),
            _ => {}
        }
    }
    deepest
}

/// The graph's node ids in order: numeric ids by number, then the others by text.
fn ordered_keys(nodes: &Map<String, Value>) -> Vec<&str> {
    let mut keys: Vec<&str> = nodes.keys().map(String::as_str).collect();
    keys.sort_by(|a, b| match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y).then_with(|| a.cmp(b)),
        (Ok(_), Err(_)) => std::cmp::Ordering::Less,
        (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    });
    keys
}

fn class_of<'a>(nodes: &'a Map<String, Value>, id: &str) -> Option<&'a str> {
    nodes.get(id)?.get("class_type")?.as_str()
}

fn inputs_of<'a>(nodes: &'a Map<String, Value>, id: &str) -> Option<&'a Map<String, Value>> {
    nodes.get(id)?.get("inputs")?.as_object()
}

/// The node id and the output a link input `["<id>", <index>]` names (an id given as a number too).
fn link_target(v: &Value) -> Option<(String, &serde_json::Number)> {
    let [id, Value::Number(output)] = v.as_array()?.as_slice() else {
        return None;
    };
    let id = match id {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    Some((id, output))
}

/// The input that holds the text a node of `class` gives at `output`; `None` for a node that
/// encodes no text.
fn text_input(class: &str, output: &serde_json::Number) -> Option<&'static str> {
    if class.starts_with("CLIPTextEncode") {
        Some("text")
    } else if class.starts_with("TextEncode") {
        Some(match output.as_u64() {
            Some(1) => "negative_prompt",
            _ => "prompt",
        })
    } else {
        None
    }
}

/// The text of the first text node `link` reaches, depth first through every link input (in key
/// order), each node at most once.
fn encoded_text(nodes: &Map<String, Value>, link: &Value) -> Option<String> {
    let mut visited: HashSet<String> = HashSet::new();
    let mut todo = vec![link_target(link)?];
    while let Some((id, output)) = todo.pop() {
        if !visited.insert(id.clone()) || visited.len() > MAX_NODES {
            continue;
        }
        if let Some(key) = class_of(nodes, &id).and_then(|c| text_input(c, output)) {
            if let Some(text) = inputs_of(nodes, &id)
                .and_then(|i| i.get(key))
                .and_then(Value::as_str)
            {
                return Some(cut(text));
            }
            continue;
        }
        let Some(inputs) = inputs_of(nodes, &id) else {
            continue;
        };
        // Pushed in reverse so the first input is walked first.
        let mut next: Vec<_> = inputs.values().filter_map(link_target).collect();
        next.reverse();
        todo.extend(next.into_iter().filter(|(n, _)| !visited.contains(n)));
    }
    None
}

/// `s` cut to [`MAX_STRING`] bytes on a character boundary.
fn cut(s: &str) -> String {
    if s.len() <= MAX_STRING {
        return s.to_string();
    }
    let mut end = MAX_STRING;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const GRAPH: &str = r#"{
      "10": {"class_type": "KSamplerAdvanced", "inputs": {"noise_seed": 7,
             "positive": ["11", 0], "negative": ["12", 0]}},
      "3": {"class_type": "KSampler", "inputs": {"seed": 4242, "model": ["4", 0],
            "positive": ["20", 0], "negative": ["7", 0], "latent_image": ["5", 0]}},
      "4": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "sample-model.safetensors"}},
      "5": {"class_type": "EmptyLatentImage", "inputs": {"width": 8, "height": 8}},
      "6": {"class_type": "CLIPTextEncode", "inputs": {"text": "a paper crane at dawn", "clip": ["4", 1]}},
      "7": {"class_type": "CLIPTextEncode", "inputs": {"text": "blurry", "clip": ["4", 1]}},
      "20": {"class_type": "ConditioningCombine", "inputs": {"conditioning_1": ["6", 0],
             "conditioning_2": ["11", 0]}},
      "11": {"class_type": "CLIPTextEncode", "inputs": {"text": "other", "clip": ["4", 1]}},
      "12": {"class_type": "UNETLoader", "inputs": {"unet_name": "second.safetensors"}}
    }"#;

    #[test] // spec: CORE-179
    fn extracts_prompt_negative_model_and_seed_from_an_api_graph() {
        let meta = comfy_meta(GRAPH).unwrap();
        // "3" comes before "10" as a number (a text sort would put "10" first).
        assert_eq!(
            meta,
            ComfyMeta {
                prompt: Some("a paper crane at dawn".to_string()),
                negative: Some("blurry".to_string()),
                model: Some("sample-model.safetensors".to_string()),
                seed: Some(4242),
            }
        );
        // A graph without a sampler or a loader leaves those fields empty.
        let empty = comfy_meta(r#"{"1": {"class_type": "SaveImage", "inputs": {}}}"#).unwrap();
        assert_eq!(empty, ComfyMeta::default());
        // `noise_seed` stands in for `seed`, `unet_name` for `ckpt_name`.
        let other = comfy_meta(
            r#"{"1": {"class_type": "KSamplerAdvanced", "inputs": {"noise_seed": -5}},
                "2": {"class_type": "UNETLoader", "inputs": {"unet_name": "u.gguf"}}}"#,
        )
        .unwrap();
        assert_eq!(other.seed, None, "a negative seed is left out");
        assert_eq!(other.model.as_deref(), Some("u.gguf"));
        // A seed up to 2^64 - 1 is kept; a fractional one is left out, and `noise_seed` stands
        // in for a `seed` that isn't a whole number.
        let big = comfy_meta(
            r#"{"1": {"class_type": "KSampler", "inputs": {"seed": 18446744073709551615}}}"#,
        )
        .unwrap();
        assert_eq!(big.seed, Some(u64::MAX));
        let fraction =
            comfy_meta(r#"{"1": {"class_type": "KSampler", "inputs": {"seed": 1.5}}}"#).unwrap();
        assert_eq!(fraction.seed, None);
        let stand_in = comfy_meta(
            r#"{"1": {"class_type": "KSampler", "inputs": {"seed": -1, "noise_seed": 9}}}"#,
        )
        .unwrap();
        assert_eq!(stand_in.seed, Some(9));
        // A long text is cut to 8 KiB on a character boundary.
        let long = "\u{e9}".repeat(MAX_STRING);
        let graph = serde_json::json!({
            "1": {"class_type": "KSampler", "inputs": {"positive": ["2", 0]}},
            "2": {"class_type": "CLIPTextEncode", "inputs": {"text": long}},
        });
        let cut_text = comfy_meta(&graph.to_string()).unwrap().prompt.unwrap();
        assert!(cut_text.len() <= MAX_STRING && cut_text.len() > MAX_STRING - 2);
        assert!(long.starts_with(&cut_text));
    }

    /// The graphs of the newer models: the sampler has the noise and the texts behind links, and
    /// the node that only names the method comes first.
    #[test] // spec: CORE-179
    fn a_sampler_with_a_guider_is_read_through_its_links() {
        let read = |guider: Value, text: Value| {
            let graph = serde_json::json!({
                "1": {"class_type": "UNETLoader", "inputs": {"unet_name": "m.safetensors"}},
                "4": text,
                "6": {"class_type": "KSamplerSelect", "inputs": {"sampler_name": "euler"}},
                "7": guider,
                "8": {"class_type": "CLIPTextEncode", "inputs": {"text": "blurry"}},
                "100": {"class_type": "EmptyLatentImage", "inputs": {"width": 8, "height": 8}},
                "101": {"class_type": "SamplerCustomAdvanced", "inputs": {"noise": ["104", 0],
                        "guider": ["7", 0], "sampler": ["6", 0], "latent_image": ["100", 0]}},
                "104": {"class_type": "RandomNoise", "inputs": {"noise_seed": 20}},
            });
            let meta = comfy_meta(&graph.to_string()).unwrap();
            assert_eq!(meta.model.as_deref(), Some("m.safetensors"));
            assert_eq!(meta.seed, Some(20));
            (meta.prompt, meta.negative)
        };
        let both = |negative: Value| {
            serde_json::json!({"class_type": "CFGGuider", "inputs": {"cfg": 1.0,
                "model": ["1", 0], "positive": ["4", 0], "negative": negative}})
        };
        let some = |s: &str| Some(s.to_string());
        // One node with both texts, told apart by its outputs.
        let two = serde_json::json!({"class_type": "TextEncodeQwenImage21", "inputs": {
            "prompt": "a paper crane", "negative_prompt": "a boat", "resolution": 1024}});
        assert_eq!(
            read(both(serde_json::json!(["4", 1])), two.clone()),
            (some("a paper crane"), some("a boat"))
        );
        assert_eq!(
            read(both(serde_json::json!(["8", 0])), two),
            (some("a paper crane"), some("blurry"))
        );
        let one = serde_json::json!({"class_type": "CLIPTextEncode", "inputs": {"text": "a kite"}});
        let basic = serde_json::json!({"class_type": "BasicGuider",
            "inputs": {"model": ["1", 0], "conditioning": ["4", 0]}});
        assert_eq!(read(basic, one), (some("a kite"), None));
    }

    #[test] // spec: CORE-179
    fn a_custom_sampler_has_its_own_seed_and_texts() {
        let meta = comfy_meta(
            r#"{"1": {"class_type": "KSamplerSelect", "inputs": {"sampler_name": "euler"}},
                "2": {"class_type": "SamplerCustom", "inputs": {"noise_seed": 5, "sampler": ["1", 0],
                      "positive": ["3", 0], "negative": ["4", 0]}},
                "3": {"class_type": "CLIPTextEncode", "inputs": {"text": "a kite"}},
                "4": {"class_type": "CLIPTextEncode", "inputs": {"text": ""}}}"#,
        )
        .unwrap();
        assert_eq!(meta.seed, Some(5));
        assert_eq!(
            (meta.prompt.as_deref(), meta.negative.as_deref()),
            (Some("a kite"), Some(""))
        );
    }

    #[test] // spec: CORE-179, ARCH-060
    fn oversized_and_deep_metadata_is_refused() {
        let deep = format!(
            "{}1{}",
            "[".repeat(MAX_DEPTH + 1),
            "]".repeat(MAX_DEPTH + 1)
        );
        assert_eq!(comfy_meta(&deep), Err(MetaError::TooDeep));
        let deeper = format!("{}1{}", "[".repeat(100_000), "]".repeat(100_000));
        assert_eq!(comfy_meta(&deeper), Err(MetaError::TooDeep));
        let nested = format!(
            r#"{{"1": {{"class_type": "KSampler", "inputs": {{"x": {}0{}}}}}}}"#,
            "[".repeat(MAX_DEPTH),
            "]".repeat(MAX_DEPTH)
        );
        assert_eq!(comfy_meta(&nested), Err(MetaError::TooDeep));
        let many: Map<String, Value> = (0..=MAX_NODES)
            .map(|i| (i.to_string(), serde_json::json!({"class_type": "Note"})))
            .collect();
        assert_eq!(
            comfy_meta(&Value::Object(many).to_string()),
            Err(MetaError::TooManyNodes)
        );
        assert_eq!(comfy_meta("not json"), Err(MetaError::NotAGraph));
        assert_eq!(comfy_meta("[1, 2]"), Err(MetaError::NotAGraph));
        // The PNG side: a text chunk over the limit is refused before it is read.
        let lim = crate::PngTextLimits {
            max_chunk: 8,
            max_chunks: 64,
        };
        let mut png = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
        png.extend_from_slice(&1000u32.to_be_bytes());
        png.extend_from_slice(b"tEXt");
        assert!(matches!(
            crate::read_text_chunks(&png, &lim),
            Err(crate::PngTextError::TooLarge)
        ));
    }

    #[test] // spec: CORE-179, ARCH-060
    fn a_cyclic_graph_ends() {
        let graph = r#"{
          "1": {"class_type": "KSampler", "inputs": {"seed": 1, "positive": ["2", 0],
                "negative": ["4", 0]}},
          "2": {"class_type": "ConditioningConcat", "inputs": {"a": ["3", 0]}},
          "3": {"class_type": "ConditioningConcat", "inputs": {"a": ["2", 0], "b": ["3", 0]}},
          "4": {"class_type": "Reroute", "inputs": {"in": ["4", 0], "x": ["5", 0]}},
          "5": {"class_type": "CLIPTextEncode", "inputs": {"text": "found past the loop"}}
        }"#;
        let meta = comfy_meta(graph).unwrap();
        assert_eq!(meta.prompt, None);
        assert_eq!(meta.negative.as_deref(), Some("found past the loop"));
        assert_eq!(meta.seed, Some(1));
    }

    proptest! {
        /// Any text is read or refused, never a panic.
        #[test] // spec: CORE-179, ARCH-060
        fn any_text_is_read_or_refused_without_panic(text in ".{0,256}") {
            let _ = comfy_meta(&text);
        }

        /// A random graph of links (cycles included) always ends.
        #[test] // spec: CORE-179
        fn any_linked_graph_ends(links in proptest::collection::vec((0u8..12, 0u8..12), 0..40)) {
            let mut nodes = Map::new();
            nodes.insert("0".into(), serde_json::json!({"class_type": "KSampler",
                "inputs": {"positive": ["1", 0], "negative": ["2", 0]}}));
            for (from, to) in links {
                let entry = nodes
                    .entry(from.to_string())
                    .or_insert_with(|| serde_json::json!({"class_type": "Mix", "inputs": {}}));
                if let Some(inputs) = entry.get_mut("inputs").and_then(Value::as_object_mut) {
                    inputs.insert(format!("in{to}"), serde_json::json!([to.to_string(), 0]));
                }
            }
            let _ = comfy_meta(&Value::Object(nodes).to_string()).unwrap();
        }
    }
}
