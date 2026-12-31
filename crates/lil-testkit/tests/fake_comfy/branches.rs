//! Prompts with several branches: which picture belongs to which seed, the order of the branches,
//! and what stays when a prompt stops after some of its outputs.

use lil_testkit::fake_comfy::node_classes::{self, ModelFiles};
use lil_testkit::{FakeFailure, png};

use super::*;

/// A text-to-image graph with one branch per seed behind shared loaders and texts: branch `k`
/// (from 1) has the ids `k00` (latent) to `k03` (save).
fn pictures(seeds: &[u64]) -> Value {
    let mut g = json!({
        "1": {"class_type": "UNETLoader",
              "inputs": {"unet_name": "model.safetensors", "weight_dtype": "default"}},
        "2": {"class_type": "CLIPLoader",
              "inputs": {"clip_name": "text.safetensors", "type": "qwen_image"}},
        "3": {"class_type": "VAELoader", "inputs": {"vae_name": "vae.safetensors"}},
        "4": {"class_type": "LoraLoaderModelOnly",
              "inputs": {"model": ["1", 0], "lora_name": "add-on.safetensors",
                         "strength_model": 1.0}},
        "5": {"class_type": "CLIPTextEncode",
              "inputs": {"text": "a red cube on a table", "clip": ["2", 0]}},
        "6": {"class_type": "CLIPTextEncode", "inputs": {"text": "", "clip": ["2", 0]}},
    });
    for (i, seed) in seeds.iter().enumerate() {
        let id = |n: usize| ((i + 1) * 100 + n).to_string();
        g[id(0)] = json!({"class_type": "EmptyLatentImage",
            "inputs": {"width": 1024, "height": 1024, "batch_size": 1}});
        g[id(1)] = json!({"class_type": "KSampler",
            "inputs": {"model": ["4", 0], "seed": seed, "steps": 2, "cfg": 1.0,
                       "sampler_name": "euler", "scheduler": "simple", "positive": ["5", 0],
                       "negative": ["6", 0], "latent_image": [id(0), 0], "denoise": 1.0}});
        g[id(2)] = json!({"class_type": "VAEDecode",
            "inputs": {"samples": [id(1), 0], "vae": ["3", 0]}});
        g[id(3)] = json!({"class_type": "SaveImage",
            "inputs": {"images": [id(2), 0], "filename_prefix": "lil_b_"}});
    }
    g
}

fn post(fake: &FakeComfy, id: &str, graph: &Value) {
    let body = json!({"prompt": graph, "client_id": "suite", "prompt_id": id});
    let (status, answer) = http(fake.port(), "POST", "/prompt", Some(&body));
    assert_eq!(status, 200, "{answer}");
}

/// The history entry of the prompt `id`, once it has ended.
fn ended(fake: &FakeComfy, id: &str) -> Value {
    let mut entry = Value::Null;
    wait_until("the prompt has ended", || {
        entry = get(fake, &format!("/history/{id}"))[id].clone();
        !entry.is_null()
    });
    entry
}

/// The saved file's bytes of the output `node` in the history entry `entry`.
fn saved(fake: &FakeComfy, entry: &Value, node: &str) -> Vec<u8> {
    let image = &entry["outputs"][node]["images"][0];
    let name = image["filename"]
        .as_str()
        .unwrap_or_else(|| panic!("no output {node}: {entry}"));
    std::fs::read(fake.output_dir().join(name)).unwrap()
}

#[test] // spec: QA-066
fn each_branch_saves_the_picture_of_its_seed() {
    let fake = FakeComfy::start();
    let graph = pictures(&[7, 8, 7]);
    let id = uuid(41);
    post(&fake, &id, &graph);
    let entry = ended(&fake, &id);
    let [a, b, c] = ["103", "203", "303"].map(|node| {
        let bytes = saved(&fake, &entry, node);
        assert_eq!(bytes, fake.picture(&graph, node), "{node}");
        bytes
    });
    assert_eq!(png::size(&a), (8, 8));
    assert_ne!(a, b, "another seed");
    assert_eq!(a, c, "the same inputs under other node ids");
}

