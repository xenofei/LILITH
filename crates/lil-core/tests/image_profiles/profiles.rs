//! Which profile a picture is made with, and what `image.profiles` says of each.

use lil_testkit::fake_comfy::FakeRequest;

use super::*;

/// The row of the profile `id`.
fn row<'a>(answer: &'a Value, id: &str) -> &'a Value {
    let rows = answer["profiles"].as_array().unwrap();
    rows.iter()
        .find(|p| p["id"] == id)
        .unwrap_or_else(|| panic!("no {id}: {answer}"))
}

/// The call's, else the project's, else the workspace's, else `anima`; the workspace's copy of an
/// id before the personal one before the shipped one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-057, CORE-110
async fn the_nearest_choice_and_the_nearest_copy_count() {
    let fake = FakeComfy::start();
    let fx = Fx::new(fake.port(), &fake.root());
    let chosen = async |args: Value| {
        let row = fx.call("test.choose", args).await.unwrap();
        [&row["id"], &row["name"]].map(|v| v.as_str().unwrap().to_string())
    };
    assert_eq!(chosen(json!({})).await, ["anima", "Anima Turbo"]);

    let mut other = profile();
    other["draft"]["steps"] = json!(9);
    Fx::save(&fx.personal_library(), "anima", "Personal", &other);
    let row = fx.call("test.choose", json!({})).await.unwrap();
    assert_eq!(row["scope"], "\"personal\"");
    assert_eq!(row["hash"], profile_hash(&other));
    Fx::save(&fx.workspace_library(), "anima", "Workspace", &profile());
    assert_eq!(chosen(json!({})).await[1], "Workspace");

    for id in ["one", "two", "three"] {
        Fx::save(&fx.workspace_library(), id, id, &profile());
    }
    write_file(
        &fx.ws.join("lilith.yaml"),
        b"name: pictures\ndefaults:\n  models: {image_generate: one}\n",
    );
    write_file(
        &fx.ws.join(r"projects\album\project.yaml"),
        b"name: Album\nmodels: {image_generate: two}\n",
    );
    assert_eq!(chosen(json!({})).await[0], "one");
    assert_eq!(chosen(json!({"project": "album"})).await[0], "two");
    let named = json!({"project": "album", "wanted": "three"});
    assert_eq!(chosen(named).await[0], "three");
}

/// Nothing falls back in silence: an id that names no profile is refused with the ids there are,
/// and with the file it stands in when a setting named it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-057, QA-002
async fn an_id_that_names_no_profile_is_refused_with_the_file_it_stands_in() {
    let fake = FakeComfy::start();
    let fx = Fx::new(fake.port(), &fake.root());
    let refused = async |args: Value| {
        let error = fx.call("test.choose", args).await.unwrap_err();
        assert_eq!(error.code, codes::RESOURCE_UNKNOWN.code);
        assert_eq!(error.data.as_ref().unwrap()["ids"], json!(["anima"]));
        error.message
    };
    assert_eq!(
        refused(json!({"wanted": "gone"})).await,
        "There is no model profile `gone`. The profiles there are: `anima`."
    );
    write_file(
        &fx.ws.join("lilith.yaml"),
        b"name: pictures\ndefaults:\n  models: {image_generate: gone}\n",
    );
    assert_eq!(
        refused(json!({})).await,
        "There is no model profile `gone`. It stands in the workspace's lilith.yaml as \
         `models.image_generate`. The profiles there are: `anima`."
    );
    write_file(
        &fx.ws.join(r"projects\album\project.yaml"),
        b"name: Album\nmodels: {image_generate: lost}\n",
    );
    let message = refused(json!({"project": "album"})).await;
    assert!(
        message.contains("`lost`. It stands in projects/album/project.yaml"),
        "{message}"
    );
}

