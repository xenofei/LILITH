//! Whether a profile's files are there: found by folder, size and hash, never by name.

use lil_testkit::Unlistable;

use super::*;

/// The files of the tests' profile as the engine takes them.
fn all_found() -> Installed {
    Installed {
        files: vec![
            (FileRole::Model, MODEL.1.into()),
            (FileRole::TextEncoder, ENCODER.1.into()),
            (FileRole::Vae, VAE.1.into()),
        ],
        add_ons: Vec::new(),
    }
}

/// A file nobody has read is unchecked; the job reads it once, and then it is known.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130
async fn files_are_unchecked_until_a_job_has_read_them() {
    let fake = fitting_comfy();
    let fx = Fx::new(fake.port(), &fake.root());
    assert_eq!(fx.state(&profile()).await, State::Unchecked);
    assert_eq!(
        fx.found(&profile()).await["files"],
        json!([
            ["model", MODEL.1],
            ["text_encoder", ENCODER.1],
            ["vae", VAE.1]
        ])
    );
    assert_eq!(fx.state(&profile()).await, State::Installed(all_found()));
    assert!(!sent(&fake));
}

/// The name isn't asked: a renamed file is found by its size and hash, behind another one that
/// has its name. The answer has the engine's own spelling.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130
async fn a_renamed_file_is_found_and_named_as_the_engine_lists_it() {
    let fake = fitting_comfy();
    let renamed = r"Mine\Draw it.safetensors";
    put_another(&fake.root(), MODEL);
    put(&fake.root(), (MODEL.0, renamed, MODEL.2));
    put(&fake.root(), ADD_ON);
    let mut info = lists(&["style/INK.safetensors"]);
    // The newer shape of a list, and `/` where the file system has `\`.
    info["UNETLoader"]["input"]["required"]["unet_name"] =
        json!(["COMBO", {"options": [MODEL.1, "Mine/draw it.safetensors"]}]);
    fake.set_object_info(info);
    let fx = Fx::new(fake.port(), &fake.root());
    let found = fx.found(&profile_with_add_on()).await;
    assert_eq!(
        found["files"][0],
        json!(["model", "Mine/draw it.safetensors"])
    );
    assert_eq!(found["add_ons"], json!([["style/INK.safetensors", 0.8]]));
    // Known now, and as the file system spells it.
    let State::Installed(installed) = fx.state(&profile_with_add_on()).await else {
        panic!("not installed");
    };
    assert_eq!(installed.files[0], (FileRole::Model, renamed.into()));
    assert_eq!(
        installed.add_ons,
        [(r"style\ink.safetensors".to_string(), 0.8)]
    );
}

/// The right name with another content is missing, and the sentence says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130, QA-002
async fn another_content_under_the_right_name_is_missing() {
    let fake = fitting_comfy();
    put_another(&fake.root(), MODEL);
    let fx = Fx::new(fake.port(), &fake.root());
    assert_eq!(fx.state(&profile()).await, State::Unchecked);
    let error = fx.refused(&profile()).await;
    assert_eq!(error.code, codes::MODEL_MISSING.code);
    assert_eq!(
        error.message,
        "A model file is missing in ComfyUI's folder: `draw.safetensors`, 9 bytes, in \
         `models\\diffusion_models` (the file with that name there is another one). Put it there \
         and try again."
    );
    assert_eq!(
        error.data,
        Some(json!({"missing": [
            {"name": MODEL.1, "size": MODEL.2.len(), "folder": MODEL.0,
             "instead": "the file with that name there is another one"}]}))
    );
    assert!(!sent(&fake));
    // Read once, it is known to be another one.
    let State::Missing(missing) = fx.state(&profile()).await else {
        panic!("not missing");
    };
    assert_eq!(missing[0].name, MODEL.1);
}

/// Every missing file is named, an add-on like the others, with its size and folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130, QA-002
async fn every_missing_file_is_named_with_an_add_on_among_them() {
    let fake = FakeComfy::start();
    put(&fake.root(), ENCODER);
    put(&fake.root(), VAE);
    let fx = Fx::new(fake.port(), &fake.root());
    let error = fx.refused(&profile_with_add_on()).await;
    assert_eq!(error.code, codes::MODEL_MISSING.code);
    for part in [
        "`draw.safetensors`, 9 bytes, in `models\\diffusion_models`",
        "`style/ink.safetensors`, 9 bytes, in `models\\loras`",
        "Put each one there",
    ] {
        assert!(error.message.contains(part), "{part}: {}", error.message);
    }
    assert!(!error.message.contains(VAE.1), "{}", error.message);
    assert_eq!(error.data.unwrap()["missing"].as_array().unwrap().len(), 2);
    assert!(!sent(&fake));
}

