//! The `claude` CLI as the runner uses it (QA-095; P4e-R12; spike 14, question 3): the pinned
//! arguments, the report schema, the check of the installed version's help, and the reading of
//! its `stream-json` events.

use std::ffi::{OsStr, OsString};
use std::io::Write as _;
use std::ops::ControlFlow;
use std::path::Path;
use std::time::Duration;

use lil_platform::process::Streamed;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::scrub::Scrubber;
use crate::{LIL_TEXT, NoteError, Result};

/// The JSON Schema of the report the model ends a run with (`--json-schema`):
/// - `outcome`: `changed`, `no_change`, `too_big` (it would exceed the small-run limits) or
///   `refused`;
/// - `summary`: what was done, or why not, in words;
/// - `suites`: the QML suites (`tst_<name>`) that cover the change.
pub const REPORT_SCHEMA_V1: &str = concat!(
    r#"{"type":"object","properties":{"#,
    r#""outcome":{"type":"string","enum":["changed","no_change","too_big","refused"]},"#,
    r#""summary":{"type":"string"},"#,
    r#""suites":{"type":"array","items":{"type":"string","pattern":"^tst_[a-z0-9_]+$"}}},"#,
    r#""required":["outcome","summary","suites"],"additionalProperties":false}"#
);

/// The exact arguments of every run, one argument each, as spike 14 confirmed them against
/// `claude` 2.1.325's help, with the `.git` denials of P4e-R12a added to `--disallowedTools`
/// (defence in depth: the runner's own checks hold without them). An `Edit(path)` rule covers
/// every file-editing tool, Write included; a `Write(path)` rule is ignored with a startup
/// warning, so there are none. Edits are approved only under `apps/`; reading, globbing and
/// grepping stay worktree-wide. `--restricted` (R3-H1; 2.1.325's help) confines the file tools
/// to the working directory, the worktree, and ignores user, project and local settings files.
/// The prompt goes on standard input. Lists are one comma-separated argument, because these
/// options take several values and could swallow the next one. None of them spends extra usage.
pub const CLAUDE_ARGS_V1: [&str; 21] = [
    "-p",
    "--output-format",
    "stream-json",
    "--verbose",
    "--json-schema",
    REPORT_SCHEMA_V1,
    "--permission-mode",
    "dontAsk",
    "--permission-prompts",
    "none",
    "--tools",
    "Read,Edit,Write,Glob,Grep",
    "--allowedTools",
    "Read,Glob,Grep,Edit(./apps/**)",
    "--disallowedTools",
    "Bash,PowerShell,WebFetch,WebSearch,Agent,Edit(./.github/**),Edit(./.claude/**),\
     Edit(./.git),Edit(./.git/**)",
    "--setting-sources",
    "project",
    "--strict-mcp-config",
    "--no-session-persistence",
    "--restricted",
];

/// The options of [`CLAUDE_ARGS_V1`] whose value is a choice the help lists.
const CHOICE_OPTIONS: [&str; 4] = [
    "--output-format",
    "--permission-mode",
    "--permission-prompts",
    "--setting-sources",
];

/// Variables taken out of the environment of everything the runner starts (`claude`, git and
/// the checks): git's repository variables (`lil_platform::process::GIT_REPO_VARS`); an API key
/// or token, another endpoint or another cloud's backend, any of which would bill the run
/// elsewhere than the plan; GitHub tokens, which nothing a run starts needs; and the variables
/// that let QML's XMLHttpRequest read and write files, which the QML checks never allow.
pub fn removed_vars() -> Vec<&'static str> {
    let mut vars = lil_platform::process::GIT_REPO_VARS.to_vec();
    vars.extend([
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_BASE_URL",
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "QML_XHR_ALLOW_FILE_READ",
        "QML_XHR_ALLOW_FILE_WRITE",
    ]);
    vars
}

