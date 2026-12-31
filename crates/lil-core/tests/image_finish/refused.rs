//! What a call refuses, each before there is a job, with a sentence that says what to do.

use lil_testkit::files::{remove_file, write_file};

use super::*;

/// `image.finish` of `picture` refuses with `code` and a message that has each of `says`, and says
/// nothing of the prompt.
fn refuses(rig: &mut Rig, picture: &str, code: &str, says: &[&str]) -> Value {
    let args = json!({"ref": picture});
    let answer = rig.pipe.tool("image.finish", args, Some(&key()));
    let error = &answer["error"];
    assert_eq!(answer["status"], "error", "{answer}");
    assert_eq!(error["code"], code, "{says:?}: {error}");
    let message = error["message"].as_str().unwrap();
    for part in says {
        assert!(message.contains(part), "{part}: {message}");
    }
    for word in ["red cube", "blue ball"] {
        assert!(!error.to_string().contains(word), "{error}");
    }
    error.clone()
}

/// No finish was submitted, and ComfyUI heard of none.
fn nothing_came_of_it(rig: &mut Rig) {
    assert_eq!(finishes(&mut rig.pipe).len(), 0);
    assert_eq!(rig.prompts().len(), 1, "the drafts'");
}

fn manifest_file(rig: &Rig, draft: &Draft) -> PathBuf {
    let id = draft.called["asset_id"].as_str().unwrap();
    rig.asset_dir(&draft.called)
        .join(format!("{id}.manifest.json"))
}

/// Refuses with the manifest that `change` makes of the draft's; afterwards it is as it was.
fn refuses_with(
    rig: &mut Rig,
    draft: &Draft,
    change: &dyn Fn(&mut Value),
    code: &str,
    says: &[&str],
) {
    let as_it_was = rig.manifest(&draft.called).unwrap();
    let mut changed = as_it_was.clone();
    change(&mut changed);
    let file = manifest_file(rig, draft);
    write_file(&file, changed.to_string().as_bytes());
    refuses(rig, &draft.r#ref, code, says);
    write_file(&file, as_it_was.to_string().as_bytes());
}

/// What isn't the ref of a file in a run of this workspace.
#[test] // spec: IMG-187, ARCH-125
fn a_ref_that_names_no_take_is_refused() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    let (asset, _) = draft.r#ref.split_once('@').unwrap();
    let ws = rig.env.workspace_id(&rig.ws);
    let elsewhere = draft.r#ref.replace(&ws, "0123456789abcdef");
    let sealed = format!("{asset}@1.0.0");
    for (picture, says) in [
        ("a picture", "not a valid ref"),
        ("", "not a valid ref"),
        (sealed.as_str(), "names a sealed version"),
        (elsewhere.as_str(), "is of another workspace"),
    ] {
        let error = refuses(&mut rig, picture, "ref.invalid", &[says]);
        assert_eq!(error["data"]["ref"], picture, "{error}");
    }
    let gone = draft
        .r#ref
        .replace(draft.called["asset_id"].as_str().unwrap(), "no_such_asset");
    refuses(&mut rig, &gone, "asset.unknown", &[]);
    let run = draft.path.split('/').nth(1).unwrap();
    let no_run = draft
        .r#ref
        .replace(&format!("/{run}/"), "/r_20200101_0000/");
    refuses(&mut rig, &no_run, "asset.unknown", &["no candidate run"]);
    let no_file = draft.r#ref.replace("_2.png", "_4.png");
    refuses(
        &mut rig,
        &no_file,
        "asset.unknown",
        &["no file of this name"],
    );
    nothing_came_of_it(&mut rig);
}