/// A file ComfyUI can't see behind another one of its name, and one that is only in the cloud,
/// aren't there. The sentence and the list of the missing files say so of each, and nothing of one
/// that is simply not there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130, ARCH-053
async fn a_hidden_file_and_one_in_the_cloud_are_not_there() {
    let fake = fitting_comfy();
    let root = fake.root();
    // `clip` comes after `text_encoders`, and has the right one.
    put(&root, (ENCODER.0, ENCODER.1, b"shorter"));
    put(&root, ("clip", ENCODER.1, ENCODER.2));
    let vae = root.join("models").join(VAE.0).join(VAE.1);
    let set = std::process::Command::new("attrib")
        .arg("+O")
        .arg(&vae)
        .status()
        .expect("attrib runs");
    assert!(set.success());
    let fx = Fx::new(fake.port(), &root);
    let error = fx.refused(&profile()).await;
    assert_eq!(error.code, codes::MODEL_MISSING.code);
    for part in [
        "`words.safetensors`, 16 bytes, in `models\\text_encoders` (a file that may be it is \
         there, but another one of the same name comes first",
        "`pixels.safetensors`, 7 bytes, in `models\\vae` (it is there, but only in the cloud",
    ] {
        assert!(error.message.contains(part), "{part}: {}", error.message);
    }
    let mut data = profile();
    data["finish"] = finish();
    Fx::save(&fx.workspace_library(), "mine", "Mine", &data);
    let answer = fx.call("image.profiles", json!({})).await.unwrap();
    let mut rows = answer["profiles"].as_array().unwrap().iter();
    let mine = rows.find(|row| row["id"] == "mine").unwrap();
    let instead = |files: &Value| -> Vec<(Value, Option<Value>)> {
        let files = files.as_array().unwrap().iter();
        files
            .map(|f| (f["name"].clone(), f.get("instead").cloned()))
            .collect()
    };
    let hidden = "a file that may be it is there, but another one of the same name comes first in \
                  ComfyUI's folders";
    let cloud = "it is there, but only in the cloud: keep it on this device";
    let shared = [
        (json!(ENCODER.1), Some(json!(hidden))),
        (json!(VAE.1), Some(json!(cloud))),
    ];
    assert_eq!(instead(&mine["missing"]), shared);
    let of_finish = instead(&mine["finish"]["missing"]);
    assert_eq!(
        of_finish[..2],
        [(json!(FINISH_MODEL.1), None), (json!(UPSCALER.1), None)]
    );
    assert_eq!(of_finish[2..], shared);
}

/// With a folder that can't be read, a file that isn't found may still be there; one that is
/// found is found. A folder that isn't there holds nothing, so the file is missing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130
async fn a_folder_that_cannot_be_read_leaves_a_file_unknown() {
    let fake = fitting_comfy();
    write_file(
        &fake.root().join("extra_model_paths.yaml"),
        b"a:\n  base_path: shared\n  loras: loras\n",
    );
    let fx = Fx::new(fake.port(), &fake.root());
    let State::Missing(missing) = fx.state(&profile_with_add_on()).await else {
        panic!("not missing");
    };
    assert_eq!(missing[0].name, ADD_ON.1);

    let shared = fake.root().join(r"shared\loras");
    write_file(&shared.join("readme.txt"), b"");
    let _closed = Unlistable::new(&shared);
    assert_eq!(fx.state(&profile()).await, State::Unchecked);
    let State::Unknown(why) = fx.state(&profile_with_add_on()).await else {
        panic!("known");
    };
    assert!(
        why.starts_with("Not found in ComfyUI's folder: `style/ink.safetensors`, 9 bytes"),
        "{why}"
    );
    assert!(why.contains("couldn't be read"), "{why}");
    let error = fx.refused(&profile_with_add_on()).await;
    assert_eq!(error.code, codes::MODEL_MISSING.code);
    assert!(error.message.contains("couldn't be read"), "{error:?}");
}

/// Without a root there is no folder to look into.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130, QA-002
async fn without_a_root_nothing_is_known() {
    let fake = FakeComfy::start();
    let fx = Fx::with(&format!(
        "[engines.comfyui]\nport = {}\nautostart = false\n",
        fake.port()
    ));
    let State::Unknown(why) = fx.state(&profile()).await else {
        panic!("known");
    };
    assert!(why.contains("Set root under [engines.comfyui]"), "{why}");
    let error = fx.refused(&profile()).await;
    assert_eq!(error.code, codes::ENGINE_NOT_CONFIGURED.code);
    assert_eq!(error.message, why);
}
