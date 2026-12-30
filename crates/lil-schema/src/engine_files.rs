//! Files the core reads about engines and model files (Appendix F "ComfyUI client"): the
//! workspace's `registry/models.yaml` (I9), whose `files[].sha256` name model files by hash,
//! and a Python package's `pyproject.toml` version (a ComfyUI custom node's).

use serde_json::Value;
use yaml_rust2::{Yaml, YamlLoader};

use crate::manifest::bare_sha256;
use crate::workspace_yaml::to_json;

/// One entry of `registry/models.yaml` as the model inventory reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryModel {
    pub id: String,
    pub name: Option<String>,
    /// The bare lowercase hex of each `files[].sha256` that is a SHA-256.
    pub sha256: Vec<String>,
    /// Each file whose `sha256` is a SHA-256 and whose `source` names a hub: its bare
    /// lowercase hex and that hub.
    pub hub_files: Vec<(String, HubSource)>,
    /// Each file's name (the last part of its `path`, with `\\` or `/`) and its SHA-256 (bare
    /// lowercase hex) when it has one: what the diagnostics bundle numbers or keeps.
    pub file_names: Vec<(String, Option<String>)>,
}

/// Where a registered model file came from, as its `files[].source` records it: a hub.
/// Any other `source`, or one not of these shapes, is none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubSource {
    /// `{hub: civitai, version_id: <the model version's id>}`.
    Civitai { version_id: u64 },
    /// `{hub: huggingface, repo: <owner>/<name>, revision?: <a branch, tag or commit>}`.
    HuggingFace {
        repo: String,
        revision: Option<String>,
    },
}

/// The hub `source` names, if it is one of [`HubSource`]'s shapes: a `version_id` a positive
/// whole number (or its digits as text), a `repo` `<owner>/<name>` with neither empty, a
/// `revision` text when given.
fn hub_source(source: &Value) -> Option<HubSource> {
    let text = |key: &str| source.get(key).and_then(Value::as_str);
    match text("hub")? {
        "civitai" => {
            let version_id = match source.get("version_id")? {
                Value::Number(n) => n.as_u64(),
                Value::String(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => {
                    s.parse().ok()
                }
                _ => None,
            }
            .filter(|id| *id > 0)?;
            Some(HubSource::Civitai { version_id })
        }
        "huggingface" => {
            let repo = text("repo")?;
            let (owner, name) = repo.split_once('/')?;
            if owner.is_empty() || name.is_empty() || name.contains('/') {
                return None;
            }
            let revision = match source.get("revision") {
                None | Some(Value::Null) => None,
                Some(Value::String(r)) if !r.is_empty() => Some(r.clone()),
                Some(_) => return None,
            };
            Some(HubSource::HuggingFace {
                repo: repo.to_string(),
                revision,
            })
        }
        _ => None,
    }
}

/// The entries of `registry/models.yaml` (a YAML sequence; an empty document has none). An
/// entry without a string `id` is left out; a `sha256` that isn't `<64 hex>` or
/// `sha256:<64 hex>` (either case) is left out. A file's optional `source` is read as a
/// [`HubSource`]; any other is none. A file's name is the last part of its string `path`.
///
/// # Errors
/// When the text isn't YAML, or its root isn't a sequence.
pub fn read_models_yaml(text: &str) -> Result<Vec<RegistryModel>, String> {
    let text = text.strip_prefix(crate::manifest::BOM).unwrap_or(text);
    let docs = YamlLoader::load_from_str(text)
        .map_err(|e| format!("registry/models.yaml is not valid YAML: {e}"))?;
    let entries = match docs.first() {
        None | Some(Yaml::Null) => return Ok(Vec::new()),
        Some(y @ Yaml::Array(_)) => to_json(y),
        Some(_) => return Err("registry/models.yaml is not a list".to_string()),
    };
    let text_of = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
    Ok(entries
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let id = text_of(entry.get("id"))?;
            let all_files = || {
                entry
                    .get("files")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
            };
            let file_names = all_files()
                .filter_map(|f| {
                    let path = f.get("path").and_then(Value::as_str)?;
                    let name = path.rsplit(['\\', '/']).next()?.trim();
                    let hash = f
                        .get("sha256")
                        .and_then(Value::as_str)
                        .and_then(|h| bare_sha256(&h.to_ascii_lowercase()).map(str::to_string));
                    (!name.is_empty()).then(|| (name.to_string(), hash))
                })
                .collect();
            let files: Vec<(String, Option<HubSource>)> = all_files()
                .filter_map(|f| {
                    let hash = f.get("sha256").and_then(Value::as_str)?;
                    let hash = bare_sha256(&hash.to_ascii_lowercase())?.to_string();
                    Some((hash, f.get("source").and_then(hub_source)))
                })
                .collect();
            Some(RegistryModel {
                id,
                name: text_of(entry.get("name")),
                sha256: files.iter().map(|(h, _)| h.clone()).collect(),
                hub_files: files
                    .into_iter()
                    .filter_map(|(h, source)| Some((h, source?)))
                    .collect(),
                file_names,
            })
        })
        .collect())
}

