//! The graph a profile and a request become (Appendix H "Model profiles", "Picture jobs",
//! "Picture recipes"; PFP-R1, PFP-R8, PFP-R12): its nodes and their ids, the texts in it, and
//! which picture a node belongs to; and the graph of a finish ("Finish"; PFP-R13). No engine runs
//! here: each graph is checked against the node classes as ComfyUI describes them.
//!
//! What is special to the adapter `qwen_image_2_1` is in `image_adapters/qwen_image_2_1.rs`.
//!
//! The whole graphs are the committed files under `tests/image_adapters/`. Set
//! `LIL_BLESS_SNAPSHOTS=1` to rewrite them from the present adapter, then review the diff; a
//! changed graph needs a new adapter version.

#[path = "image_adapters/qwen_image_2_1.rs"]
mod qwen_image_2_1;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use lil_core::image::Installed;
use lil_core::image::adapters::{
    ANIMA_VERSION, Draft, draft_graph, draft_texts, finish_graph, picture_of, version,
};
use lil_protocol::codes;
use lil_schema::model_profile::{FileRole, ModelProfile};
use lil_testkit::fake_comfy::node_classes::{ModelFiles, for_pictures};
use lil_testkit::files::write_file;
use proptest::prelude::*;
use serde_json::{Value, json};

const MODEL: &str = "draw.safetensors";
const ENCODER: &str = "words.safetensors";
const VAE: &str = "pixels.safetensors";
const FINISH_MODEL: &str = "fine.safetensors";
const UPSCALER: &str = "larger.safetensors";
/// One as ComfyUI on Windows spells a file in a folder.
const ADD_ONS: [&str; 2] = ["first.safetensors", r"more\second.safetensors"];

/// Every node class the graphs use. The checks on the real engine look for each of them there.
const NODE_CLASSES: [&str; 20] = [
    "CFGGuider",
    "CLIPLoader",
    "CLIPTextEncode",
    "EmptyLatentImage",
    "ImageScale",
    "ImageUpscaleWithModel",
    "KSampler",
    "KSamplerSelect",
    "LoadImage",
    "LoraLoaderModelOnly",
    "ManualSigmas",
    "RandomNoise",
    "SamplerCustomAdvanced",
    "SaveImage",
    "TextEncodeQwenImage21",
    "UNETLoader",
    "UpscaleModelLoader",
    "VAEDecode",
    "VAEEncode",
    "VAELoader",
];

/// The committed graphs.
const GOLDENS: [&str; 7] = [
    "anima_one",
    "anima_three",
    "anima_add_ons",
    "anima_finish",
    "qwen_image_2_1_one",
    "qwen_image_2_1_three",
    "qwen_image_2_1_add_ons",
];

/// A profile whose quick settings have `cfg` and the given texts.
fn profile(cfg: f64, prefix: &str, negative: &str) -> ModelProfile {
    let file = |role: &str, folder: &str, name: &str| json!({"role": role, "folder": folder, "name": name, "size": 1, "sha256": "a".repeat(64)});
    ModelProfile::parse(&json!({
        "adapter": "anima",
        "dialect": "anima",
        "files": [
            file("model", "diffusion_models", MODEL),
            file("text_encoder", "text_encoders", ENCODER),
            file("vae", "vae", VAE),
        ],
        "draft": {"steps": 8, "cfg": cfg, "sampler": "euler", "scheduler": "simple",
                  "prefix": prefix, "negative": negative},
        "size": {"multiple": 16, "min_side": 512, "max_side": 1536, "presets": [[1024, 1024]]},
        "loras": true,
        "licence": {"name": "A licence", "note": "Any use.", "read": "2026-12-24"},
    }))
    .unwrap()
}

