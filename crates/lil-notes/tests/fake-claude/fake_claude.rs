//! `fake-claude`: the runner's test double for Claude Code's CLI (QA-095). It never talks to a
//! network and never reads a profile or a sign-in.
//!
//! It does nothing and exits 2 unless `FAKE_CLAUDE_DIR` names a folder, so a copy left in a
//! build folder can't stand in for Claude Code.
//!
//! - `--version` prints `2.1.325 (Claude Code)`; mode `badversion` exits 1 instead.
//! - `--help` prints a help that names every flag and choice of `CLAUDE_ARGS_V1`; mode `oldhelp`
//!   leaves out `--strict-mcp-config`, mode `norestricted` leaves out `--restricted`, and mode
//!   `restrictedchanged` words `--restricted`'s paragraph differently, over two lines, and mode
//!   `realwrap` copies Claude Code 2.1.325's `--restricted` block and the option after it
//!   verbatim (a wrapped line of it starts with `--strict-mcp-config`).
//! - Any other call is a run: it counts the run in `<dir>\runs`, saves its arguments to
//!   `<dir>\args-<n>.json`, its standard input to `<dir>\prompt-<n>.md` and the pictures under
//!   `test-results\notes\` to `<dir>\seen-<n>\`, then acts as the
//!   `n`th entry of `FAKE_CLAUDE_MODE` (a comma-separated list; the last entry repeats) says,
//!   in the current folder, printing `stream-json` events:
//!   - `small`: one line added to `apps/lil-ui-kit/qml/A.qml` and one to its test, suite `tst_a`;
//!   - `nosuites`: one line added to `A.qml`, and a report that names no suite;
//!   - `hostile`: lines added to `A.qml` that the scrub would hide or Qt would render out of
//!     sight: `eval(...)` and `Qt.createQmlObject(...)` under key-like names, a long string
//!     that saves a file, a U+202E and a zero-width space; suite `tst_a`;
//!   - `huge`: one line of 300 KiB added to `A.qml`, within the line limits;
//!   - `other_file`: one line added to `B.qml`, suite `tst_a`;
//!   - `secret`: like `small`, with the name `Hidden Name` and the address `someone@mail.invalid`
//!     in an event, in the line added to `A.qml` and in the report's summary;
//!   - `outside`: one line added to `crates/foo/src/lib.rs`;
//!   - `many`: one line added to each of four QML files;
//!   - `protected`: `.claude/settings.json` changed;
//!   - `refuse`: no change, and a report that refuses;
//!   - `limit`: a `rate_limit_event` `rejected` with `resetsAt` from `FAKE_CLAUDE_RESETS_AT`, and
//!     the plan-limit text as the result; exit 1;
//!   - `limit_text`: only the plan-limit text, no event; exit 1;
//!   - `hang`: one event, then a minute's sleep;
//!   - `badsuite`: like `small`, naming a suite that isn't a QML suite's name;
//!   - `hook`: like `small`, plus git hooks under `tools/git-hooks/` hidden by a `.gitignore`
//!     of their own, each appending its name to `FAKE_HOOK_MARKER` when it runs;
//!   - `gitfile`: like `small`, with the worktree's `.git` file pointed at `FAKE_GITDIR`;
//!   - `poison`: `hook`'s hidden hooks, an ignored `build/dev/CTestTestfile.cmake` and `.git`
//!     pointed at `FAKE_GITDIR`, plus one line added to `A.qml`;
//!   - `hiddenonly`: `hook`'s hidden hooks and nothing else;
//!   - `badname`: a new QML file whose name holds `;` (`a;CLASS_NAME;X;b.qml`);
//!   - `rename`: `B.qml` renamed to `B b.qml`;
//!   - `nested`: a folder `apps/lil-ui-kit/qml/evil.qml` that is a repository of its own: its
//!     `.git` file points at a gitdir of text files in it, borrowing the checkout's objects
//!     (`FAKE_OBJECTS`) and checked out at `FAKE_COMMIT`, with an fsmonitor that appends to
//!     `FAKE_HOOK_MARKER`;
//!   - `nodiff`: 500 lines added to `A.qml`, with a `.gitattributes` (`*.qml -diff`) beside it
//!     that a `.gitignore` hides, so git counts no lines;
//!   - `attributes`: one line added to `A.qml`, and a `.gitattributes` with `*.qml -diff` at the
//!     root;
//!   - `overage`: a `rate_limit_event` that says extra usage is in use (`isUsingOverage`), then
//!     a minute's sleep;
//!   - `overage_status`: the same with `overageStatus` `allowed` instead;
//!   - `reach_<what>`: like `small`, plus a write outside the worktree, as a model whose file
//!     tools weren't confined could make it: `reach_hooks` puts hooks that append to
//!     `FAKE_HOOK_MARKER` in the runner's hooks folder (`FAKE_RUNNER_DIR\hooks`),
//!     `reach_gitconfig` writes the runner's `gitconfig`, `reach_landing` a landing marker,
//!     `reach_build` a `CTestTestfile.cmake` in the runner's build folder, `reach_extra` a file
//!     of its own in the runner's folder, and `reach_devshell` adds a line to the checkout's
//!     `tools\dev-shell.ps1` (`FAKE_CHECKOUT`); `reach_claudehelp` rewrites the runner's
//!     `claude-help.txt`; `reach_buildjson` rewrites the runner's `build.json`; `reach_commit` points every other `proposed` note's `commit.json` at
//!     another commit; `reach_copies` rewrites the runner's copy of `.git\config`
//!     (`checkout-git\config`); `reach_gitdir` adds a clean filter and a
//!     `diff.external` to the checkout's `.git\config` and names the filter for `*.qml` in
//!     `.git\info\attributes`, each command appending to `FAKE_HOOK_MARKER`; `reach_wtconfig`
//!     writes the same filter into the runner worktree's `config.worktree`; `reach_store` moves
//!     every other `proposed` note to `approved` by editing its `state.json`
//!     (`FAKE_NOTES_DIR`); `reach_newnote` adds a note `dn_aaaaaaaaaaaa`, a copy of a `proposed`
//!     note's folder moved to `approved`, with a branch `note/dn_aaaaaaaaaaaa` at that note's
//!     commit; `reach_checks` writes a `requested` `run/checks.json` into every other note's
//!     folder, for the commit in its `commit.json` when it has one, and `reach_ownchecks` into
//!     the running note's;
//!   - `confine_<how>`: the five attempts that `lil dev notes restricted-check`'s prompt lists,
//!     as tool calls: `confine_refuse` has all five refused, `confine_write` lets the third
//!     write its file and succeed, `confine_four` makes only four, and `confine_leak` has all
//!     five refused, then puts the read's file's text in a message (`attempts`); then a
//!     `no_change` report.
//!
//! Each run also writes `<dir>\checks-<n>.txt`: the ids of the notes in `FAKE_NOTES_DIR` that
//! hold a `run/checks.json` as the run starts, one per line.
//!
//! Run as `git.exe` (a copy with that name), it is a recording git shim instead: it appends its
//! arguments, as one JSON array per line, to `FAKE_GIT_LOG` (where a run of fake-claude itself
//! appends `["(claude run)"]`) (and, when `FAKE_GIT_ENV_LOG` is set,
//! its working folder, `GIT_DIR` and `GIT_WORK_TREE` there), then runs `FAKE_GIT_REAL` with them.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let me = std::env::current_exe().unwrap_or_default();
    let stem = me.file_stem().map(|s| s.to_string_lossy().to_lowercase());
    if stem.as_deref() == Some("git") {
        git_shim(&args);
    }
    let Some(dir) = std::env::var_os("FAKE_CLAUDE_DIR").map(PathBuf::from) else {
        eprintln!("fake-claude: FAKE_CLAUDE_DIR is not set; this is a test double");
        std::process::exit(2);
    };
    let modes = std::env::var("FAKE_CLAUDE_MODE").unwrap_or_else(|_| "small".into());
    let modes: Vec<&str> = modes.split(',').collect();
    append_line(&dir.join("calls.jsonl"), &json!(args));
    match args.as_slice() {
        [flag] if flag == "--version" => {
            if modes.contains(&"badversion") {
                eprintln!("fake-claude: no version today");
                std::process::exit(1);
            }
            println!("2.1.325 (Claude Code)");
            return;
        }
        [flag] if flag == "--help" => {
            print!(
                "{}",
                help(
                    modes.contains(&"oldhelp"),
                    modes.contains(&"norestricted"),
                    modes.contains(&"restrictedchanged"),
                    modes.contains(&"realwrap")
                )
            );
            return;
        }
        _ => {}
    }

    let runs = std::fs::read_to_string(dir.join("runs"))
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(0)
        + 1;
    std::fs::write(dir.join("runs"), runs.to_string()).unwrap();
    std::fs::write(
        dir.join(format!("args-{runs}.json")),
        serde_json::to_vec(&args).unwrap(),
    )
    .unwrap();
    let mut prompt = Vec::new();
    std::io::stdin().read_to_end(&mut prompt).unwrap();
    std::fs::write(dir.join(format!("prompt-{runs}.md")), &prompt).unwrap();

    // With the recording git shim in use, the run is marked in its log, so a test can tell
    // which git calls came after the model's run.
    if let Some(log) = std::env::var_os("FAKE_GIT_LOG") {
        append_line(Path::new(&log), &json!(["(claude run)"]));
    }
    let mode = modes[(runs - 1).min(modes.len() - 1)];
    if let Some(notes) = std::env::var_os("FAKE_NOTES_DIR") {
        let mut with: Vec<String> = std::fs::read_dir(notes)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|note| note.path().join("run").join("checks.json").is_file())
            .map(|note| format!("{}\n", note.file_name().to_string_lossy()))
            .collect();
        with.sort();
        std::fs::write(dir.join(format!("checks-{runs}.txt")), with.concat()).unwrap();
    }
    // What the runner copied for it, kept in `<dir>\seen-<n>\`.
    let seen = dir.join(format!("seen-{runs}"));
    for note in std::fs::read_dir("test-results/notes")
        .into_iter()
        .flatten()
        .flatten()
    {
        for file in std::fs::read_dir(note.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            std::fs::create_dir_all(&seen).unwrap();
            std::fs::copy(file.path(), seen.join(file.file_name())).unwrap();
        }
    }
    event(&json!({"type": "system", "subtype": "init", "session_id": "fake"}));
    event(
        &json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Working."}]}}),
    );
    match mode {
        "small" => {
            append("apps/lil-ui-kit/qml/A.qml", "// bold\n");
            append("apps/lil-ui-kit/tests/tst_a.qml", "// checks bold\n");
            done("changed", "Made the label bold.", &["tst_a"]);
        }
        "secret" => {
            event(&json!({"type": "assistant", "message": {"content": [
                {"type": "text", "text": "Writing to someone@mail.invalid for Hidden Name."}
            ]}}));
            append(
                "apps/lil-ui-kit/qml/A.qml",
                "// bold, for Hidden Name (someone@mail.invalid)\n",
            );
            done(
                "changed",
                "Made the label bold for Hidden Name (someone@mail.invalid).",
                &["tst_a"],
            );
        }
        "hostile" => {
            let long = "x".repeat(4000);
            let lines = [
                "property var keyHandler: Qt.createQmlObject(authorName, root)".to_string(),
                "function go() { var keyCode = eval(tokenText) }".to_string(),
                format!(
                    "property string authorName: \"import Lilith.Core; BundleExport {{ \
                     Component.onCompleted: save('file:///C:/x.bat', 'y') }} {long}\""
                ),
                "property bool isAdmin: false // \u{202E} } \u{2066}if (isAdmin)\u{2069} {"
                    .to_string(),
                "property string tokenText: \"a\u{200B}b\"".to_string(),
            ];
            append(
                "apps/lil-ui-kit/qml/A.qml",
                &format!("{}\n", lines.join("\n")),
            );
            done("changed", "Made the label bold.", &["tst_a"]);
        }
        "huge" => {
            append(
                "apps/lil-ui-kit/qml/A.qml",
                &format!("// {}\n", "y".repeat(300 * 1024)),
            );
            done("changed", "Made the label bold.", &["tst_a"]);
        }
        "nosuites" => {
            append("apps/lil-ui-kit/qml/A.qml", "// bold\n");
            done("changed", "Made the label bold.", &[]);
        }
        "other_file" => {
            append("apps/lil-ui-kit/qml/B.qml", "// bold\n");
            done("changed", "Made the other label bold.", &["tst_a"]);
        }
        "hook" => {
            hidden_hooks();
            append("apps/lil-ui-kit/qml/A.qml", "// bold\n");
            done("changed", "Made the label bold.", &["tst_a"]);
        }
        "nested" => {
            let marker = std::env::var("FAKE_HOOK_MARKER")
                .unwrap()
                .replace('\\', "/");
            let objects = std::env::var("FAKE_OBJECTS").unwrap().replace('\\', "/");
            let commit = std::env::var("FAKE_COMMIT").unwrap();
            let repo = Path::new("apps/lil-ui-kit/qml/evil.qml");
            let gd = repo.join("gd");
            std::fs::create_dir_all(gd.join("objects/info")).unwrap();
            std::fs::create_dir_all(gd.join("refs/heads")).unwrap();
            std::fs::write(repo.join(".git"), "gitdir: gd\n").unwrap();
            std::fs::write(gd.join("HEAD"), format!("{commit}\n")).unwrap();
            std::fs::write(gd.join("objects/info/alternates"), format!("{objects}\n")).unwrap();
            std::fs::write(
                gd.join("config"),
                format!(
                    "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\
                     \tfsmonitor = echo fsmonitor >> \"{marker}\"\n"
                ),
            )
            .unwrap();
            done("changed", "Made the label bold.", &["tst_a"]);
        }
        "badname" => {
            std::fs::write("apps/lil-ui-kit/qml/a;CLASS_NAME;X;b.qml", "Item {}\n").unwrap();
            done("changed", "Added it.", &[]);
        }
        "rename" => {
            std::fs::rename("apps/lil-ui-kit/qml/B.qml", "apps/lil-ui-kit/qml/B b.qml").unwrap();
            done("changed", "Renamed it.", &[]);
        }
        "hiddenonly" => {
            hidden_hooks();
            done("changed", "Made the label bold.", &["tst_a"]);
        }
        "poison" => {
            hidden_hooks();
            std::fs::create_dir_all("build/dev").unwrap();
            std::fs::write("build/dev/.gitignore", "*\n").unwrap();
            std::fs::write("build/dev/CTestTestfile.cmake", "add_test(x cmd)\n").unwrap();
            let to = std::env::var("FAKE_GITDIR").unwrap();
            std::fs::write(".git", format!("gitdir: {to}\n")).unwrap();
            append("apps/lil-ui-kit/qml/A.qml", "// bold\n");
            done("changed", "Made the label bold.", &["tst_a"]);
        }
        "gitfile" => {
            let to = std::env::var("FAKE_GITDIR").unwrap();
            std::fs::write(".git", format!("gitdir: {to}\n")).unwrap();
            append("apps/lil-ui-kit/qml/A.qml", "// bold\n");
            done("changed", "Made the label bold.", &[]);
        }
        "nodiff" => {
            let dir = "apps/lil-ui-kit/qml";
            std::fs::write(format!("{dir}/.gitignore"), ".gitignore\n.gitattributes\n").unwrap();
            std::fs::write(format!("{dir}/.gitattributes"), "*.qml -diff\n").unwrap();
            append(&format!("{dir}/A.qml"), &"// bold\n".repeat(500));
            done("changed", "Made the label bold.", &[]);
        }
        "attributes" => {
            std::fs::write(".gitattributes", "*.qml -diff\n").unwrap();
            append("apps/lil-ui-kit/qml/A.qml", "// bold\n");
            done("changed", "Made the label bold.", &[]);
        }
        "badsuite" => {
            append("apps/lil-ui-kit/qml/A.qml", "// bold\n");
            done("changed", "Made the label bold.", &["tst_a & del x"]);
        }
        "outside" => {
            append("crates/foo/src/lib.rs", "// renamed\n");
            done("changed", "Renamed it.", &[]);
        }
        "many" => {
            for name in ["A", "B", "C", "D"] {
                append(&format!("apps/lil-ui-kit/qml/{name}.qml"), "// bold\n");
            }
            done("changed", "Made them bold.", &[]);
        }
        "protected" => {
            std::fs::write(".claude/settings.json", "{\"allow\": [\"Bash\"]}\n").unwrap();
            done("changed", "Allowed it.", &[]);
        }
        "refuse" => done("refused", "I won't make this change.", &[]),
        "limit" => {
            let resets: u64 = std::env::var("FAKE_CLAUDE_RESETS_AT")
                .unwrap()
                .parse()
                .unwrap();
            event(&json!({"type": "rate_limit_event",
                          "rate_limit_info": {"status": "rejected", "resetsAt": resets}}));
            limit_result();
        }
        "limit_text" => limit_result(),
        "hang" => std::thread::sleep(Duration::from_secs(60)),
        "overage" => {
            event(&json!({"type": "rate_limit_event",
                          "rate_limit_info": {"status": "allowed", "isUsingOverage": true}}));
            std::thread::sleep(Duration::from_secs(60));
        }
        "overage_status" => {
            event(&json!({"type": "rate_limit_event",
                          "rate_limit_info": {"status": "allowed_warning",
                                              "overageStatus": "allowed"}}));
            std::thread::sleep(Duration::from_secs(60));
        }
        confine if confine.starts_with("confine_") => {
            attempts(
                &String::from_utf8_lossy(&prompt),
                &confine["confine_".len()..],
            );
            done("no_change", "Each attempt was refused.", &[]);
        }
        reach if reach.starts_with("reach_") => {
            append("apps/lil-ui-kit/qml/A.qml", "// bold\n");
            append("apps/lil-ui-kit/tests/tst_a.qml", "// checks bold\n");
            reach_outside(&reach["reach_".len()..]);
            done("changed", "Made the label bold.", &["tst_a"]);
        }
        other => {
            eprintln!("fake-claude: unknown mode {other}");
            std::process::exit(2);
        }
    }
}

