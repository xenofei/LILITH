//! The workspace file `lilith.yaml` (I2) and `project.yaml` (I4): reading the settings layers
//! and writing new files.
//!
//! Settings cascade (CORE-057, I2, I4): workspace `defaults:` → `project.yaml` → the request
//! layer. The project layer is `project.yaml`'s own top-level keys (there is no `overrides:`
//! key); `skip_stages` and `auto_approve` are written under `pipeline:` in both layers and read
//! as the cascade keys `skip_stages` and `auto_approve`.

use serde_json::{Map, Value};
use yaml_rust2::{Yaml, YamlLoader};

use crate::yaml_edit::scalar;

/// The keys the cascade reads from each layer.
pub const CASCADE_KEYS: &[&str] = &[
    "models",
    "providers",
    "qa_profile",
    "modules",
    "auto_candidate_on_save",
    "skip_stages",
    "auto_approve",
];

/// Cascade keys that both layers write under `pipeline:`.
const PIPELINE_KEYS: &[&str] = &["skip_stages", "auto_approve"];

/// What the core reads from the workspace file (`lilith.yaml`, or a legacy one).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WorkspaceYaml {
    pub name: Option<String>,
    /// The cascade keys of `defaults:`.
    pub defaults: Map<String, Value>,
}

/// What the core reads from `project.yaml`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectYaml {
    pub name: Option<String>,
    pub slug: Option<String>,
    pub status: Option<String>,
    pub modules: Vec<String>,
    pub links: Vec<String>,
    /// The whole `pipeline:` mapping.
    pub pipeline: Map<String, Value>,
    /// The project's cascade layer, from its top-level keys (and `pipeline.skip_stages`,
    /// `pipeline.auto_approve`).
    pub overrides: Map<String, Value>,
    /// `style_bible`: the style bible's path, when it is a non-empty string.
    pub style_bible: Option<String>,
    /// `style_bible` as written, for [`ProjectYaml::style_version`]'s check.
    style_bible_raw: Option<Value>,
    /// `style_version` as written (I4), read through [`ProjectYaml::style_version`].
    style_version_raw: Option<Value>,
}

impl ProjectYaml {
    /// The style version every run of the project records as its `style@<n>` input (CORE-025):
    /// `None` without a `style_bible`; with one, `style_version` (a whole number), or 1 when
    /// it has none.
    ///
    /// # Errors
    /// A `style_bible` that isn't a string (nor `null`), or, with a `style_bible`, a
    /// `style_version` that isn't a whole number from 0 to 2^32 - 1: the reason.
    pub fn style_version(&self) -> Result<Option<u32>, String> {
        if self.style_bible.is_none() {
            return match &self.style_bible_raw {
                None | Some(Value::Null | Value::String(_)) => Ok(None),
                Some(v) => Err(format!("project.yaml's style_bible {v} is not a path")),
            };
        }
        match &self.style_version_raw {
            None | Some(Value::Null) => Ok(Some(1)),
            Some(v) => v
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .map(Some)
                .ok_or_else(|| format!("project.yaml's style_version {v} is not a whole number")),
        }
    }
}

/// The `progress.md` of a new project; `<name>` is replaced by the project's name.
pub const PROGRESS_TEMPLATE: &str = "# <name>\n\n## Done\n\n## Next\n\n## Open questions\n";

/// The top-level `id` key of a workspace file: the workspace id (QA-038, ruling R1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceIdKey {
    /// No `id` key.
    Absent,
    /// A workspace id: 16 lowercase hex characters ([`is_workspace_id`]).
    Valid(String),
    /// An `id` that isn't one, as YAML shows it: read as absent, and never rewritten.
    Malformed(String),
}

