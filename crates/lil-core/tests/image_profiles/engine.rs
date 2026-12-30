//! Another program's ComfyUI: one that takes its models from another folder, or whose loaders don't
//! list the files.

use std::net::TcpListener;

use super::*;

/// An engine that takes its models from another folder ends the job, and the list says so too
/// from then on. While no engine answered, nothing was known to be elsewhere.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130, QA-002
async fn an_engine_that_appears_later_with_other_models_ends_the_job() {
    let configured = fitting_comfy();
    let other = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fx = Fx::new(port, &configured.root());
    assert_eq!(fx.state(&profile()).await, State::Unchecked);

    let foreign = FakeComfy::serve(listener, other.path());
    foreign.set_argv(&[&main_py(other.path())]);
    foreign.set_object_info(lists(&[]));
    let error = fx.refused(&profile()).await;
    assert_eq!(error.code, codes::COMFYUI_UNREACHABLE.code);
    assert_eq!(
        error.message,
        format!(
            "The ComfyUI that answers on port {port} takes its models from `{}`, and not from \
             the ComfyUI that LILITH is set up for. Close that ComfyUI, or set root under \
             [engines.comfyui] in suite.toml to its folder.",
            other.path().display()
        )
    );
    assert!(!sent(&foreign));
    assert_eq!(fx.state(&profile()).await, State::Unknown(error.message));
}

/// A command line that names no folder says nothing: the loaders' lists tell.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130, QA-002
async fn an_engine_whose_lists_lack_the_files_ends_the_job() {
    let fake = fitting_comfy();
    fake.set_argv(&[r"ComfyUI\main.py"]);
    fake.set_object_info(for_pictures(&ModelFiles {
        diffusion_models: &["theirs.safetensors"],
        text_encoders: &[ENCODER.1],
        vae: &[VAE.1],
        ..ModelFiles::default()
    }));
    let fx = Fx::new(fake.port(), &fake.root());
    let error = fx.refused(&profile()).await;
    assert_eq!(error.code, codes::COMFYUI_UNREACHABLE.code);
    let start = format!(
        "The ComfyUI on port {} doesn't offer `draw.safetensors`, which your ComfyUI's folder has. ",
        fake.port()
    );
    assert!(error.message.starts_with(&start), "{}", error.message);
    assert!(!sent(&fake));
}

/// The configured ComfyUI under another spelling of its path, and through a link, is itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130
#[allow(clippy::disallowed_methods, reason = "a test's own link")]
async fn the_configured_engine_is_known_by_any_path() {
    let fake = fitting_comfy();
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("linked");
    lil_platform::fs::create_junction(&link, &fake.root()).unwrap();
    let fx = Fx::new(fake.port(), &fake.root());
    let spelled = main_py(&fake.root()).to_uppercase().replace('\\', "/");
    for script in [spelled, main_py(&link)] {
        fake.set_argv(&[&script]);
        assert_eq!(fx.found(&profile()).await["files"][0][1], MODEL.1);
    }
}