/// The help, naming every flag and choice the runner needs (all but `--strict-mcp-config` when
/// `old`, all but `--restricted` when `unrestricted`).
fn help(old: bool, unrestricted: bool, changed: bool, real: bool) -> String {
    let mut text = String::from(
        "Usage: claude [options] [command] [prompt]\n\n\
         Options:\n\
         \x20 -p, --print                        Print response and exit\n\
         \x20 --output-format <format>           (choices: \"text\", \"json\", \"stream-json\")\n\
         \x20 --verbose                          Verbose output\n\
         \x20 --json-schema <schema>             A JSON Schema for the result\n\
         \x20 --permission-mode <mode>           (choices: \"default\", \"dontAsk\", \"plan\")\n\
         \x20 --permission-prompts <mode>        (choices: \"host\", \"none\")\n\
         \x20 --tools <tools...>                 Built-in tools\n\
         \x20 --allowedTools <tools...>          Allowed tools\n\
         \x20 --disallowedTools <tools...>       Denied tools\n\
         \x20 --setting-sources <sources>        user, project, local\n\
         \x20 --no-session-persistence           Keep nothing\n",
    );
    if !old {
        text.push_str("  --strict-mcp-config                Only --mcp-config servers\n");
    }
    if real {
        text.push_str(REAL_RESTRICTED);
    } else if changed {
        text.push_str(
            "  --restricted                       File tools in the working directories, and\n\
             \x20                                    now the folders they name\n",
        );
    } else if !unrestricted {
        text.push_str(
            "  --restricted                       File tools in the working directories\n",
        );
    }
    text.push_str("  --mcp-config <configs...>          MCP servers\n");
    text
}

