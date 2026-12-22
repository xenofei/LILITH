//! `lil-test-restic`: the stand-in for `restic.exe` that unit and E2E tests run instead of the
//! real tool (OPS-090).
//!
//! Each call first appends one JSON line `{"args": [...], "env": [...], "parent": n | null}` to
//! the file `LIL_TEST_RESTIC_LOG` names: its arguments, the sorted names of the environment
//! variables it was started with, and its parent's process id. Never the variables' values, so a
//! test can check that no secret reached the child's command line, and that a variable reached
//! it only by name. The parent shows which process ran it: run as restic's
//! `--password-command`, it tells whether restic started it directly or through a shell.
//!
//! It then reads the script `LIL_TEST_RESTIC_SCRIPT` names, a JSON array of rows
//! `{ "args_contain": [...], "stdout": [...], "exit": n }`, takes the first row each of whose
//! `args_contain` strings is one of its arguments (an empty list matches any call), writes that
//! row's `stdout` lines to its standard output and exits with its `exit`. A row may also have
//! `"stderr": [...]`, lines written to its standard error; `"line_ms": n`, a wait before each
//! `stdout` line (a call that runs a while, printing as it goes); `"repeat": n`, how many times
//! its `stdout` lines are written over (once by default); `"wait_for": "<path>"`, a file
//! it waits for (up to a minute) before its first line, so a test decides when the call goes
//! on; `"times": n`, after which the row matches no more calls (its uses are counted in the
//! file `<script>.used`, so a first call can fail and the retry succeed); and `"files": {"<a/b>":
//! "<text>"}`, files it writes, before its first line, under the folder its `--target` argument
//! names (a `restore`), never replacing one. When a variable is
//! unset, the log or the script can't be used, or no row matches, it says so on its standard
//! error and exits 2.

use std::io::Write as _;

use lil_platform::process::{ProcessInspector as _, SystemInspector};
use serde_json::Value;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => std::process::exit(code),
        Err(why) => {
            eprintln!("lil-test-restic: {why}");
            std::process::exit(2);
        }
    }
}

fn run(args: &[String]) -> Result<i32, String> {
    let var = |name: &str| std::env::var_os(name).ok_or_else(|| format!("{name} isn't set"));
    let log = var("LIL_TEST_RESTIC_LOG")?;
    let mut names: Vec<String> = std::env::vars_os()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect();
    names.sort();
    let parent = SystemInspector
        .inspect(std::process::id())
        .ok()
        .and_then(|me| me.parent_pid);
    let line = serde_json::json!({ "args": args, "env": names, "parent": parent }).to_string();
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
        .and_then(|mut f| writeln!(f, "{line}"))
        .map_err(|e| format!("can't append to the log: {e}"))?;

    let script = var("LIL_TEST_RESTIC_SCRIPT")?;
    let text =
        std::fs::read_to_string(&script).map_err(|e| format!("can't read the script: {e}"))?;
    let rows: Value =
        serde_json::from_str(&text).map_err(|e| format!("the script isn't JSON: {e}"))?;
    let rows = rows.as_array().ok_or("the script isn't a JSON array")?;
    let used_file = {
        let mut name = script.clone();
        name.push(".used");
        std::path::PathBuf::from(name)
    };
    let mut used: serde_json::Map<String, Value> = std::fs::read_to_string(&used_file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    for (i, row) in rows.iter().enumerate() {
        let wanted = row["args_contain"]
            .as_array()
            .ok_or("a row has no args_contain list")?;
        let matches = wanted
            .iter()
            .all(|w| w.as_str().is_some_and(|w| args.iter().any(|a| a == w)));
        if !matches {
            continue;
        }
        if let Some(times) = row["times"].as_u64() {
            let count = used
                .get(&i.to_string())
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if count >= times {
                continue;
            }
            used.insert(i.to_string(), Value::from(count + 1));
            std::fs::write(&used_file, Value::Object(used.clone()).to_string())
                .map_err(|e| format!("can't count the row's uses: {e}"))?;
        }
        if let Some(path) = row["wait_for"].as_str() {
            let path = std::path::Path::new(path);
            let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while !path.exists() {
                if std::time::Instant::now() > until {
                    return Err(format!("{} didn't appear within a minute", path.display()));
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        if let Some(files) = row["files"].as_object() {
            write_files(args, files)?;
        }
        let line_ms = row["line_ms"].as_u64().unwrap_or(0);
        let mut out = std::io::stdout().lock();
        let lines = row["stdout"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let repeat = usize::try_from(row["repeat"].as_u64().unwrap_or(1)).unwrap_or(usize::MAX);
        for l in std::iter::repeat_n(lines, repeat).flatten() {
            let l = l.as_str().ok_or("a stdout line isn't a string")?;
            if line_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(line_ms));
            }
            writeln!(out, "{l}").map_err(|e| format!("can't write: {e}"))?;
            out.flush().map_err(|e| format!("can't write: {e}"))?;
        }
        out.flush().map_err(|e| format!("can't write: {e}"))?;
        drop(out);
        let mut err = std::io::stderr().lock();
        for l in row["stderr"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
            let l = l.as_str().ok_or("a stderr line isn't a string")?;
            writeln!(err, "{l}").map_err(|e| format!("can't write: {e}"))?;
        }
        drop(err);
        let code = row["exit"].as_i64().ok_or("a row has no exit code")?;
        return i32::try_from(code).map_err(|_| "a row's exit code is out of range".to_string());
    }
    Err(format!("no script row matches {args:?}"))
}

/// Writes each of `files` (a `/`-separated path and its text) under the folder after `--target`
/// in `args`, never replacing a file.
fn write_files(args: &[String], files: &serde_json::Map<String, Value>) -> Result<(), String> {
    let target = args
        .iter()
        .position(|a| a == "--target")
        .and_then(|i| args.get(i + 1))
        .ok_or("a row with files, but no --target")?;
    for (rel, text) in files {
        let path = rel
            .split('/')
            .fold(std::path::PathBuf::from(target), |acc, n| acc.join(n));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("can't make a folder: {e}"))?;
        }
        let text = text.as_str().ok_or("a file's text isn't a string")?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(|e| format!("can't write a file: {e}"))?;
    }
    Ok(())
}