/// A broken copy of your own is refused, and never gives way to the shipped one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-110, QA-002
async fn a_broken_copy_still_hides_the_shipped_profile() {
    let fake = FakeComfy::start();
    let fx = Fx::new(fake.port(), &fake.root());
    let mut broken = profile();
    broken["draft"]["steps"] = json!("many");
    Fx::save(&fx.workspace_library(), "anima", "Mine", &broken);
    let error = fx.call("test.choose", json!({})).await.unwrap_err();
    assert_eq!(error.code, codes::PARAMS_INVALID.code);
    assert!(
        error
            .message
            .starts_with("The model profile `anima` in this workspace's library can't be used: "),
        "{}",
        error.message
    );
    assert!(error.message.contains("steps"), "{}", error.message);

    let answer = fx.call("image.profiles", json!({})).await.unwrap();
    assert_eq!(answer["profiles"], json!([]));
    let refused = &answer["refused"][0];
    assert_eq!(
        (&refused["id"], &refused["name"], &refused["scope"]),
        (&json!("anima"), &json!("Mine"), &json!("workspace"))
    );
    assert!(refused["why"].as_str().unwrap().contains("steps"));
}

/// One row a profile, with what a panel shows and the state of its files; no file is read and no
/// loader asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-110, CORE-130
async fn the_list_shows_each_profile_with_the_state_of_its_files() {
    let fake = fitting_comfy();
    let fx = Fx::new(fake.port(), &fake.root());
    let mut mine = profile_with_add_on();
    mine["draft"]["cfg"] = json!(4.5);
    mine["best_for"] = json!(["ink drawings"]);
    put(&fake.root(), ADD_ON);
    Fx::save(&fx.workspace_library(), "mine", "Mine", &mine);
    write_file(
        &fx.ws.join(r"projects\album\project.yaml"),
        b"name: Album\nmodels: {image_generate: mine}\n",
    );

    let answer = fx.call("image.profiles", json!({})).await.unwrap();
    let row_of_mine = row(&answer, "mine");
    assert_eq!(
        *row_of_mine,
        json!({
            "id": "mine", "name": "Mine", "scope": "workspace", "is_default": false,
            "best_for": ["ink drawings"], "presets": [[1024, 1024]],
            "multiple": 16, "min_side": 512, "max_side": 1536, "uses_negative": true,
            "add_ons": [{"name": ADD_ON.1, "size": ADD_ON.2.len(),
                         "sha256": sha256_bytes(ADD_ON.2), "strength": 0.8}],
            "licence": {"name": "A licence", "note": "Any use.", "flags": [],
                        "read": "2026-12-24"},
            "state": "unchecked", "missing": [],
        })
    );
    let anima = row(&answer, "anima");
    assert_eq!(
        (&anima["scope"], &anima["is_default"], &anima["state"]),
        (&json!("shipped"), &json!(true), &json!("missing"))
    );
    assert_eq!(anima["uses_negative"], false);
    assert_eq!(anima["missing"].as_array().unwrap().len(), 3);
    let why = anima["why"].as_str().unwrap();
    assert!(
        why.contains("`anima-turbo-v1.2.safetensors`, 4.18 GB, in `models\\diffusion_models`"),
        "{why}"
    );
    assert!(why.contains("253 MB, in `models\\vae`"), "{why}");
    assert_eq!(answer["refused"], json!([]));
    let asked = |r: &FakeRequest| r.path.contains("object_info");
    assert!(!fake.requests().iter().any(asked), "the loaders were asked");

    // The default is the project's.
    let of_album = json!({"project": "album"});
    let answer = fx.call("image.profiles", of_album).await.unwrap();
    assert_eq!(row(&answer, "mine")["is_default"], true);
    assert_eq!(row(&answer, "anima")["is_default"], false);
    let gone = json!({"project": "gone"});
    let error = fx.call("image.profiles", gone).await.unwrap_err();
    assert_eq!(error.code, codes::PROJECT_UNKNOWN.code);
}