/// [`profile`] with a finish that has texts of its own.
fn finishing() -> ModelProfile {
    let file = |role: &str, name: &str| json!({"role": role, "folder": "x", "name": name, "size": 1, "sha256": "a".repeat(64)});
    let finish = json!({
        "adapter": "anima",
        "dialect": "anima",
        "files": [file("model", MODEL), file("text_encoder", ENCODER), file("vae", VAE)],
        "draft": {"steps": 8, "cfg": 1, "sampler": "euler", "scheduler": "simple",
                  "prefix": "a sketch, ", "negative": "blurry, "},
        "finish": {
            "files": [file("finish_model", FINISH_MODEL), file("upscaler", UPSCALER)],
            "pass": {"steps": 12, "cfg": 4.5, "sampler": "dpmpp_2m", "scheduler": "karras",
                     "prefix": "a painting, ", "negative": "rough, "},
            "scale": 1.5,
            "denoise": 0.35,
        },
        "size": {"multiple": 16, "min_side": 512, "max_side": 1536, "presets": [[1024, 1024]]},
        "loras": true,
        "licence": {"name": "A licence", "note": "Any use.", "read": "2026-12-24"},
    });
    ModelProfile::parse(&finish).unwrap()
}

/// The files of a finish: not the drafts' model.
fn installed_finish(add_ons: &[(&str, f64)]) -> Installed {
    Installed {
        files: vec![
            (FileRole::FinishModel, FINISH_MODEL.into()),
            (FileRole::Upscaler, UPSCALER.into()),
            (FileRole::TextEncoder, ENCODER.into()),
            (FileRole::Vae, VAE.into()),
        ],
        ..installed(add_ons)
    }
}

/// A profile without texts of its own.
fn plain(cfg: f64) -> ModelProfile {
    profile(cfg, "", "")
}

fn installed(add_ons: &[(&str, f64)]) -> Installed {
    Installed {
        files: vec![
            (FileRole::Model, MODEL.into()),
            (FileRole::TextEncoder, ENCODER.into()),
            (FileRole::Vae, VAE.into()),
        ],
        add_ons: add_ons.iter().map(|&(n, s)| (n.to_string(), s)).collect(),
    }
}

fn draft<'a>(prompt: &'a str, negative: &'a str, seeds: &'a [u64]) -> Draft<'a> {
    Draft {
        prompt,
        negative,
        width: 832,
        height: 1216,
        seeds,
    }
}

/// The graph as ComfyUI reads it: written as JSON and read again.
fn sent(p: &ModelProfile, files: &Installed, d: &Draft<'_>) -> Value {
    let graph = draft_graph(p, files, d).unwrap();
    serde_json::from_str(&graph.to_string()).unwrap()
}

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/image_adapters")
        .join(format!("{name}.json"))
}

fn golden(name: &str) -> String {
    let path = golden_path(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("no golden file {} ({e})", path.display()))
        .replace("\r\n", "\n")
}

fn assert_golden(name: &str, graph: &Value) {
    let actual = format!("{}\n", serde_json::to_string_pretty(graph).unwrap());
    if std::env::var_os("LIL_BLESS_SNAPSHOTS").is_some() {
        write_file(&golden_path(name), actual.as_bytes());
        return;
    }
    assert_eq!(actual, golden(name), "golden file {name} differs");
}

/// At a CFG of 1 the negative text that was given isn't in it.
#[test] // spec: IMG-099, IMG-140
fn the_graph_of_one_picture() {
    let d = draft("a red cube on a table", "a blue ball", &[7]);
    assert_golden(
        "anima_one",
        &draft_graph(&plain(1.0), &installed(&[]), &d).unwrap(),
    );
}

#[test] // spec: IMG-099, IMG-142
fn the_graph_of_three_pictures() {
    let d = draft("a red cube on a table", "", &[7, 8, 9]);
    assert_golden(
        "anima_three",
        &draft_graph(&plain(1.0), &installed(&[]), &d).unwrap(),
    );
}

#[test] // spec: IMG-099, IMG-100
fn the_graph_with_add_ons_and_the_profiles_own_texts() {
    let p = profile(4.5, "a sketch, ", "blurry, ");
    let add_ons = installed(&[(ADD_ONS[0], 0.8), (ADD_ONS[1], -0.25)]);
    let d = draft("a red cube on a table", "a blue ball", &[7]);
    assert_golden("anima_add_ons", &draft_graph(&p, &add_ons, &d).unwrap());
}