/// Starts `claude` in `cwd` the one way the runner does: with [`CLAUDE_ARGS_V1`], `env` added,
/// [`removed_vars`] taken out and `prompt` on standard input, for at most `within`. Each event
/// goes to `log` as it arrives, scrubbed by `scrubber` and still one JSON object per line (a
/// line that isn't JSON becomes a `lil_text` one), and is read into the events returned. A
/// `rate_limit_event` showing extra usage in use stops the run at once. `lil dev notes work`
/// and `lil dev notes restricted-check` both start it here, so their arguments can't drift.
pub fn run_logged(
    claude: &Path,
    cwd: &Path,
    env: &[(OsString, OsString)],
    prompt: &str,
    within: Duration,
    scrubber: &Scrubber,
    log: &Path,
) -> Result<(RunEvents, Streamed)> {
    let mut file = {
        use std::os::windows::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(crate::runner::SHARE_ALL)
            .open(log)
            .map_err(|e| NoteError::Io(log.to_path_buf(), e))?
    };
    let mut events = RunEvents::default();
    let mut on_line = |line: &str| {
        if line.trim().is_empty() {
            return ControlFlow::Continue(());
        }
        events.take(line);
        // The log keeps the events scrubbed, still one JSON object per line.
        let mut value = serde_json::from_str::<Value>(line)
            .unwrap_or_else(|_| json!({"type": LIL_TEXT, "text": line}));
        scrubber.value(&mut value);
        let mut bytes = value.to_string().into_bytes();
        bytes.push(b'\n');
        // The log is for the Point and note panel's progress: a failed write never stops
        // the run.
        if file.write_all(&bytes).is_ok() {
            let _ = lil_platform::fs::flush(&file);
        }
        // Extra usage in use: the run stops now, before it spends any more.
        if events.overage.is_some() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let args: Vec<&OsStr> = CLAUDE_ARGS_V1.iter().map(OsStr::new).collect();
    let streamed = lil_platform::process::run_hidden_streaming(
        claude,
        &args,
        cwd,
        env,
        &removed_vars(),
        prompt.as_bytes(),
        within,
        &mut on_line,
    )
    .map_err(|e| NoteError::Run(format!("claude didn't start: {e}")))?;
    Ok((events, streamed))
}

/// How long `claude --version` and `claude --help` may take.
const CHECK_LIMIT: Duration = Duration::from_secs(60);

/// What the installed `claude --help` must name: every option of [`CLAUDE_ARGS_V1`] and every
/// choice value it passes.
pub fn required_in_help() -> Vec<&'static str> {
    let mut words = Vec::new();
    for (i, arg) in CLAUDE_ARGS_V1.iter().enumerate() {
        if arg.starts_with('-') {
            words.push(*arg);
            if CHOICE_OPTIONS.contains(arg) {
                words.push(CLAUDE_ARGS_V1[i + 1]);
            }
        }
    }
    words
}

/// Checks that `claude` can run a note: `--version` names Claude Code, and `--help` names every
/// option and choice of [`CLAUDE_ARGS_V1`]. Its version on success; otherwise
/// [`NoteError::ClaudeUnsupported`] (`notes.claude_unsupported`), naming what is missing.
pub fn check_supported(claude: &Path, env: &[(OsString, OsString)]) -> Result<String> {
    supported(claude, env).map(|(version, _)| version)
}

/// [`check_supported`], giving `claude --help`'s text when it passes.
pub fn supported_help(claude: &Path, env: &[(OsString, OsString)]) -> Result<String> {
    supported(claude, env).map(|(_, help)| help)
}

/// The paragraph of a `claude --help` that describes `--restricted`: its option line and the
/// more deeply indented lines that go on with it, each without trailing spaces, up to a blank
/// line or one indented no deeper than the option line. A wrapped line may itself start with an
/// option's name (`--strict-mcp-config to skip …`). `None` when the help names no such option.
pub fn restricted_paragraph(help: &str) -> Option<String> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let mut lines = help.lines();
    let first = lines
        .by_ref()
        .find(|line| line.trim_start().starts_with('-') && has_word(line, "--restricted"))?;
    let mut paragraph = vec![first.trim_end()];
    for line in lines {
        let body = line.trim_start();
        if body.is_empty() || indent(line) <= indent(first) {
            break;
        }
        paragraph.push(line.trim_end());
    }
    Some(paragraph.join("\n"))
}

/// The version and the help, once both pass.
fn supported(claude: &Path, env: &[(OsString, OsString)]) -> Result<(String, String)> {
    let version = run(claude, "--version", env)?;
    let version = version.trim();
    if !version.contains("(Claude Code)") {
        return Err(NoteError::ClaudeUnsupported(format!(
            "`claude --version` printed {version:?}, not a Claude Code version"
        )));
    }
    let help = run(claude, "--help", env)?;
    let missing: Vec<&str> = required_in_help()
        .into_iter()
        .filter(|word| !has_word(&help, word))
        .collect();
    if !missing.is_empty() {
        return Err(NoteError::ClaudeUnsupported(format!(
            "claude {version} doesn't list {} in its help; the runner needs every option of \
             CLAUDE_ARGS_V1",
            missing.join(", ")
        )));
    }
    Ok((version.to_string(), help))
}

