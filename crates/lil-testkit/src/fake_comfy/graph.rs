//! What the fake reads in a prompt's graph: its nodes, the nodes that save, the links between
//! them, and the branches it runs one after another ([`branches`]).

use std::collections::BTreeSet;

use serde_json::Value;

/// One branch of a prompt: the nodes to run, in order, and then the node that saves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Branch {
    /// The node ids that save nothing.
    pub nodes: Vec<String>,
    /// `(node id, filename_prefix)`; `None` only for a graph that saves nothing.
    pub save: Option<(String, String)>,
}

/// The branches of `graph`, one per node that saves: first those whose saves `order` names, in its
/// order, then the others as they stand in the graph. Each holds what its save needs and no
/// earlier branch has run, a node after everything it reads. ComfyUI chooses its next node so
/// (`ux_friendly_pick_node`): a branch's picture is saved before the next branch's sampler runs.
/// Two things differ. ComfyUI promises no order of the branches: it keeps the output nodes in a
/// Python `set`, whose order changes with each process. And it never runs a node that leads to no
/// output: here such nodes run in the first branch.
pub(super) fn branches(graph: &Value, order: &[String]) -> Vec<Branch> {
    let mut saves = save_nodes(graph);
    // Stable: the saves `order` doesn't name keep their places behind the others.
    saves.sort_by_key(|(save, _)| order.iter().position(|o| o == save).unwrap_or(order.len()));
    let mut left: BTreeSet<String> = node_ids(graph).into_iter().collect();
    for (save, _) in &saves {
        left.remove(save);
    }
    let needs: Vec<BTreeSet<String>> = saves.iter().map(|(s, _)| upstream(graph, s)).collect();
    // The nodes of the later branches; the first one runs all the others.
    let mut later: Vec<BTreeSet<String>> = Vec::new();
    let mut seen = needs.first().cloned().unwrap_or_default();
    for need in needs.iter().skip(1) {
        later.push(
            need.iter()
                .filter(|n| left.contains(*n) && !seen.contains(*n))
                .cloned()
                .collect(),
        );
        seen.extend(need.iter().cloned());
    }
    for node in later.iter().flatten() {
        left.remove(node);
    }
    let mut saves = saves.into_iter();
    let first = Branch {
        nodes: in_order(graph, left),
        save: saves.next(),
    };
    std::iter::once(first)
        .chain(later.into_iter().zip(saves).map(|(nodes, save)| Branch {
            nodes: in_order(graph, nodes),
            save: Some(save),
        }))
        .collect()
}

/// `nodes` by id, but each after those of them it reads.
fn in_order(graph: &Value, nodes: BTreeSet<String>) -> Vec<String> {
    let mut left: Vec<String> = node_ids(graph)
        .into_iter()
        .filter(|n| nodes.contains(n))
        .collect();
    let mut ordered = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let ready = left
            .iter()
            .position(|n| !links(graph, n).any(|from| left.iter().any(|l| l == from)))
            // A cycle, which ComfyUI refuses at the post: by id.
            .unwrap_or(0);
        ordered.push(left.remove(ready));
    }
    ordered
}

/// Every node that leads to `node`, without `node` itself.
fn upstream(graph: &Value, node: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut open = vec![node];
    while let Some(at) = open.pop() {
        for from in links(graph, at) {
            if from != node && found.insert(from.to_string()) {
                open.push(from);
            }
        }
    }
    found
}

/// The nodes that `node` reads.
fn links<'a>(graph: &'a Value, node: &str) -> impl Iterator<Item = &'a str> {
    graph[node]["inputs"]
        .as_object()
        .into_iter()
        .flat_map(|inputs| inputs.values())
        .filter_map(|input| link(graph, input))
        .map(|(from, _)| from)
}

/// The node and the output slot that an input names (`["4", 0]`), if it is a link to a node of
/// `graph`.
pub(super) fn link<'a>(graph: &Value, input: &'a Value) -> Option<(&'a str, u64)> {
    let [from, slot] = input.as_array()?.as_slice() else {
        return None;
    };
    let from = from.as_str()?;
    graph.get(from)?;
    Some((from, slot.as_u64()?))
}

