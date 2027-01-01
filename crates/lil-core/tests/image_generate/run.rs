//! What a job that runs to its end draws and records.

use lil_testkit::files::{sha256_bytes, write_file};
use serde_json::{Value, json};

use super::pictures::*;
use super::recipe::rebuilt;

/// `graph` without the names ComfyUI saves under, which are the job's own.
fn unnamed(graph: &Value) -> Value {
    let mut graph = graph.clone();
    for node in graph.as_object_mut().unwrap().values_mut() {
        node["inputs"]
            .as_object_mut()
            .unwrap()
            .shift_remove("filename_prefix");
    }
    graph
}

/// Three pictures are three takes of one run, each the picture its seed draws, whichever branch
/// ComfyUI ran first; and the recipe alone builds the graph that was sent.
#[test] // spec: IMG-101, IMG-142, CORE-023, PFP-R1, PFP-R4, PFP-R12
fn three_pictures_are_three_takes_of_one_run() {
    for turned_round in [false, true] {
        let mut rig = Rig::new();
        if turned_round {
            // The save nodes by their seeds are only known from a graph, so from one drawn first.
            let _ = rig.ran(request(3));
            let graph = &rig.graphs()[0];
            let saves = [9, 7, 8].map(|seed| save_of(graph, seed));
            rig.fake
                .run_branches_in(&saves.each_ref().map(String::as_str));
        }
        let (called, job) = rig.ran(with(request(3), json!({"negative": "blurry"})));
        assert_eq!(called["seeds"], json!([7, 8, 9]));
        assert_eq!(called["project"], "gallery");
        assert_eq!(called["profile"], PROFILE);

        assert_eq!(job["status"], "succeeded", "{job}");
        assert_eq!(job["kind"], "image.generate");
        assert_eq!(job["lane"], "gpu-heavy");
        assert_eq!(job["project"], called["project"]);
        assert_eq!(job["asset_id"], called["asset_id"]);
        assert_eq!(job["result"]["artifacts"], json!([]));

        let runs = rig.runs(&called);
        assert_eq!(runs.len(), 1, "{runs:?}");
        let run = &runs[0];
        assert_eq!(run["status"], "open");
        let graph = rig.graphs().pop().unwrap();
        assert_eq!(rig.pictures(&called, run, &graph), [7, 8, 9]);

        let result = &job["result"]["structured"];
        let id = run["run_id"].as_str().unwrap();
        let asset = called["asset_id"].as_str().unwrap();
        let path =
            |take: u32| format!("projects/gallery/assets/{asset}/candidates/{id}/{id}_{take}.png");
        assert_eq!(result["run_id"], id);
        assert_eq!(result["files"], json!([path(1), path(2), path(3)]));
        assert_eq!(result["requested"], 3);
        assert_eq!(result["made"], 3);
        assert_eq!(result.get("stopped"), None, "{result}");
        assert_eq!(result["warnings"], json!([]));
        let keys: Vec<&String> = result.as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            [
                "run_id",
                "ref",
                "files",
                "requested",
                "made",
                "handoff",
                "warnings"
            ],
            "nothing of the prompt's own result goes on"
        );
        for file in result["files"].as_array().unwrap() {
            assert!(rig.ws.join(file.as_str().unwrap()).is_file(), "{file}");
        }

        let recipe = &run["recipe"];
        assert_eq!(recipe["seed"], 7);
        assert_eq!(recipe["seeds"], json!([7, 8, 9]));
        assert_eq!(recipe["negative"], "blurry");
        assert!(recipe["environment"].is_object(), "{recipe}");
        assert_eq!(unnamed(&graph), unnamed(&rebuilt(recipe)));

        assert_eq!(rig.output(), [""; 0], "nothing stays with ComfyUI");
        assert_eq!(rig.staged(), [""; 0]);
    }
}