#[test] // spec: QA-066
fn a_picture_depends_on_everything_that_leads_to_it() {
    let fake = FakeComfy::start();
    let graph = pictures(&[7]);
    let before = fake.picture(&graph, "103");
    for (node, input, value) in [
        ("5", "text", json!("a blue cube on a table")),
        ("6", "text", json!("blurry")),
        ("100", "width", json!(832)),
        ("101", "denoise", json!(0.65)),
        ("4", "strength_model", json!(0.8)),
    ] {
        let mut other = graph.clone();
        other[node]["inputs"][input] = value;
        assert_ne!(fake.picture(&other, "103"), before, "{node} {input}");
    }
    let mut renamed = graph.clone();
    renamed["103"]["inputs"]["filename_prefix"] = json!("another_job_");
    assert_eq!(fake.picture(&renamed, "103"), before, "the file's name");

    // An input picture counts by its bytes, not by its name.
    let load = |name: &str| {
        json!({"1": {"class_type": "LoadImage", "inputs": {"image": name}},
               "2": {"class_type": "SaveImage",
                     "inputs": {"images": ["1", 0], "filename_prefix": "p"}}})
    };
    for (name, bytes) in [("a.png", b"one"), ("b.png", b"two"), ("c.png", b"one")] {
        std::fs::write(fake.root().join("input").join(name), bytes).unwrap();
    }
    let of = |name: &str| fake.picture(&load(name), "2");
    assert_ne!(of("a.png"), of("b.png"));
    assert_eq!(of("a.png"), of("c.png"));
}

/// A release that comes before the prompt waits counts too: a test sees a saved file sooner than
/// the wait after it.
#[test] // spec: QA-066
fn a_release_ahead_of_the_wait_counts() {
    let fake = FakeComfy::start();
    let graph = pictures(&[7, 8]);
    let (first, second) = (uuid(51), uuid(52));
    fake.hold_next_after(0);
    post(&fake, &first, &graph);
    fake.hold_next_after(1);
    post(&fake, &second, &graph);
    fake.release(&second);
    fake.release(&first);
    saved(&fake, &ended(&fake, &second), "203");
}

/// A prompt let go up to its next output waits there again.
#[test] // spec: QA-066
fn a_prompt_goes_on_one_output_at_a_time() {
    let fake = FakeComfy::start();
    let id = uuid(53);
    fake.hold_next_after(1);
    post(&fake, &id, &pictures(&[1, 2, 3]));
    for outputs in 1..=3 {
        if outputs > 1 {
            fake.release_until(&id, Some(outputs));
        }
        wait_until("the next output is saved", || {
            get(&fake, &format!("/api/jobs/{id}"))["outputs_count"] == outputs
        });
        assert_eq!(queue_ids(&fake), (vec![id.clone()], vec![]), "it waits");
    }
    fake.release(&id);
    assert_eq!(ended(&fake, &id)["status"]["status_str"], "success");
}

/// The `executing` node ids of the prompt `id`, in order, up to its end.
fn executed_order(ws: &mut Ws, id: &str) -> Vec<String> {
    let Ws { rt, stream } = ws;
    rt.block_on(async {
        let mut order = Vec::new();
        loop {
            let message = tokio::time::timeout(DEADLINE, stream.next())
                .await
                .expect("a message within the deadline")
                .expect("the connection is open")
                .expect("a message");
            let Message::Text(text) = message else {
                continue;
            };
            let v: Value = serde_json::from_str(text.as_str()).unwrap();
            if v["type"] != "executing" || v["data"]["prompt_id"] != id {
                continue;
            }
            match v["data"]["node"].as_str() {
                Some(node) => order.push(node.to_string()),
                None => return order,
            }
        }
    })
}

#[test] // spec: QA-066
fn a_branch_is_saved_before_the_next_one_starts() {
    let fake = FakeComfy::start();
    let mut ws = Ws::connect(&fake, "suite");
    let id = uuid(42);
    post(&fake, &id, &pictures(&[1, 2]));
    assert_eq!(
        executed_order(&mut ws, &id),
        [
            "1", "2", "3", "4", "5", "6", "100", "101", "102", "103", // the first picture
            "200", "201", "202", "203",
        ]
    );
}