/// The graph's node ids, numeric ones in numeric order.
pub(super) fn node_ids(graph: &Value) -> Vec<String> {
    let mut ids: Vec<String> = graph
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    ids.sort_by_key(|id| (id.parse::<u64>().unwrap_or(u64::MAX), id.clone()));
    ids
}

/// `(node id, filename_prefix)` of each `Save*` node with a string `filename_prefix`, as they
/// stand in the graph.
pub(super) fn save_nodes(graph: &Value) -> Vec<(String, String)> {
    graph
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, node)| {
            let class = node["class_type"].as_str()?;
            let prefix = node["inputs"]["filename_prefix"].as_str()?;
            class
                .starts_with("Save")
                .then(|| (id.clone(), prefix.to_string()))
        })
        .collect()
}

/// The steps a node reports (`progress`): a sampler, whose class type starts with `KSampler` or
/// `SamplerCustom` (20 steps unless its `steps` input says otherwise; `KSamplerSelect` only names a
/// method), or any node with a numeric `steps` input; at most 1,000.
pub(super) fn node_steps(node: &Value) -> Option<u64> {
    let steps = node["inputs"]["steps"].as_u64();
    let sampler = node["class_type"].as_str().is_some_and(|c| {
        c.starts_with("SamplerCustom") || (c.starts_with("KSampler") && c != "KSamplerSelect")
    });
    steps.or(sampler.then_some(20)).map(|s| s.clamp(1, 1000))
}

/// The node `id` with its class type, as ComfyUI's errors name it.
pub(super) fn with_class(graph: &Value, id: &str) -> (String, String) {
    let class = graph[id]["class_type"].as_str().unwrap_or("").to_string();
    (id.to_string(), class)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn save(from: &str) -> Value {
        json!({"class_type": "SaveImage", "inputs": {"images": [from, 0], "filename_prefix": "p"}})
    }

    #[test] // spec: QA-066
    fn the_nodes_that_sample_report_steps() {
        for (class, inputs, steps) in [
            ("KSampler", json!({"steps": 8}), Some(8)),
            ("KSamplerAdvanced", json!({}), Some(20)),
            ("SamplerCustomAdvanced", json!({}), Some(20)),
            ("KSamplerSelect", json!({"sampler_name": "euler"}), None),
            ("VAEDecode", json!({}), None),
        ] {
            let node = json!({"class_type": class, "inputs": inputs});
            assert_eq!(node_steps(&node), steps, "{class}");
        }
    }

    #[test] // spec: QA-066
    fn a_branch_holds_what_its_save_needs_and_no_earlier_branch_ran() {
        let node = |inputs: Value| json!({"class_type": "Any", "inputs": inputs});
        let graph = json!({
            // The first sampler reads a loader with a higher id.
            "3": node(json!({"model": ["20", 0]})),
            "4": save("3"),
            "10": node(json!({"model": ["20", 0], "latent": ["11", 0]})),
            "11": node(json!({})),
            "12": save("10"),
            // A second save of the first picture, and a node nothing reads.
            "15": save("3"),
            "16": node(json!({"words": ["not a node", 0]})),
            "20": node(json!({})),
        });
        let branch = |nodes: &[&str], save: &str| Branch {
            nodes: nodes.iter().map(|n| (*n).to_string()).collect(),
            save: Some((save.into(), "p".into())),
        };
        assert_eq!(
            branches(&graph, &[]),
            [
                branch(&["16", "20", "3"], "4"),
                branch(&["11", "10"], "12"),
                branch(&[], "15"),
            ]
        );
        assert_eq!(
            branches(&graph, &["12".into(), "no such node".into(), "15".into()]),
            [
                branch(&["11", "16", "20", "10"], "12"),
                branch(&["3"], "15"),
                branch(&[], "4"),
            ]
        );
        assert_eq!(
            branches(&json!({"1": node(json!({}))}), &[]),
            [Branch {
                nodes: vec!["1".into()],
                save: None
            }]
        );
    }
}