/// Whether `s` is a workspace id: 16 lowercase hex characters, the shape of the workspace
/// hash (QA-038), so refs keep their format.
pub fn is_workspace_id(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The `id` key of the workspace file `text`. Only a YAML string can be valid: an id that
/// YAML reads as a number (all digits, written unquoted) is malformed, which is why the suite
/// writes it quoted then.
///
/// # Errors
/// When the text isn't a YAML mapping.
pub fn workspace_id_key(text: &str) -> Result<WorkspaceIdKey, String> {
    let root = root_map(text, "the workspace file")?;
    Ok(match root.get("id") {
        None => WorkspaceIdKey::Absent,
        Some(Value::String(s)) if is_workspace_id(s) => WorkspaceIdKey::Valid(s.clone()),
        Some(v) => WorkspaceIdKey::Malformed(v.to_string()),
    })
}

pub fn read_workspace_yaml(text: &str) -> Result<WorkspaceYaml, String> {
    let root = root_map(text, "the workspace file")?;
    let defaults = match root.get("defaults") {
        Some(Value::Object(d)) => cascade_layer(d),
        _ => Map::new(),
    };
    Ok(WorkspaceYaml {
        name: root.get("name").and_then(Value::as_str).map(str::to_string),
        defaults,
    })
}

/// The `hardware:` key of the workspace file: what the last detection wrote (CORE-067). A value
/// of another type is left out, as if it were missing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HardwareYaml {
    pub gpu: Option<String>,
    pub vram_gb: Option<u64>,
    pub ram_gb: Option<u64>,
}

/// The `hardware:` key of `text`; everything missing when it has none.
///
/// # Errors
/// When the text isn't a YAML mapping.
pub fn read_hardware(text: &str) -> Result<HardwareYaml, String> {
    let root = root_map(text, "the workspace file")?;
    let Some(Value::Object(hardware)) = root.get("hardware") else {
        return Ok(HardwareYaml::default());
    };
    let whole = |key: &str| hardware.get(key).and_then(Value::as_u64);
    Ok(HardwareYaml {
        gpu: match hardware.get("gpu") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        },
        vram_gb: whole("vram_gb"),
        ram_gb: whole("ram_gb"),
    })
}

pub fn read_project_yaml(text: &str) -> Result<ProjectYaml, String> {
    let root = root_map(text, "project.yaml")?;
    let s = |k: &str| root.get(k).and_then(Value::as_str).map(str::to_string);
    let strings = |k: &str| -> Vec<String> {
        match root.get(k) {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        }
    };
    Ok(ProjectYaml {
        name: s("name"),
        slug: s("slug"),
        status: s("status"),
        modules: strings("modules"),
        links: strings("links"),
        pipeline: match root.get("pipeline") {
            Some(Value::Object(p)) => p.clone(),
            _ => Map::new(),
        },
        overrides: cascade_layer(&root),
        style_bible: s("style_bible").filter(|b| !b.trim().is_empty()),
        style_bible_raw: root.get("style_bible").cloned(),
        style_version_raw: root.get("style_version").cloned(),
    })
}

/// The cascade keys of one layer: top-level keys, and `skip_stages` / `auto_approve` from
/// `pipeline:`.
fn cascade_layer(layer: &Map<String, Value>) -> Map<String, Value> {
    let pipeline = layer.get("pipeline").and_then(Value::as_object);
    let mut out = Map::new();
    for &key in CASCADE_KEYS {
        let value = if PIPELINE_KEYS.contains(&key) {
            pipeline.and_then(|p| p.get(key))
        } else {
            layer.get(key)
        };
        if let Some(v) = value {
            out.insert(key.to_string(), v.clone());
        }
    }
    out
}

/// The top-level mapping of a registry file such as `registry/redirects.yaml`, as JSON, for its
/// reader to check (an empty or comment-only file is an empty mapping).
///
/// # Errors
/// When the text isn't YAML or its document isn't a mapping; the message names `file`.
pub fn read_yaml_mapping(text: &str, file: &str) -> Result<Map<String, Value>, String> {
    root_map(text, file)
}

/// The document's root mapping as JSON; an empty document is an empty mapping.
fn root_map(text: &str, file: &str) -> Result<Map<String, Value>, String> {
    let text = text.strip_prefix(crate::manifest::BOM).unwrap_or(text);
    let docs =
        YamlLoader::load_from_str(text).map_err(|e| format!("{file} is not valid YAML: {e}"))?;
    match docs.first() {
        None | Some(Yaml::Null) => Ok(Map::new()),
        Some(y @ Yaml::Hash(_)) => match to_json(y) {
            Value::Object(m) => Ok(m),
            _ => unreachable!("a hash converts to an object"),
        },
        Some(_) => Err(format!("{file} is not a mapping")),
    }
}

