//! The graphs of the adapter `qwen_image_2_1` (Appendix H "Model profiles"; PFP-R20 to PFP-R22).
//! What every adapter's graph has to do, such as fitting the node classes, is tested beside this.

use lil_core::image::adapters::QWEN_IMAGE_2_1_VERSION;

use super::*;

/// The schedule of [`scheduled`]: no number of it may reach the engine rounded or with an
/// exponent.
const SIGMAS: [f64; 4] = [1.0, 0.978453, 0.00000025, 0.0];

/// A profile of the adapter whose quick settings have `cfg` and the given texts.
fn scheduled(cfg: f64, prefix: &str, negative: &str) -> ModelProfile {
    let mut p = profile(cfg, prefix, negative);
    p.adapter = "qwen_image_2_1".into();
    p.draft.steps = 3;
    p.draft.scheduler = "manual".into();
    p.draft.sigmas = Some(SIGMAS.into());
    p
}

#[test] // spec: IMG-099, IMG-112, PFP-R21
fn the_graph_of_one_picture() {
    let d = draft("a red cube on a table", "a blue ball", &[7]);
    let graph = draft_graph(&scheduled(1.0, "", ""), &installed(&[]), &d).unwrap();
    assert_golden("qwen_image_2_1_one", &graph);
}

#[test] // spec: IMG-099, IMG-112, IMG-142
fn the_graph_of_three_pictures() {
    let d = draft("a red cube on a table", "", &[7, 8, 9]);
    let graph = draft_graph(&scheduled(1.0, "", ""), &installed(&[]), &d).unwrap();
    assert_golden("qwen_image_2_1_three", &graph);
}

#[test] // spec: IMG-099, IMG-100, IMG-112
fn the_graph_with_add_ons_and_the_profiles_own_texts() {
    let p = scheduled(4.5, "a sketch, ", "blurry, ");
    let add_ons = installed(&[(ADD_ONS[0], 0.8), (ADD_ONS[1], -0.25)]);
    let d = draft("a red cube on a table", "a blue ball", &[7]);
    let graph = draft_graph(&p, &add_ons, &d).unwrap();
    assert_golden("qwen_image_2_1_add_ons", &graph);
}

/// The node reads digits and points only: an exponent would become two numbers.
#[test] // spec: IMG-140, PFP-R21
fn the_schedule_comes_back_out_of_its_text() {
    let d = draft("a cube", "", &[7]);
    let graph = sent(&scheduled(1.0, "", ""), &installed(&[]), &d);
    let text = graph["5"]["inputs"]["sigmas"].as_str().unwrap();
    assert!(!text.contains(['e', 'E']), "{text}");
    let read: Vec<f64> = text.split(", ").map(|n| n.parse().unwrap()).collect();
    assert_eq!(read, SIGMAS);
}

/// From the node that saves a picture back to the noise it was drawn from.
#[test] // spec: IMG-142
fn each_picture_is_drawn_from_its_own_noise() {
    let seeds = [(1 << 53) - 1, 0, 7, 8, 7, 1 << 40, 3, 2];
    let d = draft("a cube", "", &seeds);
    let graph = sent(&scheduled(1.0, "", ""), &installed(&[]), &d);
    let from =
        |node: &Value, input: &str| graph[node["inputs"][input][0].as_str().unwrap()].clone();
    for (picture, seed) in (1..).zip(seeds) {
        let save = (picture * 100 + 3).to_string();
        assert_eq!(graph[&save]["class_type"], "SaveImage");
        assert_eq!(picture_of(&save), Some(picture));
        let sampler = from(&from(&graph[&save], "images"), "samples");
        let noise = from(&sampler, "noise");
        assert_eq!(noise["inputs"]["noise_seed"], seed, "picture {picture}");
    }
    assert_eq!(graph.as_object().unwrap().len(), 7 + 8 * 5);
}

/// No such profile is read from a file, and neither message has a text.
#[test] // spec: IMG-099, PFP-R22
fn a_profile_without_a_schedule_or_with_a_finish_is_a_bug() {
    let files = installed_finish(&[]);
    let d = draft("a cube", "a ball", &[7]);
    let p = scheduled(1.0, "", "");
    assert_eq!(version(&p).unwrap(), QWEN_IMAGE_2_1_VERSION);

    let mut finishes = p.clone();
    finishes.finish = finishing().finish;
    let of_finish = finish_graph(&finishes, &files, &d, PathBuf::new()).unwrap_err();
    let mut bare = p;
    bare.draft.sigmas = None;
    let of_draft = draft_graph(&bare, &installed(&[]), &d).unwrap_err();
    for error in [of_finish, of_draft] {
        assert_eq!(error.code, codes::CORE_BUG.code, "{}", error.message);
        assert!(!error.message.contains("cube") && !error.message.contains("ball"));
    }
}