/// It has the finish's own texts and settings before the person's words, and none of the quick ones;
/// the negative text counts at its CFG.
#[test] // spec: IMG-187, IMG-100, PFP-R13
fn the_graph_of_a_finish() {
    let files = installed_finish(&[(ADD_ONS[0], 0.8), (ADD_ONS[1], -0.25)]);
    let d = draft("a red cube on a table", "a blue ball", &[7]);
    let picture = PathBuf::from("a draft.png");
    let (graph, inputs) = finish_graph(&finishing(), &files, &d, picture.clone()).unwrap();
    assert_golden("anima_finish", &graph);
    // The one file that is sent along goes to the node that loads it.
    let [input] = &inputs[..] else {
        panic!("{inputs:?}");
    };
    assert_eq!(input.path, picture);
    assert_eq!(graph[&input.node]["class_type"], "LoadImage");
    assert!(graph[&input.node]["inputs"][&input.input].is_string());
}

/// What only the caller can see to is a fault in the core, and no message has a text.
#[test] // spec: IMG-187
fn a_finish_makes_one_picture_with_a_profile_that_has_a_finish() {
    let files = installed_finish(&[]);
    let refused = |p: &ModelProfile, files: &Installed, seeds: &[u64]| {
        let d = draft("a cube", "a ball", seeds);
        let error = finish_graph(p, files, &d, PathBuf::new()).unwrap_err();
        assert_eq!(error.code, codes::CORE_BUG.code, "{}", error.message);
        assert!(!error.message.contains("cube") && !error.message.contains("ball"));
        error.message
    };
    let p = finishing();
    refused(&p, &files, &[]);
    refused(&p, &files, &[7, 8]);
    refused(&plain(4.5), &files, &[7]);
    // The drafts' files alone have neither its model nor the upscaler.
    assert!(refused(&p, &installed(&[]), &[7]).contains("`finish_model`"));
    let mut other = p.clone();
    other.adapter = "other".into();
    assert!(refused(&other, &files, &[7]).contains("`other`"));
}

/// Panics unless `value` is what a node class takes as an input it describes as `spec`.
fn assert_fits(place: &str, spec: &Value, value: &Value, graph: &Value, classes: &Value) {
    let Some(kind) = spec[0].as_str() else {
        let offered = spec[0].as_array().unwrap();
        assert!(offered.contains(value), "{place}: {value} isn't offered");
        return;
    };
    match kind {
        // A list as ComfyUI's newer classes describe one.
        "COMBO" => {
            let offered = spec[1]["options"].as_array().unwrap();
            assert!(offered.contains(value), "{place}: {value} isn't offered");
        }
        "INT" => assert!(value.is_u64(), "{place}: {value}"),
        "FLOAT" => assert!(value.is_f64(), "{place}: {value}"),
        "STRING" => assert!(value.is_string(), "{place}: {value}"),
        _ => {
            let from = value[0]
                .as_str()
                .unwrap_or_else(|| panic!("{place}: no link"));
            let slot = usize::try_from(value[1].as_u64().unwrap()).unwrap();
            let class = graph[from]["class_type"]
                .as_str()
                .unwrap_or_else(|| panic!("{place}: there is no node {from}"));
            assert_eq!(classes[class]["output"][slot], kind, "{place}");
        }
    }
}

/// So a wrong name, a forgotten input or a link to the wrong node is found without an engine.
#[test] // spec: IMG-099
fn every_node_fits_its_class() {
    let classes = for_pictures(&ModelFiles {
        diffusion_models: &[MODEL, FINISH_MODEL],
        text_encoders: &[ENCODER],
        vae: &[VAE],
        loras: &ADD_ONS,
        upscale_models: &[UPSCALER],
        input: &["draft.png"],
    });
    let mut used = BTreeSet::new();
    for name in GOLDENS {
        let graph: Value = serde_json::from_str(&golden(name)).unwrap();
        for (id, node) in graph.as_object().unwrap() {
            let class = node["class_type"].as_str().unwrap();
            used.insert(class.to_string());
            let keys: Vec<&String> = node.as_object().unwrap().keys().collect();
            assert_eq!(keys, ["class_type", "inputs"], "{name}, node {id}");
            let required = classes[class]["input"]["required"]
                .as_object()
                .unwrap_or_else(|| panic!("{name}, node {id}: no class {class}"));
            let inputs = node["inputs"].as_object().unwrap();
            for input in required.keys() {
                assert!(inputs.contains_key(input), "{name}, node {id}: no {input}");
            }
            for (input, value) in inputs {
                let place = format!("{name}, node {id}, {input}");
                let spec = required
                    .get(input)
                    .unwrap_or_else(|| panic!("{place}: {class} has no such input"));
                assert_fits(&place, spec, value, &graph, &classes);
            }
        }
    }
    assert_eq!(used.iter().collect::<Vec<_>>(), NODE_CLASSES);
}