/// ComfyUI promises no order of the branches, so a test gives it: the outputs are made, and
/// counted for a stop, in that order.
#[test] // spec: QA-066
fn a_test_gives_the_order_of_the_branches() {
    let fake = FakeComfy::start();
    let graph = pictures(&[1, 2, 3]);
    for (n, (order, first)) in [
        (vec!["303", "103"], vec!["303", "103"]),
        (vec!["203", "9"], vec!["203", "103"]),
        (vec![], vec!["103", "203"]),
    ]
    .into_iter()
    .enumerate()
    {
        fake.run_branches_in(&order);
        fake.fail_next_after(2, FakeFailure::Oom);
        let id = uuid(70 + u32::try_from(n).unwrap());
        post(&fake, &id, &graph);
        let entry = ended(&fake, &id);
        let outputs: Vec<&String> = entry["outputs"].as_object().unwrap().keys().collect();
        assert_eq!(outputs, first, "{order:?}");
        for node in first {
            assert_eq!(saved(&fake, &entry, node), fake.picture(&graph, node));
        }
    }
}

/// A second attempt of a job whose first one failed in its last branch: the cached saves name the
/// files of the first attempt again, and only the missing picture is written.
#[test] // spec: QA-066, CORE-117
fn a_cached_save_names_its_old_file_again() {
    let fake = FakeComfy::start();
    let graph = pictures(&[1, 2]);
    fake.fail_next_after(1, FakeFailure::Oom);
    let (first, second) = (uuid(80), uuid(81));
    post(&fake, &first, &graph);
    let before = ended(&fake, &first);
    fake.cached_nodes(&["1", "2", "3", "4", "5", "6", "100", "101", "102", "103"]);
    post(&fake, &second, &graph);
    let after = ended(&fake, &second);
    assert_eq!(after["status"]["status_str"], "success", "{after}");
    assert_eq!(after["outputs"]["103"], before["outputs"]["103"], "{after}");
    assert_eq!(saved(&fake, &after, "203"), fake.picture(&graph, "203"));
    assert_eq!(output_files(&fake.output_dir()).len(), 2);
}

