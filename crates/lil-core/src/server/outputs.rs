//! The folder ComfyUI saves its pictures in, as the inbox and the asset tools ask for it.

use crate::engines::tools::EnginesSlot;
use crate::engines::{EngineClass, EngineState};
use crate::inbox::EngineOutput;

/// `suite.toml` for a reader of `section` at start: `None` for no file, and for a file that
/// can't be read or doesn't parse, which is logged (a malformed file never turns a setting off
/// silently; the engine supervisor logs its own `[engines.comfyui]` the same way). The owned
/// engine's output folder for the inbox (P4b-R32): none until the engines exist, for an attached
/// engine or none, and while the owned one isn't ready.
pub(super) struct EnginesOutput(pub(super) EnginesSlot);

impl EngineOutput for EnginesOutput {
    fn owned_output(&self) -> Option<std::path::PathBuf> {
        let engines = self.0.get()?;
        let status = engines.comfy().status();
        if status.class != EngineClass::Owned || status.state != EngineState::Ready {
            return None;
        }
        let config = engines.comfy_config()?;
        let root = config.root.as_ref()?;
        Some(comfy_output_folder(root, &config.extra_args))
    }
}

impl crate::tools::OutputFolder for EnginesOutput {
    fn owned_output(&self) -> Option<std::path::PathBuf> {
        EngineOutput::owned_output(self)
    }
}

/// The folder an owned ComfyUI at `root` started with `extra_args` saves its outputs in: the
/// last `--output-directory <dir>`, else `<dir>\output` of the last `--base-directory <dir>`,
/// else `<root>\output`. Each flag is read in its `--flag value` and `--flag=value` forms (as
/// ComfyUI's argparse takes them, the last one wins); a relative `<dir>` is under `root`.
fn comfy_output_folder(root: &std::path::Path, extra_args: &[String]) -> std::path::PathBuf {
    let last = |flag: &str| {
        let mut found = None;
        let mut args = extra_args.iter();
        while let Some(arg) = args.next() {
            if arg == flag {
                found = args.next().cloned().or(found);
            } else if let Some(value) = arg
                .strip_prefix(flag)
                .and_then(|rest| rest.strip_prefix('='))
            {
                found = Some(value.to_string());
            }
        }
        found.map(|dir| root.join(dir))
    };
    last("--output-directory")
        .or_else(|| last("--base-directory").map(|base| base.join("output")))
        .unwrap_or_else(|| root.join("output"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: CORE-179
    fn no_output_folder_until_the_engines_slot_is_filled() {
        assert_eq!(EnginesOutput(EnginesSlot::default()).owned_output(), None);
    }

    #[test] // spec: CORE-179
    fn the_output_folder_is_the_one_comfyui_saves_in() {
        let root = std::path::Path::new(r"C:\comfy");
        let args = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();
        let folder = |a: &[&str]| comfy_output_folder(root, &args(a));
        assert_eq!(folder(&[]), root.join("output"));
        assert_eq!(folder(&["--lowvram"]), root.join("output"));
        // `--output-directory` in both forms; a relative one is under the root.
        assert_eq!(
            folder(&["--output-directory", r"D:\renders"]),
            std::path::Path::new(r"D:\renders")
        );
        assert_eq!(
            folder(&[r"--output-directory=D:\renders"]),
            std::path::Path::new(r"D:\renders")
        );
        assert_eq!(folder(&["--output-directory", "out"]), root.join("out"));
        // `--base-directory` gives its `output`, in both forms.
        assert_eq!(
            folder(&["--base-directory", r"E:\base"]),
            std::path::Path::new(r"E:\base\output")
        );
        assert_eq!(
            folder(&[r"--base-directory=E:\base"]),
            std::path::Path::new(r"E:\base\output")
        );
        // `--output-directory` wins over `--base-directory`, and the last of a flag wins.
        assert_eq!(
            folder(&["--output-directory=a", "--base-directory", "b"]),
            root.join("a")
        );
        assert_eq!(
            folder(&["--output-directory", "a", "--output-directory=c"]),
            root.join("c")
        );
        // A flag with no value after it, or another flag's name, names nothing.
        assert_eq!(folder(&["--output-directory"]), root.join("output"));
        assert_eq!(folder(&["--output-directoryx=a"]), root.join("output"));
    }
}