/// Panics unless `text` comes back from both text nodes, and the graph is otherwise the one of a
/// plain text: the same nodes, and `text` nowhere else.
fn assert_comes_back(text: &str) {
    let (p, files) = (plain(4.5), installed(&[(ADD_ONS[0], 0.8)]));
    let mut graph = sent(&p, &files, &draft(text, text, &[7, 8]));
    let other = sent(&p, &files, &draft("plain", "plain", &[7, 8]));
    for node in ["4", "5"] {
        assert_eq!(graph[node]["inputs"]["text"], text);
        graph[node]["inputs"]["text"] = json!("plain");
    }
    assert_eq!(graph, other);
}

#[test] // spec: IMG-099, IMG-140
fn a_text_with_signs_that_mean_something_elsewhere_comes_back_unchanged() {
    let long = "a red cube, ".repeat(20_000 / 12 + 1);
    let long: String = long.chars().take(20_000).collect();
    for text in [
        "",
        "  a red cube  ",
        "a \"red\" 'cube'\r\n\ton a table\n",
        "a cube \u{1f9ca} on a table \u{1f468}\u{200d}\u{1f373}",
        "e\u{301} isn't \u{e9}",
        r"<cube> C:\cubes\red \n \u0041 {a|b} (cube:1.2) %date%",
        r#"["4", 0]"#,
        r#""}, "6": {"class_type": "SaveImage""#,
        "\0",
        &long,
    ] {
        assert_comes_back(text);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(lil_testkit::params::proptest_cases()))]

    #[test] // spec: IMG-099, IMG-140
    fn any_text_comes_back_unchanged(
        text in prop::collection::vec(any::<char>(), 0..200),
    ) {
        assert_comes_back(&text.into_iter().collect::<String>());
    }
}

#[test] // spec: IMG-099, IMG-140
fn the_profiles_text_stands_before_the_persons() {
    let texts = |own: &str, given: &str| {
        let texts = draft_texts(&profile(4.5, own, own).draft, given, given);
        assert_eq!(texts.prompt, texts.negative, "both are joined alike");
        texts.prompt
    };
    assert_eq!(texts("a sketch", "a cube"), "a sketch, a cube");
    assert_eq!(texts("a sketch, ", "a cube"), "a sketch, a cube");
    assert_eq!(texts("a sketch ,  ", " a cube, "), "a sketch,  a cube, ");
    assert_eq!(texts("a sketch, ", ""), "a sketch");
    assert_eq!(texts("", ", a cube"), ", a cube");
    assert_eq!(texts(", ", "a cube"), "a cube");
    assert_eq!(texts("", ""), "");
}

/// What the graph gets is what the recipe says.
#[test] // spec: IMG-140
fn at_a_cfg_of_1_or_less_there_is_no_negative_text() {
    for (cfg, negative) in [(0.0, ""), (1.0, ""), (1.01, "blurry, a blue ball")] {
        let p = profile(cfg, "a sketch", "blurry");
        let texts = draft_texts(&p.draft, "a cube", "a blue ball");
        assert_eq!(texts.prompt, "a sketch, a cube");
        assert_eq!(texts.negative, negative, "at {cfg}");
        let graph = sent(&p, &installed(&[]), &draft("a cube", "a blue ball", &[7]));
        assert_eq!(graph["4"]["inputs"]["text"], texts.prompt);
        assert_eq!(graph["5"]["inputs"]["text"], texts.negative);
    }
}