/// The new asset is a plain one that waits for a sign-off, made by who asked, and its first take
/// is what the result's ref names.
#[test] // spec: CORE-023, PFP-R6
fn a_new_asset_is_made_with_its_first_run() {
    let mut rig = Rig::new();
    rig.fake.hold_prompts(true);
    let called = rig.generate(with(request(1), json!({"project": "demo"})));
    rig.until(&called, "executing");
    assert!(
        !rig.asset_dir(&called).exists(),
        "not before there is a run"
    );
    rig.fake.hold_prompts(false);
    let job = rig.done(&called);
    let manifest = rig.manifest(&called).unwrap();
    assert_eq!(manifest["type"], "image");
    assert_eq!(manifest["status"], "candidate");
    assert_eq!(manifest["trust"], Value::Null, "{manifest}");
    let run = &manifest["candidate_runs"][0];
    let result = &job["result"]["structured"];
    let first = result["ref"].as_str().unwrap();
    let file = format!("{}_1.png", run["run_id"].as_str().unwrap());
    assert!(first.ends_with(&file), "{first}");
    assert_eq!(result["ref"], result["handoff"]["refs"][0]);

    let id = called["asset_id"].as_str().unwrap();
    let parts: Vec<&str> = id.split('_').collect();
    let [img, day, minute, tail] = parts[..] else {
        panic!("{id}");
    };
    assert_eq!((img, day.len(), minute.len(), tail.len()), ("img", 8, 4, 4));
}

/// Without a seed each picture gets one of its own, that fits a JavaScript number; and two
/// requests in one minute are two assets.
#[test] // spec: PFP-R2, PFP-R6
fn seeds_and_names_of_two_requests_differ() {
    let mut rig = Rig::new();
    let plain = without(request(3), &["seed", "seed_mode"]);
    let (first, _) = rig.ran(plain.clone());
    let (second, job) = rig.ran(plain);
    assert_ne!(first["asset_id"], second["asset_id"]);
    let mut seeds: Vec<u64> = [&first, &second]
        .iter()
        .flat_map(|c| c["seeds"].as_array().unwrap())
        .map(|s| s.as_u64().unwrap())
        .collect();
    assert!(seeds.iter().all(|s| *s < 1 << 53), "{seeds:?}");
    seeds.sort_unstable();
    seeds.dedup();
    assert_eq!(seeds.len(), 6);
    assert_eq!(job["status"], "succeeded");
    let run = &rig.runs(&second)[0];
    let drawn = rig.pictures(&second, run, &rig.graphs()[1]);
    assert_eq!(json!(drawn), second["seeds"]);
}

/// A second request for an asset is a new round of it; the first stays as it is.
#[test] // spec: CORE-023
fn an_existing_asset_gets_a_new_round() {
    let mut rig = Rig::new();
    let (first, _) = rig.ran(with(request(2), json!({"project": "demo"})));
    let again = json!({"project": "demo", "asset_id": first["asset_id"], "seed": 40});
    let (second, job) = rig.ran(with(request(1), again));
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(second["asset_id"], first["asset_id"]);
    let runs = rig.runs(&first);
    assert_eq!(runs.len(), 2);
    let graphs = rig.graphs();
    assert_eq!(rig.pictures(&first, &runs[0], &graphs[0]), [7, 8]);
    assert_eq!(rig.pictures(&first, &runs[1], &graphs[1]), [40]);
    assert_eq!(job["result"]["structured"]["run_id"], runs[1]["run_id"]);
}

/// At a CFG of 1 or less the negative prompt changes nothing, and the result says so.
#[test] // spec: PFP-R14
fn a_negative_prompt_that_counts_for_nothing_is_said() {
    let mut rig = Rig::new();
    let mut fast = profile();
    fast["draft"]["cfg"] = json!(1.0);
    save_profile(&rig.ws, "fast", &fast);
    let args = with(request(1), json!({"profile": "fast", "negative": "blurry"}));
    let (_, job) = rig.ran(args);
    let warnings = &job["result"]["structured"]["warnings"];
    assert_eq!(warnings.as_array().unwrap().len(), 1, "{job}");
    let said = warnings[0].as_str().unwrap();
    assert!(
        said.contains("`fast`") && !said.contains("blurry"),
        "{said}"
    );
}

