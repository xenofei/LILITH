//! Where a running ComfyUI takes its models from, and what its loaders list (Appendix H "Another
//! program's ComfyUI"). The core uses whatever ComfyUI answers on the port, and that may be one
//! with other models than the configured root's.

use std::path::{Path, PathBuf};

use lil_platform::fs::SystemProbe;
use serde_json::Value;

use super::client::{ComfyClient, ComfyError};
use super::inventory::argv_of;
use super::model_walk::folder_key;
use crate::engines::config::is_flag;

/// The flags that move ComfyUI's folders, each with its shortest form no other flag of
/// ComfyUI's shares.
const BASE_DIRECTORY: (&str, &str) = ("--base-directory", "--ba");
const MODELS_DIRECTORY: (&str, &str) = ("--models-directory", "--mo");

/// The command line of the ComfyUI that answers now.
///
/// # Errors
/// [`ComfyError`].
pub async fn command_line(client: &ComfyClient) -> Result<Vec<String>, ComfyError> {
    Ok(argv_of(&client.system_stats().await?))
}

/// The folder the ComfyUI with the command line `args` takes its models from, when it isn't the
/// one in `root`: `--models-directory`, compared with `<root>\models`; else `--base-directory`,
/// else the folder of the script, both compared with `root`. The file system says whether two
/// folders are one, so another spelling or a link changes nothing. A relative path says nothing.
pub async fn elsewhere(root: &Path, args: &[String]) -> Option<PathBuf> {
    let (dir, own) = named_folder(root, args)?;
    let found = tokio::task::spawn_blocking(move || {
        let other = folder_key(&dir, &SystemProbe) != folder_key(&own, &SystemProbe);
        other.then_some(dir)
    });
    found.await.ok().flatten()
}

/// The absolute folder `args` names for the models, and the one it would be in `root`.
fn named_folder(root: &Path, args: &[String]) -> Option<(PathBuf, PathBuf)> {
    let (named, own) = if let Some(dir) = value_of(args, MODELS_DIRECTORY) {
        (PathBuf::from(dir), root.join("models"))
    } else if let Some(dir) = value_of(args, BASE_DIRECTORY) {
        (PathBuf::from(dir), root.to_path_buf())
    } else {
        let script = args.first().filter(|arg| !arg.starts_with('-'))?;
        (
            Path::new(script).parent()?.to_path_buf(),
            root.to_path_buf(),
        )
    };
    named.is_absolute().then_some((named, own))
}

/// The value `args` gives `flag`, as argparse takes it: whole or shortened, as `--flag value` or
/// `--flag=value`, the last one when there are several.
fn value_of<'a>(args: &'a [String], (flag, shortest): (&str, &str)) -> Option<&'a str> {
    let given = |arg: &str| arg.starts_with(shortest) && is_flag(arg, flag);
    let at = args.iter().rposition(|arg| given(arg))?;
    match args[at].split_once('=') {
        Some((_, value)) => Some(value),
        None => args.get(at + 1).map(String::as_str),
    }
    .filter(|value| !value.is_empty())
}

/// The names the loader `class` offers now for its input `input`; none when ComfyUI has no such
/// class or input. Asked of the engine each time: a file added since it started is listed too.
///
/// # Errors
/// [`ComfyError`].
pub async fn listed(
    client: &ComfyClient,
    class: &str,
    input: &str,
) -> Result<Vec<String>, ComfyError> {
    Ok(names_of(&client.object_info_of(class).await?, input))
}

/// The names in the input `input` of a class's object info, in either of the shapes ComfyUI has:
/// `[[names…], {…}]` and `["COMBO", {"options": [names…]}]`.
fn names_of(info: &Value, input: &str) -> Vec<String> {
    let inputs = &info["input"];
    let input = inputs["required"]
        .get(input)
        .or_else(|| inputs["optional"].get(input))
        .unwrap_or(&Value::Null);
    input[0]
        .as_array()
        .or_else(|| input[1]["options"].as_array())
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn named(args: &[&str]) -> Option<(String, String)> {
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        named_folder(Path::new(r"C:\comfy"), &args)
            .map(|(dir, own)| (dir.display().to_string(), own.display().to_string()))
    }

    #[test] // spec: CORE-130
    fn the_flag_that_counts_first_names_the_folder() {
        let base = |dir: &str| Some((dir.to_string(), r"C:\comfy".to_string()));
        let models = |dir: &str| Some((dir.to_string(), r"C:\comfy\models".to_string()));
        assert_eq!(named(&[r"D:\other\main.py"]), base(r"D:\other"));
        assert_eq!(
            named(&[r"D:\other\main.py", "--base-directory", r"E:\base"]),
            base(r"E:\base")
        );
        assert_eq!(
            named(&[
                "main.py",
                "--models-directory",
                r"F:\m",
                r"--base-directory=E:\base"
            ]),
            models(r"F:\m")
        );
        // The last one of a flag counts.
        assert_eq!(
            named(&[
                "main.py",
                r"--base-directory=E:\one",
                "--base-directory",
                r"E:\two"
            ]),
            base(r"E:\two")
        );
    }

    #[test] // spec: CORE-130
    fn a_shortened_flag_counts_and_another_one_does_not() {
        let base = Some((r"E:\base".to_string(), r"C:\comfy".to_string()));
        let models = Some((r"F:\m".to_string(), r"C:\comfy\models".to_string()));
        assert_eq!(named(&["main.py", "--ba", r"E:\base"]), base);
        assert_eq!(named(&["main.py", r"--base-dir=E:\base"]), base);
        assert_eq!(named(&["main.py", "--mo", r"F:\m"]), models);
        assert_eq!(named(&["main.py", r"--models-dir=F:\m"]), models);
        for other in ["--b", "--m", "--max-upload-size", "--bases", "--multi-user"] {
            assert_eq!(named(&["main.py", other, r"E:\base"]), None, "{other}");
        }
    }

    #[test] // spec: CORE-130
    fn a_relative_path_says_nothing() {
        for args in [
            &["main.py"][..],
            &[r"ComfyUI\main.py"],
            &["main.py", "--base-directory", r"..\base"],
            // The flag that counts first is relative: the others don't count then.
            &[r"D:\other\main.py", "--models-directory", "m"],
            &["--port", "8188"],
            &[],
        ] {
            assert_eq!(named(args), None, "{args:?}");
        }
    }

    #[test] // spec: CORE-130
    fn both_shapes_of_a_list_are_read() {
        let info = json!({"input": {
            "required": {"old": [["a", "b"], {"tooltip": "x"}],
                         "new": ["COMBO", {"multiselect": false, "options": ["c"]}],
                         "text": ["STRING", {"multiline": true}]},
            "optional": {"more": [["d"]]}}});
        assert_eq!(names_of(&info, "old"), ["a", "b"]);
        assert_eq!(names_of(&info, "new"), ["c"]);
        assert_eq!(names_of(&info, "more"), ["d"]);
        for none in ["text", "missing"] {
            assert_eq!(names_of(&info, none), Vec::<String>::new(), "{none}");
        }
        assert_eq!(names_of(&Value::Null, "old"), Vec::<String>::new());
    }
}