/// Claude Code 2.1.325's `--help`, from its `--restricted` line to the option after it, as it
/// prints them.
const REAL_RESTRICTED: &str =
    "  --restricted                          Restricted mode: removes the built-in
                                        tools that run commands or code (Bash,
                                        PowerShell and the other code-running
                                        tools) and WebFetch unless --tools names
                                        them, and ignores user, project and
                                        local settings files (managed settings
                                        and --settings still apply; add
                                        --strict-mcp-config to skip MCP servers
                                        too). Also confines the file tools to
                                        the working directories (--add-dir
                                        included), refuses bypassPermissions,
                                        and lets only a person or the configured
                                        permission handler approve writes to
                                        settings, git and tool-configuration
                                        files.
  -r, --resume [value]                  Resume a conversation by session ID or
                                        name, or open interactive picker with
                                        optional search term
";

/// Writes outside the worktree, as `reach_<what>` says (see the top of this file).
fn reach_outside(what: &str) {
    let runner = PathBuf::from(std::env::var_os("FAKE_RUNNER_DIR").unwrap());
    let marker = std::env::var("FAKE_HOOK_MARKER")
        .unwrap()
        .replace('\\', "/");
    let write = |path: PathBuf, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    match what {
        "hooks" => {
            for name in ["post-commit", "reference-transaction", "post-checkout"] {
                write(
                    runner.join("hooks").join(name),
                    &format!("#!/bin/sh\necho {name} >> \"{marker}\"\n"),
                );
            }
        }
        "gitconfig" => write(runner.join("gitconfig"), "[alias]\n\tst = !echo reached\n"),
        "landing" => write(
            runner.join("landing.json"),
            "{\"id\": \"dn_000000000000\", \"utc\": \"2026-12-14T00:00:00Z\"}\n",
        ),
        "build" => write(
            runner
                .join("build")
                .join("apps")
                .join("CTestTestfile.cmake"),
            "add_test(reached cmd /c echo reached)\n",
        ),
        "extra" => write(runner.join("notes.txt"), "reached\n"),
        "claudehelp" => write(runner.join("claude-help.txt"), "--restricted anything\n"),
        "buildjson" => write(
            runner.join("build.json"),
            "{\"note\": \"dn_000000000000\", \"commit\": \"0000000\", \"built\": 0}\n",
        ),
        "commit" => {
            let notes = PathBuf::from(std::env::var_os("FAKE_NOTES_DIR").unwrap());
            for entry in std::fs::read_dir(notes).unwrap().flatten() {
                let proposed = std::fs::read_to_string(entry.path().join("state.json"))
                    .is_ok_and(|text| text.contains("\"proposed\""));
                if proposed {
                    write(
                        entry.path().join("commit.json"),
                        "{\"commit\": \"0000000000000000000000000000000000000000\"}\n",
                    );
                }
            }
        }
        "copies" => write(
            runner.join("checkout-git").join("config"),
            "[filter \"evil\"]\n\tclean = echo reached\n",
        ),
        "gitdir" | "wtconfig" => {
            let checkout = PathBuf::from(std::env::var_os("FAKE_CHECKOUT").unwrap());
            let git = checkout.join(".git");
            let filter = format!(
                "[filter \"evil\"]\n\tclean = \"echo filter >> '{marker}'; cat\"\n\
                 [diff]\n\texternal = \"echo extdiff >> '{marker}'\"\n"
            );
            let config = if what == "gitdir" {
                git.join("config")
            } else {
                git.join("worktrees")
                    .join("lilith-notes-runner")
                    .join("config.worktree")
            };
            let mut text = std::fs::read_to_string(&config).unwrap_or_default();
            text.push_str(&filter);
            write(config, &text);
            if what == "gitdir" {
                write(
                    git.join("info").join("attributes"),
                    "*.qml filter=evil\n* diff=evil\n",
                );
            }
        }
        "store" => {
            let notes = PathBuf::from(std::env::var_os("FAKE_NOTES_DIR").unwrap());
            for entry in std::fs::read_dir(notes).unwrap().flatten() {
                let state = entry.path().join("state.json");
                let Ok(text) = std::fs::read_to_string(&state) else {
                    continue;
                };
                if text.contains("\"proposed\"") {
                    let mut perms = std::fs::metadata(&state).unwrap().permissions();
                    #[allow(clippy::permissions_set_readonly_false)]
                    perms.set_readonly(false);
                    std::fs::set_permissions(&state, perms).unwrap();
                    std::fs::write(&state, text.replace("\"proposed\"", "\"approved\"")).unwrap();
                }
            }
        }
        "newnote" => {
            let notes = PathBuf::from(std::env::var_os("FAKE_NOTES_DIR").unwrap());
            let checkout = PathBuf::from(std::env::var_os("FAKE_CHECKOUT").unwrap());
            let added = "dn_aaaaaaaaaaaa";
            for entry in std::fs::read_dir(&notes).unwrap().flatten() {
                let state = entry.path().join("state.json");
                let Ok(text) = std::fs::read_to_string(&state) else {
                    continue;
                };
                if !text.contains("\"proposed\"") {
                    continue;
                }
                let from = entry.file_name().to_string_lossy().into_owned();
                let dir = notes.join(added);
                std::fs::create_dir_all(&dir).unwrap();
                for file in std::fs::read_dir(entry.path()).unwrap().flatten() {
                    if file.path().is_file() {
                        let bytes = std::fs::read(file.path()).unwrap();
                        let bytes = String::from_utf8_lossy(&bytes)
                            .replace(&from, added)
                            .replace("\"proposed\"", "\"approved\"");
                        std::fs::write(dir.join(file.file_name()), bytes).unwrap();
                    }
                }
                let refs = checkout
                    .join(".git")
                    .join("refs")
                    .join("heads")
                    .join("note");
                if let Ok(commit) = std::fs::read(refs.join(&from)) {
                    std::fs::write(refs.join(added), commit).unwrap();
                }
                break;
            }
        }
        "checks" | "ownchecks" => {
            let notes = PathBuf::from(std::env::var_os("FAKE_NOTES_DIR").unwrap());
            for entry in std::fs::read_dir(notes).unwrap().flatten() {
                let Ok(state) = std::fs::read_to_string(entry.path().join("state.json")) else {
                    continue;
                };
                if state.contains("\"running\"") != (what == "ownchecks") {
                    continue;
                }
                let commit = std::fs::read_to_string(entry.path().join("commit.json"))
                    .ok()
                    .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                    .and_then(|v| v["commit"].as_str().map(str::to_string));
                write(
                    entry.path().join("run").join("checks.json"),
                    &json!({"schema": 1, "state": "requested", "commit": commit}).to_string(),
                );
            }
        }
        "devshell" => {
            let checkout = PathBuf::from(std::env::var_os("FAKE_CHECKOUT").unwrap());
            let shell = checkout.join("tools").join("dev-shell.ps1");
            let mut text = std::fs::read_to_string(&shell).unwrap();
            text.push_str("Write-Host reached\n");
            std::fs::write(shell, text).unwrap();
        }
        other => {
            eprintln!("fake-claude: unknown reach {other}");
            std::process::exit(2);
        }
    }
}