/// `[project] version` of a `pyproject.toml`, when it is a string; `None` for text that isn't
/// TOML or has none.
pub fn pyproject_version(text: &str) -> Option<String> {
    let table: toml::Table = text.parse().ok()?;
    table
        .get("project")?
        .get("version")?
        .as_str()
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_yaml_entries_keep_their_sha256_files() {
        let hash = "AB".repeat(32);
        let text = format!(
            "- id: zimage-turbo\n  name: Z-Image Turbo\n  files:\n    - {{path: a, sha256: \"sha256:{hash}\"}}\n    - {{path: b, sha256: \"…\"}}\n- name: no id\n- id: bare\n"
        );
        let models = read_models_yaml(&text).unwrap();
        assert_eq!(
            models,
            [
                RegistryModel {
                    id: "zimage-turbo".into(),
                    name: Some("Z-Image Turbo".into()),
                    sha256: vec![hash.to_ascii_lowercase()],
                    hub_files: Vec::new(),
                    file_names: vec![
                        ("a".into(), Some(hash.to_ascii_lowercase())),
                        ("b".into(), None),
                    ],
                },
                RegistryModel {
                    id: "bare".into(),
                    name: None,
                    sha256: Vec::new(),
                    hub_files: Vec::new(),
                    file_names: Vec::new(),
                },
            ]
        );
        assert_eq!(read_models_yaml(""), Ok(Vec::new()));
        assert!(read_models_yaml("a: 1").is_err());
    }

    /// A file's `source` is a hub only in one of the two shapes; any other,
    /// or a malformed one, is none, and the file's hash is read either way.
    #[test] // spec: QA-110
    fn a_files_source_is_read_only_as_a_hub() {
        let h = |c: char| c.to_string().repeat(64);
        let text = format!(
            "- id: m\n  files:\n\
             \x20   - {{path: a, sha256: \"{a}\", source: {{hub: civitai, version_id: 12345}}}}\n\
             \x20   - {{path: b, sha256: \"{b}\", source: {{hub: huggingface, repo: acme/sample-model, revision: main}}}}\n\
             \x20   - {{path: c, sha256: \"{c}\", source: {{hub: huggingface, repo: acme/sample-model}}}}\n\
             \x20   - {{path: d, sha256: \"{d}\", source: {{hub: civitai, version_id: \"678\"}}}}\n\
             \x20   - {{path: e, sha256: \"{e}\"}}\n\
             \x20   - {{path: f, sha256: \"{f}\", source: {{hub: civitai}}}}\n\
             \x20   - {{path: g, sha256: \"{g}\", source: {{hub: civitai, version_id: -3}}}}\n\
             \x20   - {{path: h, sha256: \"{h8}\", source: {{hub: huggingface, repo: sample-model}}}}\n\
             \x20   - {{path: i, sha256: \"{i}\", source: {{hub: elsewhere, repo: acme/x}}}}\n\
             \x20   - {{path: j, sha256: \"{j}\", source: \"hf:acme/x\"}}\n\
             \x20   - {{path: k, sha256: \"{k}\", source: {{hub: huggingface, repo: acme/x, revision: 7}}}}\n\
             \x20   - {{path: l, sha256: \"…\", source: {{hub: civitai, version_id: 9}}}}\n",
            a = h('a'),
            b = h('b'),
            c = h('c'),
            d = h('d'),
            e = h('e'),
            f = h('f'),
            g = h('1'),
            h8 = h('2'),
            i = h('3'),
            j = h('4'),
            k = h('5'),
        );
        let models = read_models_yaml(&text).unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(
            models[0].sha256.len(),
            11,
            "every file's hash, a hub or not"
        );
        assert_eq!(
            models[0].hub_files,
            [
                (h('a'), HubSource::Civitai { version_id: 12345 }),
                (
                    h('b'),
                    HubSource::HuggingFace {
                        repo: "acme/sample-model".into(),
                        revision: Some("main".into()),
                    }
                ),
                (
                    h('c'),
                    HubSource::HuggingFace {
                        repo: "acme/sample-model".into(),
                        revision: None,
                    }
                ),
                (h('d'), HubSource::Civitai { version_id: 678 }),
            ]
        );
    }

    /// Each file's name is its path's last part, with its hash when it has one.
    #[test] // spec: QA-110
    fn a_files_name_is_its_paths_last_part() {
        let hash = "c".repeat(64);
        let text = format!(
            "- id: m\n  files:\n\
             \x20   - {{path: ComfyUI/models/loras/Sample Name.safetensors, sha256: \"{hash}\"}}\n\
             \x20   - {{path: 'D:\\models\\base.ckpt'}}\n\
             \x20   - {{path: ComfyUI/models/}}\n\
             \x20   - {{sha256: \"{hash}\"}}\n"
        );
        let models = read_models_yaml(&text).unwrap();
        assert_eq!(
            models[0].file_names,
            [
                ("Sample Name.safetensors".to_string(), Some(hash.clone())),
                ("base.ckpt".to_string(), None),
            ]
        );
    }

    #[test]
    fn pyproject_version_is_the_project_tables() {
        assert_eq!(
            pyproject_version("[project]\nname = \"x\"\nversion = \"1.2.3\"\n").as_deref(),
            Some("1.2.3")
        );
        assert_eq!(pyproject_version("[tool.x]\nversion = \"9\"\n"), None);
        assert_eq!(pyproject_version("not toml ["), None);
    }
}