/// A model with a schedule of its own, and the adapter that takes it: every picture gets its own
/// seed, and the recipe has the schedule and builds the graph that was sent.
#[test] // spec: IMG-112, IMG-140, IMG-142, PFP-R4, PFP-R12, PFP-R21
fn a_models_own_schedule_is_drawn_with_and_recorded() {
    let mut rig = Rig::new();
    let mut data = profile();
    data["adapter"] = json!("qwen_image_2_1");
    data["draft"] = json!({"steps": 3, "cfg": 1.0, "sampler": "euler", "scheduler": "manual",
                           "sigmas": [1.0, 0.978453, 0.25, 0.0]});
    data["finish"] = Value::Null;
    save_profile(&rig.ws, "scheduled", &data);
    let (called, job) = rig.ran(with(request(3), json!({"profile": "scheduled"})));
    assert_eq!(job["status"], "succeeded", "{job}");
    let run = &rig.runs(&called)[0];
    let graph = rig.graphs().pop().unwrap();
    assert_eq!(rig.pictures(&called, run, &graph), [7, 8, 9]);

    let recipe = &run["recipe"];
    assert_eq!(recipe["sigmas"], data["draft"]["sigmas"]);
    assert_eq!(recipe["scheduler"], "manual");
    assert_eq!(
        recipe["adapter"],
        json!({"id": "qwen_image_2_1", "version": 1})
    );
    assert_eq!(recipe["seeds"], json!([7, 8, 9]));
    assert_eq!(unnamed(&graph), unnamed(&rebuilt(recipe)));
}

/// A file ComfyUI gives from a node that draws no picture, or a second one of a picture, is a
/// fault of the suite. Nothing is recorded, and the pictures stay and are found.
#[test] // spec: CORE-038, PFP-R4
fn an_output_that_is_no_picture_ends_the_job() {
    let mut rig = Rig::new();
    rig.fake.report_extra_output("another.png", true);
    let (called, job) = rig.ran(request(1));
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error"]["code"], "core.bug");
    assert_eq!(rig.runs(&called).len(), 0);
    assert_eq!(rig.staged().len(), 2, "{:?}", rig.staged());
}

/// A job of more pictures may take longer before it counts as slow, and even one picture has a
/// limit.
#[test] // spec: ARCH-072
fn more_pictures_may_take_more_time() {
    let mut rig = Rig::new();
    let mut time = |count: u32| -> u32 {
        let (called, _) = rig.ran(request(count));
        let dir = rig.env.env.workspace_local_dir(&rig.ws).unwrap();
        let db = rusqlite::Connection::open(dir.join("state.db")).unwrap();
        let of_job = "SELECT expected_secs FROM jobs WHERE job_id = ?1";
        let id = called["job_id"].as_str().unwrap();
        db.query_row(of_job, [id], |row| row.get(0)).unwrap()
    };
    let (one, eight) = (time(1), time(8));
    assert!(0 < one && one < eight, "{one} and {eight}");
}

/// The models a job used are in its environment record by the names its arguments list.
#[test] // spec: CORE-130, QA-110
fn the_job_names_its_model_files() {
    let mut rig = Rig::new();
    let mut data = profile();
    let ink = b"an add-on";
    data["add_ons"] = json!([{"name": "style/ink.safetensors", "size": ink.len(),
                              "sha256": sha256_bytes(ink), "strength": 0.8}]);
    save_profile(&rig.ws, "inked", &data);
    write_file(
        &rig.fake.root().join("models/loras/style/ink.safetensors"),
        ink,
    );
    let mut lists = object_info(&["style/ink.safetensors"]);
    // As ComfyUI on Windows lists it.
    let text = lists.to_string().replace("style/ink", r"style\\ink");
    lists = serde_json::from_str(&text).unwrap();
    rig.fake.set_object_info(lists);
    let (called, job) = rig.ran(with(request(1), json!({"profile": "inked"})));
    assert_eq!(job["status"], "succeeded", "{job}");
    let recipe = &rig.runs(&called)[0]["recipe"];
    assert_eq!(recipe["add_ons"][0]["strength"], 0.8, "{recipe}");
}
