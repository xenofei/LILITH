//! What a run keeps of its pictures' making (Appendix H "Picture recipes"; PFP-R12), and that
//! the graph can be built again from that alone.

use lil_core::image::Installed;
use lil_core::image::adapters::{Draft, draft_graph};
use lil_core::image::recipe::{UsedProfile, draft_recipe};
use lil_schema::model_profile::{FileRole, ModelProfile};
use serde_json::{Value, json};

/// The graph `recipe` describes, built with nothing but the recipe.
pub(crate) fn rebuilt(recipe: &Value) -> Value {
    let list = |key: &str| recipe[key].as_array().unwrap().clone();
    let file = |m: &Value| json!({"role": m["role"], "folder": "x", "name": "x", "size": 1, "sha256": m["sha256"]});
    let profile = ModelProfile::parse(&json!({
        "adapter": recipe["adapter"]["id"],
        "dialect": "anima",
        "files": list("models").iter().map(file).collect::<Vec<_>>(),
        "draft": {"steps": recipe["steps"], "cfg": recipe["cfg"], "sampler": recipe["sampler"],
                  "scheduler": recipe["scheduler"], "sigmas": recipe["sigmas"],
                  "prefix": recipe["prefix"],
                  "negative": recipe["negative_prefix"]},
        "size": {"multiple": 16, "min_side": 512, "max_side": 1536, "presets": [[1024, 1024]]},
        "loras": true,
        "licence": recipe["licence"],
    }))
    .unwrap();
    let text = |v: &Value| v.as_str().unwrap().to_string();
    let role = |v: &Value| match v.as_str().unwrap() {
        "model" => FileRole::Model,
        "text_encoder" => FileRole::TextEncoder,
        "vae" => FileRole::Vae,
        other => panic!("{other}"),
    };
    let files = Installed {
        files: list("models")
            .iter()
            .map(|m| (role(&m["role"]), text(&m["name"])))
            .collect(),
        add_ons: list("add_ons")
            .iter()
            .map(|a| (text(&a["name"]), a["strength"].as_f64().unwrap()))
            .collect(),
    };
    let seeds: Vec<u64> = list("seeds").iter().map(|s| s.as_u64().unwrap()).collect();
    let side = |key: &str| u32::try_from(recipe[key].as_u64().unwrap()).unwrap();
    let draft = Draft {
        prompt: recipe["prompt"].as_str().unwrap(),
        negative: recipe["negative"].as_str().unwrap(),
        width: side("width"),
        height: side("height"),
        seeds: &seeds,
    };
    draft_graph(&profile, &files, &draft).unwrap()
}

/// A profile with an add-on and texts of its own, whose quick settings have `cfg`.
fn profile(cfg: f64) -> ModelProfile {
    let file = |role: &str, sha: &str| json!({"role": role, "folder": role, "name": format!("a/{role}.safetensors"), "size": 1, "sha256": sha.repeat(64)});
    ModelProfile::parse(&json!({
        "adapter": "anima",
        "dialect": "anima",
        "files": [file("model", "a"), file("text_encoder", "b"), file("vae", "c")],
        "draft": {"steps": 8, "cfg": cfg, "sampler": "euler", "scheduler": "simple",
                  "prefix": "ink", "negative": "blurry"},
        "size": {"multiple": 16, "min_side": 512, "max_side": 1536, "presets": [[1024, 1024]]},
        "loras": true,
        "add_ons": [{"sha256": "d".repeat(64), "size": 1, "name": "one.safetensors",
                     "strength": 0.8}],
        "licence": {"name": "A licence", "note": "Any use.", "flags": ["non_commercial"],
                    "read": "2026-12-24"},
    }))
    .unwrap()
}

/// The recipe of two pictures whose graph is `graph`, of which the second is the first take.
fn recipe_and_graph(cfg: f64) -> (Value, Value) {
    let profile = profile(cfg);
    let files = Installed {
        files: vec![
            (FileRole::Model, r"a\model.safetensors".into()),
            (FileRole::TextEncoder, "words.safetensors".into()),
            (FileRole::Vae, "pixels.safetensors".into()),
        ],
        add_ons: vec![(r"more\one.safetensors".into(), 0.8)],
    };
    let draft = Draft {
        prompt: "a red cube on a table",
        negative: "a blue ball",
        width: 832,
        height: 1216,
        seeds: &[7, 8],
    };
    let used = UsedProfile {
        id: "mine",
        hash: "the hash",
        profile: &profile,
    };
    let recipe = draft_recipe(&used, &files, &draft, 8, Some(json!({"python": "3"}))).unwrap();
    (recipe, draft_graph(&profile, &files, &draft).unwrap())
}

#[test] // spec: IMG-140, CORE-174, PFP-R12
fn a_recipe_holds_every_value_and_whose_words_the_texts_are() {
    let (recipe, _) = recipe_and_graph(4.0);
    let model = |role: &str, name: &str, sha: &str| json!({"role": role, "name": name, "sha256": sha.repeat(64)});
    let expected = json!({
        "tool": "comfyui",
        "source": "image.generate",
        "model": r"a\model.safetensors",
        "seed": 8,
        "prompt": "a red cube on a table",
        "negative": "a blue ball",
        "steps": 8,
        "cfg": 4.0,
        "sampler": "euler",
        "scheduler": "simple",
        "width": 832,
        "height": 1216,
        "pass": "draft",
        "seeds": [7, 8],
        "prefix": "ink",
        "negative_prefix": "blurry",
        "profile": {"id": "mine", "hash": "the hash"},
        "adapter": {"id": "anima", "version": 1},
        "models": [
            model("model", r"a\model.safetensors", "a"),
            model("text_encoder", "words.safetensors", "b"),
            model("vae", "pixels.safetensors", "c"),
        ],
        "add_ons": [{"name": r"more\one.safetensors", "sha256": "d".repeat(64), "strength": 0.8}],
        "licence": {"name": "A licence", "note": "Any use.", "flags": ["non_commercial"],
                    "read": "2026-12-24"},
        "environment": {"python": "3"},
    });
    assert_eq!(recipe, expected);
}

#[test] // spec: IMG-140
fn at_a_cfg_of_one_a_recipe_has_no_negative_text() {
    let (recipe, _) = recipe_and_graph(1.0);
    assert_eq!(recipe["negative"], "");
    assert_eq!(recipe["negative_prefix"], "");
    assert_eq!(recipe["prefix"], "ink");
}

#[test] // spec: IMG-140, PFP-R12
fn a_recipe_builds_the_same_graph_again() {
    for cfg in [1.0, 4.0] {
        let (recipe, graph) = recipe_and_graph(cfg);
        // As it stands in a manifest: written and read again.
        let recipe: Value = serde_json::from_str(&recipe.to_string()).unwrap();
        assert_eq!(rebuilt(&recipe), graph);
    }
}