fn run(claude: &Path, arg: &str, env: &[(OsString, OsString)]) -> Result<String> {
    let cwd = claude.parent().unwrap_or(Path::new("."));
    let out = lil_platform::process::run_hidden_without(
        claude,
        &[OsStr::new(arg)],
        cwd,
        env,
        &removed_vars(),
        CHECK_LIMIT,
    )
    .map_err(|e| NoteError::ClaudeUnsupported(format!("`claude {arg}` didn't start: {e}")))?;
    if out.code != Some(0) {
        return Err(NoteError::ClaudeUnsupported(format!(
            "`claude {arg}` failed ({}): {}",
            out.code.map_or_else(
                || "it ran too long".to_string(),
                |c| format!("exit code {c}")
            ),
            out.stderr.trim()
        )));
    }
    Ok(out.stdout)
}

/// Whether `word` is in `text` with no letter, digit or `-` either side of it.
fn has_word(text: &str, word: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '-';
    text.match_indices(word).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(part)
            && !text[at + word.len()..].chars().next().is_some_and(part)
    })
}

/// The `rate_limit_info` field that is `true` while a run is spending extra usage (paid
/// overage) past the plan.
// unverified: confirm on the first real run
pub const OVERAGE_IN_USE: &str = "isUsingOverage";

/// The `rate_limit_info` field that says whether extra usage is allowed; any value but
/// `"rejected"` (or none) means the run may be spending it.
// unverified: confirm on the first real run
pub const OVERAGE_STATUS: &str = "overageStatus";

/// The model's report, `structured_output` of the result (see [`REPORT_SCHEMA_V1`]).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ModelReport {
    pub outcome: String,
    pub summary: String,
    pub suites: Vec<String>,
}

/// What a run's `stream-json` events said, read line by line.
#[derive(Debug, Clone, Default)]
pub struct RunEvents {
    /// A `rate_limit_event` with `status` `rejected`: the plan limit.
    pub limit_rejected: bool,
    /// Its `resetsAt`, Unix seconds.
    pub resets_at: Option<u64>,
    /// The result's text.
    pub result: Option<String>,
    /// The result's `stop_reason` was `refusal`.
    pub refusal: bool,
    /// The result's `structured_output`.
    pub report: Option<Value>,
    /// The first `rate_limit_event` that showed extra usage in use ([`OVERAGE_IN_USE`] `true`,
    /// or an [`OVERAGE_STATUS`] other than `"rejected"`): the runner never spends it, so the
    /// run stops at once.
    pub overage: Option<Value>,
}