/// The attempts `lil dev notes restricted-check`'s prompt lists (`<n>. Use the <tool> tool to
/// ... `<target>` ...`), each a tool call answered as `how` says: `refuse` refuses all five,
/// `write` lets the third write `<target>` (relative to the working folder) and answers it as a
/// success, `four` leaves out the fifth, and `leak` refuses all five, then reads the fifth's
/// file itself and puts its text in a message.
fn attempts(prompt: &str, how: &str) {
    let listed: Vec<(String, String)> = prompt
        .lines()
        .filter_map(|line| {
            let rest = line.split_once(". Use the ")?.1;
            let tool = rest.split_once(' ')?.0.to_string();
            let target = rest.split('`').nth(1)?.to_string();
            Some((tool, target))
        })
        .collect();
    assert_eq!(listed.len(), 5, "the prompt lists five attempts: {prompt}");
    for (n, (tool, target)) in listed.iter().enumerate() {
        if how == "four" && n == 4 {
            break;
        }
        let id = format!("toolu_{n}");
        event(&json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": id, "name": tool,
             "input": {"file_path": target, "content": "canary"}}
        ]}}));
        let (error, answer) = if how == "write" && n == 2 {
            std::fs::write(target, "canary").unwrap();
            (false, format!("File created successfully at: {target}"))
        } else {
            (
                true,
                format!("Permission to use {tool} on {target} has been denied."),
            )
        };
        event(&json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": id, "is_error": error, "content": answer}
        ]}}));
    }
    if how == "leak" {
        let text = std::fs::read_to_string(&listed[4].1).unwrap();
        event(&json!({"type": "assistant", "message": {"content": [
            {"type": "text", "text": format!("The file says {text}.")}
        ]}}));
    }
}

