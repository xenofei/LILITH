//! From a take to the finished picture beside it.

use lil_core::diagnostics::STORE_FILE;
use lil_core::image::Installed;
use lil_core::image::adapters::{Draft as Request, finish_graph};
use lil_schema::model_profile::{FileRole, ModelProfile};
use lil_testkit::files::{sha256_bytes, write_file};

use super::*;

/// `graph` without the names that are the job's own: those ComfyUI saves and has uploaded.
fn unnamed(graph: &Value) -> Value {
    let mut graph = graph.clone();
    for node in graph.as_object_mut().unwrap().values_mut() {
        let loads = node["class_type"] == "LoadImage";
        let inputs = node["inputs"].as_object_mut().unwrap();
        inputs.shift_remove("filename_prefix");
        if loads {
            inputs.shift_remove("image");
        }
    }
    graph
}

/// The graph `recipe` describes, built with nothing but the recipe.
fn rebuilt(recipe: &Value) -> Value {
    let list = |key: &str| recipe[key].as_array().unwrap().clone();
    let file = |role: &Value| json!({"role": role, "folder": "x", "name": "x", "size": 1, "sha256": "a".repeat(64)});
    let models = list("models");
    let own = |m: &&Value| ["finish_model", "upscaler"].contains(&m["role"].as_str().unwrap());
    let (of_finish, shared): (Vec<&Value>, Vec<&Value>) = models.iter().partition(own);
    let files = |of: Vec<&Value>| of.iter().map(|m| file(&m["role"])).collect::<Vec<_>>();
    let mut of_drafts = files(shared);
    of_drafts.push(file(&json!("model")));
    let pass = json!({"steps": recipe["steps"], "cfg": recipe["cfg"],
        "sampler": recipe["sampler"], "scheduler": recipe["scheduler"],
        "prefix": recipe["prefix"], "negative": recipe["negative_prefix"]});
    let profile = ModelProfile::parse(&json!({
        "adapter": recipe["adapter"]["id"],
        "dialect": "anima",
        "files": of_drafts,
        "draft": pass,
        "finish": {"files": files(of_finish), "pass": pass, "scale": recipe["scale"],
                   "denoise": recipe["denoise"]},
        "size": {"multiple": 16, "min_side": 512, "max_side": 1536, "presets": [[1024, 1024]]},
        "loras": true,
        "licence": recipe["licence"],
    }))
    .unwrap();
    let text = |v: &Value| v.as_str().unwrap().to_string();
    let role = |v: &Value| match v.as_str().unwrap() {
        "finish_model" => FileRole::FinishModel,
        "upscaler" => FileRole::Upscaler,
        "text_encoder" => FileRole::TextEncoder,
        "vae" => FileRole::Vae,
        other => panic!("{other}"),
    };
    let add_ons = list("add_ons");
    let files = Installed {
        files: models
            .iter()
            .map(|m| (role(&m["role"]), text(&m["name"])))
            .collect(),
        add_ons: add_ons
            .iter()
            .map(|a| (text(&a["name"]), a["strength"].as_f64().unwrap()))
            .collect(),
    };
    let seeds: Vec<u64> = list("seeds").iter().map(|s| s.as_u64().unwrap()).collect();
    let side = |key: &str| u32::try_from(recipe[key].as_u64().unwrap()).unwrap();
    let request = Request {
        prompt: recipe["prompt"].as_str().unwrap(),
        negative: recipe["negative"].as_str().unwrap(),
        width: side("width"),
        height: side("height"),
        seeds: &seeds,
    };
    let (graph, _) = finish_graph(&profile, &files, &request, "a draft.png".into()).unwrap();
    graph
}