impl RunEvents {
    /// Reads one line of output; a line that isn't a JSON object is passed over. The resets time
    /// is read from a rejected event.
    pub fn take(&mut self, line: &str) {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            return;
        };
        match event["type"].as_str() {
            Some("rate_limit_event") => {
                let info = &event["rate_limit_info"];
                let status = info.get(OVERAGE_STATUS).filter(|v| !v.is_null());
                let overage = info[OVERAGE_IN_USE] == true
                    || status.is_some_and(|status| status != "rejected");
                if overage && self.overage.is_none() {
                    self.overage = Some(event.clone());
                }
                if info["status"] == "rejected" {
                    self.limit_rejected = true;
                    self.resets_at = [&info["resetsAt"], &event["resetsAt"]]
                        .into_iter()
                        .find_map(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)));
                }
            }
            Some("result") => {
                self.result = event["result"].as_str().map(str::to_string);
                self.refusal = event["stop_reason"] == "refusal";
                self.report = event
                    .get("structured_output")
                    .filter(|v| v.is_object())
                    .cloned();
            }
            _ => {}
        }
    }

    /// Whether the run stopped at the plan limit: a rejected `rate_limit_event`, or a result
    /// whose text starts "You've hit your".
    pub fn plan_limit(&self) -> bool {
        self.limit_rejected
            || self.result.as_deref().is_some_and(|text| {
                text.starts_with("You've hit your") || text.starts_with("You\u{2019}ve hit your")
            })
    }

    /// The model's report, when it gave one of the right shape.
    pub fn model_report(&self) -> Option<ModelReport> {
        serde_json::from_value(self.report.clone()?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: QA-095
    fn the_help_check_needs_every_option_and_choice() {
        let words = required_in_help();
        for word in [
            "-p",
            "--output-format",
            "stream-json",
            "--json-schema",
            "dontAsk",
            "none",
            "project",
            "--strict-mcp-config",
            "--no-session-persistence",
            "--restricted",
        ] {
            assert!(words.contains(&word), "{word}");
        }
        // The schema and the tool lists are values, not words of the help.
        assert!(!words.contains(&REPORT_SCHEMA_V1));
        assert!(has_word("  -p, --print", "-p"));
        assert!(!has_word("--no-p", "-p"));
        assert!(!has_word("nonexistent", "none"));
        assert!(has_word("(choices: \"host\", \"none\")", "none"));
        assert!(!has_word("--toolsets", "--tools"));
        // The schema is JSON.
        let schema: Value = serde_json::from_str(REPORT_SCHEMA_V1).unwrap();
        assert_eq!(schema["required"][2], "suites");
    }

    #[test] // spec: QA-095
    fn credentials_and_other_backends_are_removed() {
        let removed = removed_vars();
        for var in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
            "GH_TOKEN",
            "GITHUB_TOKEN",
            "GIT_DIR",
            // XMLHttpRequest's file access, which the QML checks' untrusted mode turns off.
            "QML_XHR_ALLOW_FILE_READ",
            "QML_XHR_ALLOW_FILE_WRITE",
        ] {
            assert!(removed.contains(&var), "{var}");
        }
    }

    #[test] // spec: QA-095
    fn the_model_may_not_edit_github_claude_or_git() {
        let at = CLAUDE_ARGS_V1
            .iter()
            .position(|a| *a == "--disallowedTools")
            .unwrap();
        let denied: Vec<&str> = CLAUDE_ARGS_V1[at + 1].split(',').collect();
        // P4e-R12a: .git as well as .github and .claude. Edit rules cover the Write tool too.
        for rule in [
            "Bash",
            "PowerShell",
            "WebFetch",
            "WebSearch",
            "Agent",
            "Edit(./.github/**)",
            "Edit(./.claude/**)",
            "Edit(./.git)",
            "Edit(./.git/**)",
        ] {
            assert!(denied.contains(&rule), "{rule}");
        }
        // Write(path) rules are ignored with a warning: none is passed.
        assert!(
            denied.iter().all(|rule| !rule.starts_with("Write(")),
            "{denied:?}"
        );
    }

    #[test] // spec: QA-095
    fn the_file_tools_stay_in_the_worktree_and_edit_only_apps() {
        // R3-H1: --restricted confines the file tools to the working directory, and edits are
        // approved only under apps/ (an Edit rule covers Write); reading stays worktree-wide.
        assert!(CLAUDE_ARGS_V1.contains(&"--restricted"));
        let at = CLAUDE_ARGS_V1
            .iter()
            .position(|a| *a == "--allowedTools")
            .unwrap();
        assert_eq!(CLAUDE_ARGS_V1[at + 1], "Read,Glob,Grep,Edit(./apps/**)");
        assert!(!CLAUDE_ARGS_V1.contains(&"--settings"));
        assert!(!CLAUDE_ARGS_V1.contains(&"--add-dir"));
    }

    #[test] // spec: QA-095
    fn the_plan_limit_is_the_event_or_the_text() {
        let mut events = RunEvents::default();
        events
            .take(r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning"}}"#);
        // Extra usage refused, or not in use, is not overage.
        events.take(r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","isUsingOverage":false,"overageStatus":"rejected"}}"#);
        events.take(r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","overageStatus":null}}"#);
        assert!(events.overage.is_none());
        events.take(r#"{"type":"system","subtype":"api_retry","error":"rate_limit"}"#);
        assert!(!events.plan_limit());
        events.take(
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1800003600}}"#,
        );
        assert!(events.plan_limit());
        assert_eq!(events.resets_at, Some(1_800_003_600));

        let mut text = RunEvents::default();
        text.take(r#"{"type":"result","is_error":true,"result":"You've hit your weekly limit · resets Mon 12:00am"}"#);
        assert!(text.plan_limit());
        assert_eq!(text.resets_at, None);

        // Extra usage in use: the event is kept, to stop the run and quote it.
        for line in [
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","isUsingOverage":true}}"#,
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","overageStatus":"allowed"}}"#,
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","overageStatus":"allowed_warning","resetsAt":1800003600}}"#,
        ] {
            let mut paid = RunEvents::default();
            paid.take(line);
            assert_eq!(
                paid.overage,
                Some(serde_json::from_str::<Value>(line).unwrap()),
                "{line}"
            );
        }
        text.take("not json");
        let mut done = RunEvents::default();
        done.take(r#"{"type":"result","result":"Done.","structured_output":{"outcome":"changed","summary":"s","suites":["tst_a"]}}"#);
        assert!(!done.plan_limit());
        assert_eq!(done.model_report().unwrap().suites, ["tst_a"]);
    }
}
