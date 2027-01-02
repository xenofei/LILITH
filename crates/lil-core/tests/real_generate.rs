//! The picture tools on a real ComfyUI (QA-063): what the other tests show with the fake one,
//! once with an engine that draws. `#[ignore]`d, run only by `lil test --real`.
//!
//! It needs the files of the default model profile, those of its finish included, in the running
//! ComfyUI, and that ComfyUI's folder: `lil test --real` gives it as `LIL_REAL_COMFYUI_ROOT` when
//! `[engines.comfyui] root` is set in `suite.toml`. If one of them is missing, the test fails and
//! names it. (`real_comfyui.rs` needs no model.)
//!
//! Everything is one test, for the order of its steps: a second model load would cost more than all
//! the pictures, and two tests at once would draw in between each other. Other programs may use the
//! same ComfyUI meanwhile; that costs only time. The core is one of a test channel, on the test's
//! own folders. The test reads what ComfyUI says of its own prompts, and it writes nothing into
//! ComfyUI's folders and cancels nothing there itself: LILITH does what it does in normal use.
//!
//! The steps are here; the core they run on is in `real_generate/rig.rs`, and how two pictures are
//! compared in `real_generate/pixels.rs`.

#[path = "common/real.rs"]
mod real;

#[path = "real_generate/pixels.rs"]
mod pixels;
#[path = "real_generate/rig.rs"]
mod rig;

use image::imageops::{FilterType, resize};
use lil_testkit::comfy_shapes::uuid_v4;
use lil_testkit::sha256_file;
use serde_json::{Value, json};

use pixels::{difference, picture};
use rig::{Made, Rig, phases};

const PROMPT: &str = "a red cube on a table";
const SEED: u64 = 7;
/// The size of the quick pictures: one that the default profile suggests, and not a square, so that
/// width and height can't be mixed up unseen.
const SIZE: (u32, u32) = (832, 1216);
/// The mean difference of two pictures, from 0 to 255, that rounding alone can't make.
const ROUNDING: f64 = 1.0;

/// One picture; the same picture again; a request for three that is cancelled; a finish. The
/// cancelled request comes between the two equal ones on purpose ([`same_seed_same_pixels`]), and
/// the finish last, because it loads another model.
#[test] // spec: QA-063, IMG-140, IMG-142, IMG-187, CORE-023, PFP-R2, PFP-R12, PFP-R13
#[ignore = "real engine: the ComfyUI on LIL_REAL_COMFYUI, with the default profile's files (lil test --real)"]
fn real_pictures_are_drawn_repeated_cancelled_and_finished() {
    let mut at = Rig::start();
    let profile = the_default_profile(&mut at);
    let first = a_picture_with_its_recipe(&mut at, &profile);
    let stopped = a_cancel_keeps_what_was_made(&mut at);
    same_seed_same_pixels(&mut at, &first);
    // ComfyUI runs one prompt after another and has drawn a later one by now.
    assert_eq!(
        at.manifest(&stopped.called),
        stopped.manifest,
        "something was added to the cancelled request's asset after its end"
    );
    a_finish_is_larger_and_drawn_over(&mut at, &profile, &first);
}

/// The default profile's id and data. All its files are there, as far as that is known without
/// reading them; the jobs read them.
fn the_default_profile(at: &mut Rig) -> Profile {
    let listed = at.pipe.tool_ok("image.profiles", json!({}), None);
    let rows = listed["profiles"].as_array().unwrap();
    let row = rows.iter().find(|row| row["is_default"] == true);
    let row = row.unwrap_or_else(|| panic!("no default profile: {listed}"));
    for (what, files) in [("a picture", row), ("a finish", &row["finish"])] {
        assert!(
            files["state"] == "installed" || files["state"] == "unchecked",
            "the default profile can't make {what}: {}",
            files["why"]
        );
    }
    let id = row["id"].as_str().unwrap().to_string();
    let ask = json!({"kind": "model_profile", "id": id});
    let data = at.pipe.tool_ok("resource.get", ask, None)["resource"]["data"].clone();
    Profile { id, data }
}

/// One picture of the size asked for, recorded with everything it was made from.
fn a_picture_with_its_recipe(at: &mut Rig, profile: &Profile) -> Made {
    let called = at.generate(SEED, 1);
    let made = at.made(called);
    assert_eq!(
        made.picture().dimensions(),
        SIZE,
        "{}",
        made.file().display()
    );
    let [file] = &made.files[..] else {
        panic!("one picture was asked for: {:?}", made.files);
    };
    assert_eq!(made.run["files"][0]["sha256"], sha256_file(file));
    assert_eq!(made.run["files"][0]["seed"], SEED);

    let recipe = &made.run["recipe"];
    let quick = &profile.data["draft"];
    for (key, value) in [
        ("source", json!("image.generate")),
        ("pass", json!("draft")),
        ("prompt", json!(PROMPT)),
        ("seed", json!(SEED)),
        ("seeds", json!([SEED])),
        ("width", json!(SIZE.0)),
        ("height", json!(SIZE.1)),
        ("steps", quick["steps"].clone()),
        ("cfg", quick["cfg"].clone()),
    ] {
        assert_eq!(recipe[key], value, "{key}");
    }
    assert_eq!(recipe["profile"]["id"], profile.id);
    assert_eq!(
        hashes(&recipe["models"]),
        hashes(&profile.data["files"]),
        "the recipe's model files"
    );
    assert!(recipe["environment"].is_object(), "{recipe}");
    made
}