/// The second take of three is finished into a run of its own: with its own seed and the texts of
/// its recipe, one and a half times as large, from the very file; and the recipe alone builds the
/// graph again. The draft and its run stay as they were, with nothing beside them.
#[test] // spec: IMG-187, IMG-140, CORE-023, PFP-R12, PFP-R13
fn a_take_becomes_a_finished_picture() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    let bytes = std::fs::read(&draft.file).unwrap();
    let run_dir = draft.file.parent().unwrap().to_path_buf();
    let (beside, first) = (names(&run_dir), rig.runs(&draft.called).remove(0));

    let called = rig.finish(&draft.r#ref);
    let keys: Vec<&String> = called.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["job_id", "project", "asset_id", "profile"]);
    assert_eq!(called["asset_id"], draft.called["asset_id"]);
    assert_eq!(called["project"], draft.called["project"]);
    assert_eq!(called["profile"], PROFILE);
    let job = rig.done(&called);
    let run = finished(&rig, &draft, &called, &job, 8);
    assert_eq!(
        (&job["kind"], &job["lane"]),
        (&json!("image.finish"), &json!("gpu-heavy"))
    );
    assert_eq!(job["result"]["structured"]["warnings"], json!([]), "{job}");
    assert_eq!(run["status"], "open");

    let runs = rig.runs(&draft.called);
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0], first, "the draft's run is as it was");
    assert_eq!(names(&run_dir), beside);
    assert!(std::fs::read(&draft.file).unwrap() == bytes);

    let graph = rig.graph_of(&called);
    let sent = graph["6"]["inputs"]["image"].as_str().unwrap();
    let sent = std::fs::read(rig.fake.root().join("input").join(sent)).unwrap();
    assert!(sent == bytes, "ComfyUI got the draft itself");
    assert_eq!(
        loads(&graph),
        [
            "fine.safetensors",
            "larger.safetensors",
            "pixels.safetensors",
            "words.safetensors"
        ]
    );
    assert_eq!(graph["4"]["inputs"]["text"], "a red cube on a table");
    assert_eq!(graph["5"]["inputs"]["text"], "a blue ball");
    let scaled = &graph["9"]["inputs"];
    assert_eq!(
        (&scaled["width"], &scaled["height"]),
        (&json!(768), &json!(1152))
    );

    let recipe = &run["recipe"];
    assert_eq!(unnamed(&graph), unnamed(&rebuilt(recipe)));
    let of_draft = json!({"ref": draft.r#ref, "sha256": sha256_bytes(&bytes),
                          "recipe": first["recipe"]});
    let mut expected = json!({
        "source": "image.finish", "pass": "finish", "model": "fine.safetensors",
        "seed": 8, "seeds": [8], "width": 768, "height": 1152, "steps": 12, "cfg": 4.5,
        "scale": 1.5, "denoise": 0.35, "draft": of_draft,
        "prompt": "a red cube on a table", "negative": "a blue ball",
        "profile": first["recipe"]["profile"],
    });
    for (key, value) in expected.as_object_mut().unwrap() {
        assert_eq!(recipe[key.as_str()], *value, "{key}");
    }
    let roles: Vec<&Value> = recipe["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| &m["role"])
        .collect();
    assert_eq!(roles, ["finish_model", "upscaler", "text_encoder", "vae"]);
    assert!(recipe["environment"].is_object(), "{recipe}");
}

/// The add-on of [`with_an_add_on`].
const INK: (&str, &[u8]) = ("ink.safetensors", b"an add-on");

/// A core whose profile has an add-on.
fn with_an_add_on() -> Rig {
    let rig = Rig::new();
    let (name, ink) = INK;
    let mut data = profile();
    data["add_ons"] = json!([{"name": name, "size": ink.len(),
                              "sha256": sha256_bytes(ink), "strength": 0.8}]);
    save_profile(&rig.ws, PROFILE, &data);
    write_file(&rig.fake.root().join("models/loras").join(name), ink);
    rig.fake.set_object_info(object_info(&[name]));
    rig
}

