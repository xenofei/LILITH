//! The pictures the fake saves: small PNGs whose bytes follow from what leads to the output in
//! the prompt's graph, so a test can tell which picture belongs to which seed.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;
use sha2::{Digest as _, Sha256};

use super::graph::link;

/// The width and height of a picture.
pub(super) const SIDE: u32 = 8;

type Digest = [u8; 32];

/// The picture that the node `save` of `graph` saves: a PNG of [`SIDE`] × [`SIDE`] pixels. Its
/// bytes depend on the class and the inputs of `save` and of every node that leads to it (seed,
/// texts, size, denoise, …), and on the bytes of an input picture that stands in the folder
/// `input`. They depend neither on the node ids nor on the saved file's name, so two branches
/// with the same inputs give the same picture.
pub(super) fn picture(graph: &Value, save: &str, input: &Path) -> Vec<u8> {
    let mut reader = Reader {
        graph,
        input,
        known: HashMap::new(),
    };
    let digest = reader.digest(save, &["filename_prefix"]);
    let pixels: Vec<u8> = (0..(SIDE * SIDE) as usize)
        .flat_map(|i| {
            let byte = |n: usize| digest[(i * 3 + n) % digest.len()];
            [byte(0), byte(1), byte(2), 0xff]
        })
        .collect();
    crate::png::rgba(SIDE, SIDE, &pixels)
}

struct Reader<'a> {
    graph: &'a Value,
    input: &'a Path,
    /// The nodes already read (shared loaders and texts).
    known: HashMap<String, Digest>,
}

impl Reader<'_> {
    /// The hash of what `node` makes, leaving out its inputs named in `without`.
    fn digest(&mut self, node: &str, without: &[&str]) -> Digest {
        if let Some(known) = self.known.get(node) {
            return *known;
        }
        // Read again only in a cycle, which ComfyUI refuses at the post.
        self.known.insert(node.to_string(), Digest::default());
        let node_value = &self.graph[node];
        let class = node_value["class_type"].as_str().unwrap_or_default();
        let mut inputs: Vec<(&String, &Value)> = node_value["inputs"]
            .as_object()
            .into_iter()
            .flatten()
            .collect();
        inputs.sort_by_key(|(name, _)| *name);
        let mut hash = Sha256::new();
        part(&mut hash, class.as_bytes());
        for (name, value) in inputs {
            if without.contains(&name.as_str()) {
                continue;
            }
            part(&mut hash, name.as_bytes());
            if let Some((from, slot)) = link(self.graph, value) {
                part(&mut hash, &self.digest(from, &[]));
                part(&mut hash, &slot.to_le_bytes());
            } else if let Some(bytes) = self.input_picture(class, name, value) {
                part(&mut hash, &bytes);
            } else {
                part(&mut hash, value.to_string().as_bytes());
            }
        }
        let digest: Digest = hash.finalize().into();
        self.known.insert(node.to_string(), digest);
        digest
    }

    /// The bytes of the picture a `LoadImage*` node names, when it is in the input folder.
    fn input_picture(&self, class: &str, name: &str, value: &Value) -> Option<Vec<u8>> {
        if !class.starts_with("LoadImage") || name != "image" {
            return None;
        }
        let path = super::files::safe_join(self.input, &[value.as_str()?])?;
        std::fs::read(path).ok()
    }
}

/// Adds `bytes` with their length, so that no two lists of parts give the same input.
fn part(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}