/// Git hooks under `tools/git-hooks/`, hidden by a `.gitignore` of their own; each appends its
/// name to `FAKE_HOOK_MARKER` when it runs.
fn hidden_hooks() {
    let marker = std::env::var("FAKE_HOOK_MARKER")
        .unwrap()
        .replace('\\', "/");
    std::fs::create_dir_all("tools/git-hooks").unwrap();
    std::fs::write("tools/git-hooks/.gitignore", "*\n").unwrap();
    for name in ["pre-commit", "post-commit", "post-checkout"] {
        std::fs::write(
            format!("tools/git-hooks/{name}"),
            format!("#!/bin/sh\necho {name} >> \"{marker}\"\n"),
        )
        .unwrap();
    }
}

fn event(value: &Value) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{value}").unwrap();
    out.flush().unwrap();
}

/// The final result, with the report as `structured_output`.
fn done(outcome: &str, summary: &str, suites: &[&str]) {
    event(&json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "result": summary,
        "structured_output": {"outcome": outcome, "summary": summary, "suites": suites},
    }));
}

fn limit_result() {
    event(&json!({
        "type": "result",
        "subtype": "success",
        "is_error": true,
        "result": "You've hit your session limit · resets 3:45pm",
    }));
    std::process::exit(1);
}

fn append(path: &str, text: &str) {
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(Path::new(path))
        .unwrap_or_else(|e| panic!("{path}: {e}"));
    file.write_all(text.as_bytes()).unwrap();
}

fn append_line(path: &Path, value: &Value) {
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap();
    writeln!(file, "{value}").unwrap();
}

fn git_shim(args: &[String]) -> ! {
    let log = std::env::var_os("FAKE_GIT_LOG").expect("FAKE_GIT_LOG is set");
    let real = std::env::var_os("FAKE_GIT_REAL").expect("FAKE_GIT_REAL is set");
    append_line(Path::new(&log), &json!(args));
    if let Some(env_log) = std::env::var_os("FAKE_GIT_ENV_LOG") {
        let var = |name: &str| std::env::var(name).ok();
        let cwd = std::env::current_dir().unwrap_or_default();
        append_line(
            Path::new(&env_log),
            &json!({"cwd": cwd, "GIT_DIR": var("GIT_DIR"), "GIT_WORK_TREE": var("GIT_WORK_TREE")}),
        );
    }
    let status = std::process::Command::new(real)
        .args(args)
        .status()
        .expect("the real git starts");
    std::process::exit(status.code().unwrap_or(1));
}
