//! What the Generate panel's run needs around its core: a stand-in for ComfyUI that has the files
//! of a small model, the model's personal profile and a broken one, and the stand-in's waits,
//! which the QML ends one by one.

use std::path::{Path, PathBuf};

use lil_schema::workspace_yaml::new_project_yaml;
use lil_testkit::fake_comfy::node_classes::{ModelFiles, for_pictures};
use lil_testkit::files::{sha256_bytes, write_file};
use lil_testkit::{FakeComfy, TestEnv};
use serde_json::{Value, json};

/// The model's files, a few bytes each: (role, folder, name, content).
const FILES: [(&str, &str, &str, &[u8]); 3] = [
    (
        "model",
        "diffusion_models",
        "draw.safetensors",
        b"the model",
    ),
    (
        "text_encoder",
        "text_encoders",
        "words.safetensors",
        b"the text encoder",
    ),
    ("vae", "vae", "pixels.safetensors", b"the vae"),
];
/// The files of its finish.
const FINISH_FILES: [(&str, &str, &str, &[u8]); 2] = [
    (
        "finish_model",
        "diffusion_models",
        "fine.safetensors",
        b"the finish model",
    ),
    (
        "upscaler",
        "upscale_models",
        "larger.safetensors",
        b"the upscaler",
    ),
];
/// Its add-on.
const ADD_ON: (&str, &[u8]) = ("lines.safetensors", b"the add-on");
/// How many of the panel's requests wait after their first picture.
const REQUESTS: usize = 5;

/// The stand-in, and the folder in which the QML asks for its waits to end.
pub struct Pictures {
    fake: FakeComfy,
    asked: PathBuf,
}

impl Pictures {
    /// Sets `env` and its workspace `ws` up for pictures. The personal profile has the id
    /// of the shipped one that is the default, so it stands in its place and is the default itself.
    pub fn new(env: &TestEnv, ws: &Path) -> Pictures {
        let fake = FakeComfy::start();
        let models = fake.root().join("models");
        for (_, folder, name, content) in FILES.into_iter().chain(FINISH_FILES) {
            write_file(&models.join(folder).join(name), content);
        }
        write_file(&models.join("loras").join(ADD_ON.0), ADD_ON.1);
        fake.set_argv(&[&fake.root().join("main.py").display().to_string()]);
        let [model, words, pixels] = FILES.map(|(_, _, name, _)| name);
        let [finish_model, upscaler] = FINISH_FILES.map(|(_, _, name, _)| name);
        fake.set_object_info(for_pictures(&ModelFiles {
            diffusion_models: &[model, finish_model],
            text_encoders: &[words],
            vae: &[pixels],
            loras: &[ADD_ON.0],
            upscale_models: &[upscaler],
            ..ModelFiles::default()
        }));
        for _ in 0..REQUESTS {
            fake.hold_next_after(1);
        }
        env.suite_toml_set(&format!(
            "[engines.comfyui]\nport = {}\nroot = '{}'\nautostart = false\n",
            fake.port(),
            fake.root().display()
        ));
        write_file(
            &ws.join("projects/gallery/project.yaml"),
            new_project_yaml("gallery", "Gallery", "gallery", "2026-12-01").as_bytes(),
        );
        let mut broken = profile();
        broken["files"].as_array_mut().expect("the files").pop();
        let personal = env.env.data_dir().join("resources");
        save_profile(&personal, "anima", "Small test model", &profile());
        save_profile(
            &ws.join("library/resources"),
            "broken",
            "Broken test model",
            &broken,
        );
        let asked = env.root().join("asked");
        std::fs::create_dir_all(&asked).expect("the folder for what the QML asks");
        Pictures { fake, asked }
    }

    /// The stand-in's folder, as ComfyUI's: `models`, `output`.
    pub fn root(&self) -> PathBuf {
        self.fake.root()
    }

    pub fn asked(&self) -> &Path {
        &self.asked
    }

    /// Does what the QML asks by making a folder: `until-<n>`, the newest prompt goes on up to its
    /// n-th picture; `on`, to its end.
    pub fn answer(&self) {
        for entry in std::fs::read_dir(&self.asked).expect("what the QML asks") {
            let entry = entry.expect("a folder");
            let name = entry.file_name().to_string_lossy().into_owned();
            std::fs::remove_dir(entry.path()).expect("an empty folder");
            let until = name
                .strip_prefix("until-")
                .map(|n| n.parse().expect("a number of pictures"));
            assert!(until.is_some() || name == "on", "the QML asks for {name}");
            let prompt = self.prompts().pop().expect("a prompt was sent");
            self.fake.release_until(&prompt, until);
        }
    }

    /// The ids of the prompts sent, oldest first.
    pub fn prompts(&self) -> Vec<String> {
        let requests = self.fake.requests().into_iter();
        requests
            .filter(|r| r.method == "POST" && r.path.trim_end_matches('/').ends_with("/prompt"))
            .filter_map(|r| r.body?["prompt_id"].as_str().map(String::from))
            .collect()
    }
}

/// The profile's data, with something in every list that `image.profiles` shows.
fn profile() -> Value {
    let file = |(role, folder, name, content): (&str, &str, &str, &[u8])| {
        json!({"role": role, "folder": folder, "name": name, "size": content.len(),
               "sha256": sha256_bytes(content)})
    };
    json!({
        "adapter": "anima",
        "dialect": "anima",
        "best_for": ["tests"],
        "files": FILES.map(file),
        "draft": {"steps": 8, "cfg": 4.0, "sampler": "euler", "scheduler": "simple"},
        "finish": {
            "files": FINISH_FILES.map(file),
            "pass": {"steps": 12, "cfg": 4.5, "sampler": "euler", "scheduler": "simple"},
            "scale": 1.5,
            "denoise": 0.35,
        },
        "size": {"multiple": 16, "min_side": 512, "max_side": 1536, "presets": [[512, 768]]},
        "loras": true,
        "add_ons": [{"sha256": sha256_bytes(ADD_ON.1), "size": ADD_ON.1.len(), "name": ADD_ON.0,
                     "strength": 0.8}],
        "licence": {"name": "A licence", "url": "https://example.com/licence", "note": "Any use.",
                    "flags": ["non_commercial"], "read": "2026-12-01"},
    })
}

/// Saves the model profile `id` in the library `resources`.
fn save_profile(resources: &Path, id: &str, name: &str, data: &Value) {
    let resource = json!({"schema_version": 1, "kind": "model_profile", "id": id, "name": name,
        "created": "2026-12-01T10:00:00Z", "updated": "2026-12-01T10:00:00Z", "data": data});
    let file = resources.join("model_profile").join(format!("{id}.json"));
    write_file(&file, resource.to_string().as_bytes());
}