/// An asset or a run that nothing new is made of.
#[test] // spec: IMG-187, CORE-048
fn an_asset_or_a_run_that_is_closed_is_refused() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    let closed = "status.invalid_transition";
    type Case<'a> = (&'a str, &'a dyn Fn(&mut Value), &'a [&'a str]);
    let cases: [Case<'_>; 5] = [
        (
            closed,
            &|m| m["status"] = json!("blocked"),
            &["is blocked", "pick a picture of another"],
        ),
        (
            closed,
            &|m| m["status"] = json!("deprecated"),
            &["is deprecated"],
        ),
        (
            "params.invalid",
            &|m| m["type"] = json!("sound"),
            &["is of the type `sound`"],
        ),
        (
            closed,
            &|m| m["candidate_runs"][0]["status"] = json!("rejected"),
            &["was rejected", "Pick a picture of another run"],
        ),
        (
            closed,
            &|m| m["candidate_runs"][0]["trashed_utc"] = json!("2026-12-24T10:00:00Z"),
            &["is in the trash"],
        ),
    ];
    for (code, change, says) in cases {
        refuses_with(&mut rig, &draft, change, code, says);
    }
    let file = manifest_file(&rig, &draft);
    write_file(&file, b"{ not a manifest");
    refuses(&mut rig, &draft.r#ref, "manifest.needs_repair", &[]);
    nothing_came_of_it(&mut rig);
}

/// A picture from elsewhere, a finished one, and a recipe that is damaged or says what no request
/// may: nothing in it is trusted.
#[test] // spec: IMG-187, PFP-R13
fn a_picture_that_is_no_draft_is_refused() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    let elsewhere: &[&str] = &["isn't one that image.generate made", "Pick another one"];
    let finished: &[&str] = &["is finished already"];
    let no_size: &[&str] = &["which is no size of the model profile"];
    for (key, value, says) in [
        ("source", json!("another program"), elsewhere),
        ("source", Value::Null, elsewhere),
        ("prompt", json!(5), elsewhere),
        ("negative", Value::Null, elsewhere),
        ("width", json!("512"), elsewhere),
        ("width", json!(-512), elsewhere),
        ("height", json!(1_u64 << 40), elsewhere),
        ("profile", json!("small"), elsewhere),
        ("pass", json!("finish"), finished),
        ("draft", json!({"ref": "x"}), finished),
        ("width", json!(500), no_size),
        ("height", json!(16_000), no_size),
    ] {
        let change = |m: &mut Value| m["candidate_runs"][0]["recipe"][key] = value.clone();
        refuses_with(&mut rig, &draft, &change, "params.invalid", says);
    }
    for recipe in [Value::Null, json!("a text"), json!([])] {
        let change = |m: &mut Value| m["candidate_runs"][0]["recipe"] = recipe.clone();
        refuses_with(&mut rig, &draft, &change, "params.invalid", elsewhere);
    }
    for (key, value) in [
        ("seed", Value::Null),
        ("seed", json!(-1)),
        ("seed", json!(1_u64 << 53)),
        ("sha256", Value::Null),
    ] {
        let change = |m: &mut Value| m["candidate_runs"][0]["files"][1][key] = value.clone();
        refuses_with(&mut rig, &draft, &change, "params.invalid", elsewhere);
    }
    nothing_came_of_it(&mut rig);
}

/// The file is not what the run recorded, or is gone.
#[test] // spec: IMG-187
fn a_picture_whose_file_changed_is_refused() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    write_file(&draft.file, b"painted over");
    let changed = "was changed after it was made";
    let error = refuses(&mut rig, &draft.r#ref, "ref.hash_mismatch", &[changed]);
    assert_eq!(error["data"]["ref"], draft.r#ref);
    remove_file(&draft.file);
    let gone = "is no longer in its run";
    refuses(&mut rig, &draft.r#ref, "ref.hash_mismatch", &[gone]);
    nothing_came_of_it(&mut rig);
}

/// The profile the draft was drawn with is broken, has no finish or lacks a file; or it is gone.
#[test] // spec: IMG-187, PFP-R7, PFP-R13
fn a_profile_that_cannot_finish_is_refused() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    let upscaler = rig
        .fake
        .root()
        .join("models/upscale_models/larger.safetensors");
    remove_file(&upscaler);
    refuses(
        &mut rig,
        &draft.r#ref,
        "model.missing",
        &["larger.safetensors"],
    );
    // The draft's own model isn't needed.
    write_file(&upscaler, b"the upscaler");
    remove_file(
        &rig.fake
            .root()
            .join("models/diffusion_models/draw.safetensors"),
    );
    save_profile(&rig.ws, PROFILE, &without(profile(), &["finish"]));
    let says = ["`small` doesn't say how a picture is finished"];
    refuses(&mut rig, &draft.r#ref, "params.invalid", &says);
    let mut broken = profile();
    broken["finish"]["scale"] = json!(9);
    save_profile(&rig.ws, PROFILE, &broken);
    refuses(
        &mut rig,
        &draft.r#ref,
        "params.invalid",
        &["`finish.scale`"],
    );
    let file = rig
        .ws
        .join(format!("library/resources/model_profile/{PROFILE}.json"));
    remove_file(&file);
    refuses(&mut rig, &draft.r#ref, "resource.unknown", &["`small`"]);
    nothing_came_of_it(&mut rig);

    save_profile(&rig.ws, PROFILE, &profile());
    let called = rig.finish(&draft.r#ref);
    let job = rig.done(&called);
    finished(&rig, &draft, &called, &job, 8);
}

/// A finished picture is no draft.
#[test] // spec: IMG-187, PFP-R13
fn a_finished_picture_is_not_finished_again() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    let called = rig.finish(&draft.r#ref);
    let job = rig.done(&called);
    finished(&rig, &draft, &called, &job, 8);
    let of_finish = job["result"]["structured"]["ref"]
        .as_str()
        .unwrap()
        .to_string();
    let says = ["is finished already", "Pick one that image.generate made"];
    refuses(&mut rig, &of_finish, "params.invalid", &says);
    assert_eq!(finishes(&mut rig.pipe).len(), 1);
}