/// From the node that saves a picture back to the seed it was drawn with.
#[test] // spec: IMG-142
fn each_picture_is_drawn_with_its_own_seed() {
    let seeds = [(1 << 53) - 1, 0, 7, 8, 7, 1 << 40, 3, 2];
    let graph = sent(&plain(1.0), &installed(&[]), &draft("a cube", "", &seeds));
    let from =
        |node: &Value, input: &str| graph[node["inputs"][input][0].as_str().unwrap()].clone();
    let mut pictures = Vec::new();
    for (id, node) in graph.as_object().unwrap() {
        if node["class_type"] != "SaveImage" {
            continue;
        }
        let picture = picture_of(id).unwrap();
        let sampler = from(&from(node, "images"), "samples");
        let seed = sampler["inputs"]["seed"].as_u64();
        assert_eq!(seed, Some(seeds[picture as usize - 1]), "picture {picture}");
        pictures.push(picture);
    }
    assert_eq!(pictures, [1, 2, 3, 4, 5, 6, 7, 8]);
}

#[test] // spec: IMG-142
fn a_node_says_which_picture_it_belongs_to() {
    for (node, picture) in [("100", 1), ("103", 1), ("201", 2), ("803", 8)] {
        assert_eq!(picture_of(node), Some(picture), "{node}");
    }
    for node in [
        "",
        "0",
        "5",
        "99",
        "900",
        "0100",
        "+100",
        "-100",
        " 100",
        "100 ",
        "100:1",
        "1e2",
        "abc",
        "100000000000",
    ] {
        assert_eq!(picture_of(node), None, "{node}");
    }
}

/// The first of two files with one role is loaded.
#[test] // spec: IMG-099
fn a_role_is_loaded_once() {
    let mut files = installed(&[]);
    files
        .files
        .push((FileRole::Vae, "other.safetensors".into()));
    let graph = sent(&plain(1.0), &files, &draft("a cube", "", &[7]));
    assert_eq!(graph["3"]["inputs"]["vae_name"], VAE);
}

/// 90 fit between the shared nodes and the first picture; none is left out in silence.
#[test] // spec: IMG-099, IMG-100
fn more_add_ons_than_there_are_ids_are_refused() {
    let d = draft("a cube", "", &[7]);
    let graph = sent(&plain(1.0), &installed(&[(ADD_ONS[0], 0.5); 90]), &d);
    assert_eq!(graph["101"]["inputs"]["model"], json!(["99", 0]));
    let error = draft_graph(&plain(1.0), &installed(&[(ADD_ONS[0], 0.5); 91]), &d).unwrap_err();
    assert_eq!(error.code, codes::PARAMS_INVALID.code);
    assert!(
        error.message.contains("91") && error.message.contains("90"),
        "{}",
        error.message
    );
}

/// What a caller has to see to is a fault in the core, not a panic, and no message has a text.
#[test] // spec: IMG-099
fn what_a_caller_has_to_see_to_is_a_bug() {
    let (p, files) = (plain(4.5), installed(&[]));
    let refused = |p: &ModelProfile, files: &Installed, seeds: &[u64]| {
        let error = draft_graph(p, files, &draft("a cube", "a ball", seeds)).unwrap_err();
        assert_eq!(error.code, codes::CORE_BUG.code, "{}", error.message);
        assert!(!error.message.contains("cube") && !error.message.contains("ball"));
        error.message
    };
    refused(&p, &files, &[]);
    assert!(refused(&p, &files, &[7; 9]).contains('9'));
    for (i, role) in ["model", "text_encoder", "vae"].into_iter().enumerate() {
        let mut fewer = files.clone();
        fewer.files.remove(i);
        let said = refused(&p, &fewer, &[7]);
        assert!(said.contains(&format!("`{role}`")), "{said}");
    }
    let mut other = p.clone();
    other.adapter = "other".into();
    assert!(refused(&other, &files, &[7]).contains("`other`"));
    assert_eq!(version(&other).unwrap_err().code, codes::CORE_BUG.code);
    assert_eq!(version(&p).unwrap(), ANIMA_VERSION);
}