/// A YAML value as JSON. Mapping keys that aren't strings are written as YAML would show them.
pub(crate) fn to_json(y: &Yaml) -> Value {
    match y {
        Yaml::Real(s) => s
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map_or_else(|| Value::String(s.clone()), Value::Number),
        Yaml::Integer(n) => Value::Number((*n).into()),
        Yaml::String(s) => Value::String(s.clone()),
        Yaml::Boolean(b) => Value::Bool(*b),
        Yaml::Array(a) => Value::Array(a.iter().map(to_json).collect()),
        Yaml::Hash(h) => Value::Object(
            h.iter()
                .map(|(k, v)| {
                    let key = match k {
                        Yaml::String(s) | Yaml::Real(s) => s.clone(),
                        Yaml::Integer(n) => n.to_string(),
                        Yaml::Boolean(b) => b.to_string(),
                        _ => "null".to_string(),
                    };
                    (key, to_json(v))
                })
                .collect(),
        ),
        Yaml::Null | Yaml::Alias(_) | Yaml::BadValue => Value::Null,
    }
}

/// A new `lilith.yaml`, with the workspace id `id` (QA-038).
pub fn new_workspace_yaml(name: &str, created: &str, id: &str) -> String {
    format!(
        "# Workspace settings (I2). Projects inherit `defaults` unless they override them.\n\
         name: {}\n\
         created: {}\n\
         id: {}\n\
         defaults:\n  models: {{}}\n",
        scalar(name),
        scalar(created),
        scalar(id)
    )
}