/// How a prompt stops after its first output, and what ComfyUI then says.
#[test] // spec: QA-066, QA-009
fn a_stopped_prompt_keeps_the_outputs_it_made() {
    let error = "execution_error";
    for (n, (failure, message, exception, status)) in [
        (None, "execution_interrupted", Value::Null, "cancelled"),
        (
            Some(FakeFailure::Execution {
                message: "a node failed".into(),
            }),
            error,
            json!("RuntimeError"),
            "failed",
        ),
        (
            Some(FakeFailure::Oom),
            error,
            json!("torch.OutOfMemoryError"),
            "failed",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let fake = FakeComfy::start();
        let id = uuid(50 + u32::try_from(n).unwrap());
        let cancel = failure.is_none();
        match failure {
            Some(failure) => fake.fail_next_after(1, failure),
            None => fake.hold_next_after(1),
        }
        let graph = pictures(&[1, 2, 3]);
        post(&fake, &id, &graph);
        if cancel {
            wait_until("the first output is saved", || {
                get(&fake, &format!("/api/jobs/{id}"))["outputs_count"] == 1
            });
            assert_eq!(queue_ids(&fake), (vec![id.clone()], vec![]), "it waits");
            let path = format!("/api/jobs/{id}/cancel");
            let (_, answer) = http(fake.port(), "POST", &path, None);
            assert_eq!(answer, json!({"cancelled": true}));
        }
        let entry = ended(&fake, &id);
        let outputs: Vec<&String> = entry["outputs"].as_object().unwrap().keys().collect();
        assert_eq!(outputs, ["103"], "{entry}");
        assert_eq!(saved(&fake, &entry, "103"), fake.picture(&graph, "103"));
        assert_eq!(output_files(&fake.output_dir()).len(), 1);
        assert_eq!(entry["status"]["status_str"], "error", "{entry}");
        assert_eq!(entry["status"]["completed"], false, "{entry}");
        let last = entry["status"]["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap();
        assert_eq!(last[0], message, "{entry}");
        assert_eq!(last[1]["node_id"], "200", "the second branch: {entry}");
        assert_eq!(last[1]["exception_type"], exception, "{entry}");
        let job = get(&fake, &format!("/api/jobs/{id}"));
        assert_eq!(
            (&job["status"], &job["outputs_count"]),
            (&json!(status), &json!(1))
        );

        // Only that prompt was to stop: the next one makes all three.
        let next = uuid(60);
        post(&fake, &next, &graph);
        let entry = ended(&fake, &next);
        assert_eq!(entry["status"]["status_str"], "success", "{entry}");
        assert_eq!(entry["outputs"].as_object().unwrap().len(), 3, "{entry}");
    }
}

#[test] // spec: QA-066
fn a_cancel_and_the_history_after_it_come_late_when_held() {
    let fake = FakeComfy::start();
    let id = uuid(61);
    fake.hold_next_after(1);
    fake.hold_cancels(true);
    fake.hold_history(true);
    post(&fake, &id, &pictures(&[1, 2]));
    wait_until("the first output is saved", || {
        get(&fake, &format!("/api/jobs/{id}"))["outputs_count"] == 1
    });
    let (_, answer) = http(fake.port(), "POST", &format!("/api/jobs/{id}/cancel"), None);
    assert_eq!(answer, json!({"cancelled": true}));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(queue_ids(&fake), (vec![id.clone()], vec![]), "it runs on");

    fake.hold_cancels(false);
    wait_until("it left the queue", || queue_ids(&fake).0.is_empty());
    assert_eq!(get(&fake, &format!("/history/{id}")), json!({}));
    assert_eq!(get(&fake, "/history"), json!({}));
    let (status, _) = http(fake.port(), "GET", &format!("/api/jobs/{id}"), None);
    assert_eq!(status, 404);

    fake.hold_history(false);
    let entry = ended(&fake, &id);
    assert_eq!(entry["outputs"].as_object().unwrap().len(), 1, "{entry}");
}

#[test] // spec: QA-066
fn the_websocket_can_be_taken_away() {
    let fake = FakeComfy::start();
    let mut ws = Ws::connect(&fake, "suite");
    fake.refuse_ws(true);
    let Ws { rt, stream } = &mut ws;
    rt.block_on(async {
        let end = async { while let Some(Ok(_)) = stream.next().await {} };
        tokio::time::timeout(DEADLINE, end)
            .await
            .expect("the connection ends");
    });
    let (status, _) = http(fake.port(), "GET", "/ws?clientId=suite", None);
    assert_eq!(status, 503);
    get(&fake, "/queue");
    fake.refuse_ws(false);
    Ws::connect(&fake, "suite");
}

#[test] // spec: QA-066
fn the_classes_that_make_pictures_are_served_once_set() {
    let fake = FakeComfy::start();
    fake.set_object_info(node_classes::for_pictures(&ModelFiles {
        diffusion_models: &["model.safetensors"],
        upscale_models: &["x4.safetensors"],
        ..ModelFiles::default()
    }));
    let info = get(&fake, "/object_info");
    let mut graph = pictures(&[1]);
    let others = json!({
        "7": {"class_type": "LoadImage", "inputs": {"image": "a.png"}},
        "8": {"class_type": "UpscaleModelLoader", "inputs": {"model_name": "x4.safetensors"}},
        "9": {"class_type": "ImageUpscaleWithModel",
              "inputs": {"upscale_model": ["8", 0], "image": ["7", 0]}},
        "10": {"class_type": "ImageScale",
               "inputs": {"image": ["9", 0], "upscale_method": "lanczos", "width": 1536,
                          "height": 1536, "crop": "disabled"}},
        "11": {"class_type": "VAEEncode", "inputs": {"pixels": ["10", 0], "vae": ["3", 0]}},
        "12": {"class_type": "EmptySD3LatentImage",
               "inputs": {"width": 1024, "height": 1024, "batch_size": 1}},
    });
    graph
        .as_object_mut()
        .unwrap()
        .extend(others.as_object().unwrap().clone());
    let files = |class: &str, input: &str| info[class]["input"]["required"][input].clone();
    assert_eq!(
        files("UNETLoader", "unet_name"),
        json!([["model.safetensors"]])
    );
    assert_eq!(files("VAELoader", "vae_name"), json!([[]]));
    assert_eq!(
        files("UpscaleModelLoader", "model_name")[1]["options"],
        json!(["x4.safetensors"])
    );
    for (id, node) in graph.as_object().unwrap() {
        let class = node["class_type"].as_str().unwrap();
        let inputs = &info[class]["input"]["required"];
        for input in node["inputs"].as_object().unwrap().keys() {
            assert!(inputs.get(input).is_some(), "{id}: {class} has no {input}");
        }
    }
}