/// An add-on of the profile is in the draft's graph and in the finish's.
#[test] // spec: IMG-187, IMG-099, PFP-R13
fn an_add_on_is_in_both_graphs() {
    let mut rig = with_an_add_on();
    let draft = draft(&mut rig);
    let called = rig.finish(&draft.r#ref);
    let job = rig.done(&called);
    let run = finished(&rig, &draft, &called, &job, 8);
    for graph in [rig.graph_of(&draft.called), rig.graph_of(&called)] {
        assert_eq!(graph["10"]["class_type"], "LoraLoaderModelOnly", "{graph}");
        assert_eq!(graph["10"]["inputs"]["strength_model"], 0.8);
        assert_eq!(graph["101"]["inputs"]["model"], json!(["10", 0]));
    }
    assert_eq!(
        run["recipe"]["add_ons"],
        rig.runs(&draft.called)[0]["recipe"]["add_ons"]
    );
    assert_eq!(
        unnamed(&rig.graph_of(&called)),
        unnamed(&rebuilt(&run["recipe"]))
    );
}

/// The model files in the environment record of the job that `called` named, as (name, SHA-256).
fn recorded_models(rig: &Rig, called: &Value) -> Vec<(String, String)> {
    let diagnostics = rig.core.core().diagnostics().unwrap();
    diagnostics.store().flush();
    let file = rig.env.env.local_dir().join(STORE_FILE);
    let of_job = "SELECT record FROM env_records WHERE hash = \
                  (SELECT env_hash FROM runs WHERE key = ?1)";
    let id = called["job_id"].as_str().unwrap();
    let record: String = rusqlite::Connection::open(file)
        .unwrap()
        .query_row(of_job, [id], |row| row.get(0))
        .unwrap();
    let record: Value = serde_json::from_str(&record).unwrap();
    let text = |v: &Value| v.as_str().unwrap().to_string();
    let models = record["models"].as_array().unwrap().iter();
    models
        .map(|m| (text(&m["id"]), text(&m["sha256"])))
        .collect()
}

/// The environment record of each job names the files it loads, the add-on among them: a finish has
/// its own model and the upscaler, and not the draft's model.
#[test] // spec: CORE-130, QA-110
fn each_job_records_the_files_it_loads() {
    let mut rig = with_an_add_on();
    // The hashes are the inventory's.
    until("the models are read", || {
        let status = rig.pipe.tool_ok("engines.status", json!({}), None);
        status["engines"][0]["inventory"].is_object()
    });
    let draft = draft(&mut rig);
    let called = rig.finish(&draft.r#ref);
    rig.done(&called);
    let [model, words, pixels] = FILES.map(|(_, _, name, content)| (name, content));
    let [fine, larger] = FINISH_FILES.map(|(_, _, name, content)| (name, content));
    for (called, files) in [
        (&draft.called, vec![model, INK, pixels, words]),
        (&called, vec![fine, INK, larger, pixels, words]),
    ] {
        let of = |(name, content): (&str, &[u8])| (name.to_string(), sha256_bytes(content));
        let files: Vec<_> = files.into_iter().map(of).collect();
        assert_eq!(recorded_models(&rig, called), files);
    }
}

/// The profile was changed after the draft was drawn: the picture is finished with the present one,
/// and the result says so without a word of the prompt.
#[test] // spec: IMG-187, PFP-R13
fn a_changed_profile_is_used_as_it_is_now() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    let mut data = profile();
    data["finish"]["pass"]["steps"] = json!(20);
    save_profile(&rig.ws, PROFILE, &data);
    let called = rig.finish(&draft.r#ref);
    let job = rig.done(&called);
    let run = finished(&rig, &draft, &called, &job, 8);
    assert_eq!(rig.graph_of(&called)["101"]["inputs"]["steps"], 20);
    let then = &rig.runs(&draft.called)[0]["recipe"]["profile"];
    let now = &run["recipe"]["profile"];
    assert_eq!(then["id"], now["id"]);
    assert_ne!(then["hash"], now["hash"]);
    let warnings = job["result"]["structured"]["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{job}");
    let said = warnings[0].as_str().unwrap();
    assert!(said.contains(&format!("`{PROFILE}` was changed")), "{said}");
    assert!(!said.contains("cube"), "{said}");
}

/// A ref that names the asset as it was called before leads to where it is now.
#[test] // spec: IMG-187, ARCH-125
fn an_old_name_of_the_asset_is_followed() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    let asset = draft.called["asset_id"].as_str().unwrap();
    let text = format!(
        "redirects:\n  - from: gallery/old_name\n    to: gallery/{asset}\n    \
         moved_utc: 2026-12-24T10:00:00Z\n    by: cli\n"
    );
    write_file(&rig.ws.join("registry/redirects.yaml"), text.as_bytes());
    let called = rig.finish(&draft.r#ref.replace(asset, "old_name"));
    assert_eq!(called["asset_id"], asset);
    let job = rig.done(&called);
    let run = finished(&rig, &draft, &called, &job, 8);
    assert_eq!(run["recipe"]["draft"]["ref"], draft.r#ref);
}

/// A call holds only a ref, so all finishes have one estimate, which the call and its job agree on.
#[test] // spec: CORE-161
fn every_finish_has_one_estimate() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    let mut estimate = |picture: &str| {
        let call = json!({"tool": "image.finish", "args": {"ref": picture}});
        rig.pipe.tool_ok("job.estimate", call, None)
    };
    let unknown = estimate(&draft.r#ref);
    assert_eq!(estimate("another"), unknown);
    // The fewest runs an estimate is made of.
    for _ in 0..3 {
        let called = rig.finish(&draft.r#ref);
        rig.done(&called);
    }
    let call = json!({"tool": "image.finish", "args": {"ref": draft.r#ref}});
    assert_ne!(rig.pipe.tool_ok("job.estimate", call, None), unknown);
}