/// Three pictures, cancelled once the first is saved: the job is done with one or two of them (a
/// fast card may finish the second before the cancel arrives), and ComfyUI has let the prompt go
/// without another.
fn a_cancel_keeps_what_was_made(at: &mut Rig) -> Made {
    let called = at.generate(100, 3);
    at.until_one_is_saved(&called);
    let id = &called["job_id"];
    at.pipe
        .tool_ok("job.cancel", json!({"job_id": id}), Some(&uuid_v4()));
    let made = at.made(called);
    let result = &made.job["result"]["structured"];
    let count = made.files.len();
    assert!(
        count < 3,
        "all three pictures were drawn before the cancel arrived, so this run shows nothing about \
         a cancel: {result}"
    );
    assert_eq!(result["stopped"]["why"], "cancelled", "{result}");
    assert_eq!(
        (&result["requested"], &result["made"]),
        (&json!(3), &json!(count))
    );
    let recipe = &made.run["recipe"];
    assert_eq!(recipe["seeds"], made.called["seeds"]);
    assert_eq!(recipe["seed"], made.run["files"][0]["seed"]);
    assert_eq!(recipe["prompt"], PROMPT);
    for file in &made.files {
        assert_eq!(picture(file).dimensions(), SIZE, "{}", file.display());
    }
    // A prompt has a history once it has ended, and then it saves nothing more.
    assert_eq!(at.saved_by_comfyui(&made.called), count);
    made
}

/// The call of `first` again gives the same pixels. The files differ, since the graph in them names
/// the job.
///
/// ComfyUI keeps results by a node's inputs, so it may answer the second call with the first
/// picture's own pixels, and that would show nothing. The request between the two has other seeds.
/// With it ComfyUI drops the first picture's sampling from its old cache, and from its present one
/// (`--cache-ram`, the default) unless more than 128 GB of memory is free. That is likely and not
/// certain, so the job's own record decides: ComfyUI reports a node as executing only when it runs
/// it, and the job gets the phase `sampling` only when a sampler is reported so. With one picture
/// there is one sampler.
fn same_seed_same_pixels(at: &mut Rig, first: &Made) {
    let called = at.generate(SEED, 1);
    let again = at.made(called);
    assert!(
        phases(&again.job).contains(&"sampling"),
        "ComfyUI didn't draw the second picture but took it from its cache (or never told the core \
         what it ran), so this run shows nothing about the seed. Start ComfyUI with \
         --cache-classic. From the cache: {}",
        again.job["cache_hit_nodes"]
    );
    assert_ne!(first.file(), again.file());
    let (one, two) = (first.picture(), again.picture());
    assert!(
        one == two,
        "the seed {SEED} gave two pictures, {:.4} of 255 apart",
        difference(&one, &two)
    );
}

/// `draft`'s finish is a second run of its asset: one larger picture, whose recipe has the settings
/// of its own pass and, in `draft`, the ref, the hash and the recipe of the first.
fn a_finish_is_larger_and_drawn_over(at: &mut Rig, profile: &Profile, draft: &Made) {
    let draft_ref = &draft.job["result"]["structured"]["ref"];
    let args = json!({"ref": draft_ref});
    let called = at.pipe.tool_ok("image.finish", args, Some(&uuid_v4()));
    assert_eq!(called["asset_id"], draft.called["asset_id"]);
    let finished = at.made(called);
    assert_eq!(finished.files.len(), 1, "{:?}", finished.files);
    let runs = finished.manifest["candidate_runs"].as_array().unwrap();
    assert_eq!(runs.len(), 2, "the draft's run and the finish's");
    assert_eq!(runs[0], draft.run, "the draft's run is as it was");

    let settings = &profile.data["finish"];
    let recipe = &finished.run["recipe"];
    let of_draft = json!({"ref": draft_ref, "sha256": sha256_file(draft.file()),
                          "recipe": draft.run["recipe"]});
    for (key, value) in [
        ("source", &json!("image.finish")),
        ("pass", &json!("finish")),
        ("prompt", &json!(PROMPT)),
        ("seed", &json!(SEED)),
        ("steps", &settings["pass"]["steps"]),
        ("cfg", &settings["pass"]["cfg"]),
        ("scale", &settings["scale"]),
        ("denoise", &settings["denoise"]),
        ("draft", &of_draft),
    ] {
        assert_eq!(recipe[key], *value, "{key}");
    }
    let models = hashes(&recipe["models"]);
    for own in hashes(&settings["files"]) {
        assert!(models.contains(&own), "{own:?} isn't in the recipe");
    }

    let large = finished.picture();
    let (width, height) = large.dimensions();
    assert!(width > SIZE.0 && height > SIZE.1, "{width} x {height}");
    assert_eq!(
        (&recipe["width"], &recipe["height"]),
        (&json!(width), &json!(height))
    );
    let scaled = resize(&draft.picture(), width, height, FilterType::Lanczos3);
    let apart = difference(&scaled, &large);
    println!("the finish is {apart:.2} of 255 from its draft at the same size");
    assert!(
        apart > ROUNDING,
        "the finish is only its draft made larger: {apart:.2} of 255 apart"
    );
}

/// A model profile as it is used.
struct Profile {
    id: String,
    data: Value,
}

/// The role and the hash of each of `files`, a recipe's or a profile's.
fn hashes(files: &Value) -> Vec<(&str, &str)> {
    let files = files.as_array().unwrap().iter();
    files
        .map(|f| (f["role"].as_str().unwrap(), f["sha256"].as_str().unwrap()))
        .collect()
}