/// A new `project.yaml`: name, slug, type, `status: active`, `links: []`, created and one
/// comment line, so status changes and new links edit keys that already exist.
pub fn new_project_yaml(slug: &str, name: &str, kind: &str, created: &str) -> String {
    format!(
        "# Project settings (I4). Keys left out inherit the workspace defaults.\n\
         name: {}\n\
         slug: {}\n\
         type: {}\n\
         status: active\n\
         links: []\n\
         created: {}\n",
        scalar(name),
        scalar(slug),
        scalar(kind),
        scalar(created)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yaml_edit::{YamlEdit, apply};
    use serde_json::json;

    const PROJECT: &str = "\
name: Ember Knight
slug: ember-knight
type: game
status: active           # active | paused | archived
models: {image_generate: b}
modules: [direction, style, concept]
qa_profile: strict
pipeline:
  skip_stages: [export]
  extra_reviews: []
  auto_approve: [icon]
links: [lib:pal_ember, proj:sketchbook]
created: 2026-10-12
";

    #[test] // spec: CORE-057
    fn project_layer_is_the_top_level_keys() {
        let p = read_project_yaml(PROJECT).unwrap();
        assert_eq!(p.name.as_deref(), Some("Ember Knight"));
        assert_eq!(p.slug.as_deref(), Some("ember-knight"));
        assert_eq!(p.status.as_deref(), Some("active"));
        assert_eq!(p.modules, ["direction", "style", "concept"]);
        assert_eq!(p.links, ["lib:pal_ember", "proj:sketchbook"]);
        assert_eq!(p.pipeline["extra_reviews"], json!([]));
        let o = &p.overrides;
        assert_eq!(o["models"], json!({"image_generate": "b"}));
        assert_eq!(o["modules"], json!(["direction", "style", "concept"]));
        assert_eq!(o["qa_profile"], json!("strict"));
        assert_eq!(o["skip_stages"], json!(["export"]));
        assert_eq!(o["auto_approve"], json!(["icon"]));
        for not in [
            "name",
            "links",
            "created",
            "pipeline",
            "extra_reviews",
            "status",
        ] {
            assert!(!o.contains_key(not), "{not}");
        }
        assert_eq!(o.len(), 5);

        let ws = "\
# workspace
name: Sample workspace
defaults:
  vcs: git+lfs
  models: {image_generate: a}
  auto_candidate_on_save: true
  pipeline:
    auto_approve: [ui_sprite]
hardware: {gpu: none}
";
        let w = read_workspace_yaml(ws).unwrap();
        assert_eq!(w.name.as_deref(), Some("Sample workspace"));
        assert_eq!(w.defaults["models"], json!({"image_generate": "a"}));
        assert_eq!(w.defaults["auto_candidate_on_save"], json!(true));
        assert_eq!(w.defaults["auto_approve"], json!(["ui_sprite"]));
        assert!(!w.defaults.contains_key("vcs"));
        assert!(!w.defaults.contains_key("pipeline"));
        assert_eq!(w.defaults.len(), 3);

        // A byte-order mark is skipped.
        let with_bom = read_project_yaml(&format!("\u{feff}{PROJECT}")).unwrap();
        assert_eq!(with_bom, p);
        assert_eq!(read_workspace_yaml(&format!("\u{feff}{ws}")).unwrap(), w);

        // Empty files read as empty layers; text that isn't a mapping is an error.
        assert_eq!(read_project_yaml("").unwrap(), ProjectYaml::default());
        assert_eq!(
            read_workspace_yaml("# only a comment\n").unwrap(),
            WorkspaceYaml::default()
        );
        assert!(read_project_yaml("- a\n- b\n").is_err());
        assert!(read_project_yaml("a: [1\n").is_err());
        // Wrong types are skipped, not errors.
        let odd =
            read_project_yaml("name: 3\nmodules: x\nlinks: [a, 2, b]\npipeline: 1\n").unwrap();
        assert_eq!(odd.name, None);
        assert!(odd.modules.is_empty());
        assert_eq!(odd.links, ["a", "b"]);
        assert!(odd.pipeline.is_empty());
    }

    #[test] // spec: CORE-039, CORE-057
    fn new_project_yaml_has_status_links_and_a_comment() {
        let text = new_project_yaml("sketchbook", "Sketchbook", "media", "2026-10-01");
        let p = read_project_yaml(&text).unwrap();
        assert_eq!(p.slug.as_deref(), Some("sketchbook"));
        assert_eq!(p.name.as_deref(), Some("Sketchbook"));
        assert_eq!(p.status.as_deref(), Some("active"));
        assert!(p.links.is_empty());
        assert!(text.lines().any(|l| l == "status: active"), "{text}");
        assert!(text.lines().any(|l| l == "links: []"), "{text}");
        assert!(text.lines().any(|l| l == "type: media"), "{text}");
        assert!(text.lines().any(|l| l == "created: 2026-10-01"), "{text}");
        assert_eq!(text.lines().filter(|l| l.starts_with('#')).count(), 1);
        assert!(!text.contains('\r'));

        let edited = apply(
            &text,
            &[
                YamlEdit::SetScalar {
                    path: vec!["status".into()],
                    value: "paused".into(),
                },
                YamlEdit::AppendToList {
                    path: vec!["links".into()],
                    item: "proj:harbor".into(),
                },
            ],
        )
        .unwrap();
        let p = read_project_yaml(&edited).unwrap();
        assert_eq!(p.status.as_deref(), Some("paused"));
        assert_eq!(p.links, ["proj:harbor"]);
        assert_eq!(edited.lines().count(), text.lines().count());

        // A name that needs quoting is quoted.
        let odd = new_project_yaml("x", "Ünïcödé space: yes", "custom", "2026-10-01");
        assert_eq!(
            read_project_yaml(&odd).unwrap().name.as_deref(),
            Some("Ünïcödé space: yes")
        );

        // The fixture project was written by this function.
        let fixture = include_str!(
            "../../lil-spec-tests/fixtures/sample-workspace/projects/sketchbook/project.yaml"
        );
        assert_eq!(fixture, text);

        let ws = new_workspace_yaml("Ünïcödé space", "2026-10-01", "0123456789abcdef");
        let w = read_workspace_yaml(&ws).unwrap();
        assert_eq!(
            workspace_id_key(&ws).unwrap(),
            WorkspaceIdKey::Valid("0123456789abcdef".into())
        );
        // An all-digit id is quoted, so it reads back as the string it is.
        let digits = new_workspace_yaml("x", "2026-10-01", "1234567890123456");
        assert_eq!(
            workspace_id_key(&digits).unwrap(),
            WorkspaceIdKey::Valid("1234567890123456".into())
        );
        assert_eq!(w.name.as_deref(), Some("Ünïcödé space"));
        assert_eq!(w.defaults["models"], json!({}));
        assert!(ws.lines().any(|l| l.starts_with('#')));
        assert!(ws.lines().any(|l| l == "created: 2026-10-01"));

        assert_eq!(
            PROGRESS_TEMPLATE.replace("<name>", "Sketchbook"),
            include_str!(
                "../../lil-spec-tests/fixtures/sample-workspace/projects/sketchbook/progress.md"
            )
        );
    }

    #[test] // spec: QA-038
    fn workspace_id_key_is_valid_only_as_16_lowercase_hex() {
        use WorkspaceIdKey::{Absent, Malformed, Valid};
        assert_eq!(workspace_id_key("name: x\n").unwrap(), Absent);
        assert_eq!(workspace_id_key("").unwrap(), Absent);
        assert_eq!(
            workspace_id_key("name: x\nid: 0f3a9c2e5b7d4186\n").unwrap(),
            Valid("0f3a9c2e5b7d4186".into())
        );
        assert_eq!(
            workspace_id_key("id: '0123456789012345'\n").unwrap(),
            Valid("0123456789012345".into())
        );
        for bad in [
            "id: 0F3A9C2E5B7D4186",
            "id: 0f3a9c2e5b7d418",
            "id: 0f3a9c2e5b7d41860",
            "id: 0f3a9c2e5b7d418g",
            "id: 0123456789012345",
            "id: ~",
            "id: [a]",
        ] {
            assert!(
                matches!(workspace_id_key(bad).unwrap(), Malformed(_)),
                "{bad}"
            );
        }
        assert!(workspace_id_key("- a list\n").is_err());
        assert!(is_workspace_id("0123456789abcdef"));
        assert!(!is_workspace_id("0123456789ABCDEF"));
    }

    #[test] // spec: CORE-067
    fn hardware_reads_the_three_values_and_skips_other_types() {
        let h = read_hardware("name: x\nhardware:\n  gpu: RTX 5090\n  vram_gb: 32\n  ram_gb: 64\n")
            .unwrap();
        assert_eq!(
            h,
            HardwareYaml {
                gpu: Some("RTX 5090".into()),
                vram_gb: Some(32),
                ram_gb: Some(64)
            }
        );
        let flow = read_hardware("hardware: {gpu: none}\n").unwrap();
        assert_eq!((flow.gpu.as_deref(), flow.vram_gb), (Some("none"), None));
        assert_eq!(read_hardware("name: x\n").unwrap(), HardwareYaml::default());
        let odd = read_hardware("hardware: {gpu: [a], vram_gb: lots, ram_gb: -1}\n").unwrap();
        assert_eq!(odd, HardwareYaml::default());
        assert!(read_hardware("- a\n").is_err());
    }

    #[test] // spec: CORE-025
    fn style_version_needs_a_style_bible() {
        let read = |text: &str| read_project_yaml(text).unwrap().style_version();
        assert_eq!(read("name: a\n"), Ok(None));
        assert_eq!(read("style_version: 3\n"), Ok(None), "no bible, no input");
        assert_eq!(read("style_bible: ''\nstyle_version: 3\n"), Ok(None));
        assert_eq!(read("style_bible: style/bible.md\n"), Ok(Some(1)));
        assert_eq!(
            read("style_bible: style/bible.md\nstyle_version: 2\n"),
            Ok(Some(2))
        );
        assert_eq!(
            read("style_bible: style/bible.md\nstyle_version: 0\n"),
            Ok(Some(0))
        );
        for bad in ["two", "-1", "1.5", "[2]"] {
            let text = format!("style_bible: style/bible.md\nstyle_version: {bad}\n");
            assert!(read(&text).is_err(), "{bad}");
        }
        // A `style_bible` that isn't a path is an error too, not a project without one.
        assert_eq!(read("style_bible:\nstyle_version: 3\n"), Ok(None));
        assert_eq!(
            read("style_bible: [a]\nstyle_version: 3\n"),
            Err(r#"project.yaml's style_bible ["a"] is not a path"#.to_string())
        );
        assert!(read("style_bible: 7\n").is_err());
    }
}
