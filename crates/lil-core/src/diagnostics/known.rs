//! Known issues (QA-119, PDF-R14; Appendix M "Known issues"): the shipped list
//! `crates/lil-protocol/src/known_issues.toml`, read once, and the issue a finding matches,
//! which `diagnostics.finding` shows with its fix and state.
//!
//! - **An entry** is `id` (`KI-<n>`, never reused), `title`, `matches`, `fix`, `state`
//!   ([`IssueState`]) and, for a resolved one only, `resolved_in` (the suite version that fixed
//!   it). [`KnownIssues::parse`] refuses a file that breaks any of these rules, so the shipped
//!   list can't load broken; the file's own header says how to write an entry.
//! - **Ids are never reused.** The file keeps the highest id ever given in `last` and the ids of
//!   the entries taken out in `retired`: the entries' and the retired ids together must be
//!   `KI-1` to `KI-<last>`, each once. An entry deleted without retiring its id (the highest
//!   one included) leaves a gap, an id above `last` is refused, and a new entry that takes a
//!   retired or used id is a repeat: all are refused.
//! - **Matching.** An issue matches a finding when the finding's code is one of its `codes` and,
//!   when it has `environment` conditions, every condition holds on the environment record of
//!   one of the finding's occurrences. A condition names a field of the record (Appendix M "The
//!   environment record and runs") by its dotted path, one of [`FIELDS`], and one test:
//!   `equals` (the field's text, a number's as it is written), `below` or `at_least` (a
//!   version). The record is matched as a [`Value`] in Appendix M's shape. A field the record
//!   doesn't have, a field that is neither text nor a number, or a version that can't be read
//!   never matches; without any record, an issue with conditions matches nothing. Never on
//!   missing data: a fix shown for the wrong problem is worse than none. A codes-only issue
//!   matches on the code alone. The first matching entry in the file's order is the one shown.
//! - **Which records** ([`KnownIssues::find`]): those of all the finding's occurrences, not
//!   only the ones `diagnostics.finding` shows, each distinct record once, newest first. They
//!   are read only when an issue that names the finding's code has conditions, one at a time,
//!   and reading stops at the first record that matches.
//! - **Versions** ([`version`]) are compared part by part as numbers, a missing part counting as
//!   0 (`13` equals `13.0`). The text is cut at the first `+`, `-` or white space, then its
//!   dot-separated parts are read in order: a part of digits is a number; a part that starts
//!   with a letter ends the version there; a part that starts with digits and goes on with
//!   other characters counts by its digits when it is the last part, and otherwise makes the
//!   text no version. So `2.47.1.windows.1` is `2.47.1`, `2.11.0+cu130` is `2.11.0`,
//!   `12.10rc1` is `12.10`, and `12.10rc1.2` and `cu130` (no numeric first part) are no
//!   version: they match no `below` or `at_least`.
//! - **The environment record** is plan DF Task 19's; until it lands, [`env_record`] is the one
//!   seam that finds it for an occurrence, and it returns `None`.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::sync::LazyLock;

use lil_protocol::codes;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Diagnostics, Finding, lock};

/// The shipped list, compiled in.
const TEXT: &str = include_str!("../../../lil-protocol/src/known_issues.toml");

/// The environment record's fields a condition may name (Appendix M): its plain values. The
/// lists (`apps`, `comfyui.nodes`, `models`) and the settings' hashes are not among them, and
/// none of these holds a user path.
pub const FIELDS: &[&str] = &[
    "suite.version",
    "suite.commit",
    "windows_build",
    "driver",
    "comfyui.version",
    "torch.version",
    "torch.cuda",
    "git",
    "git_lfs",
];

/// A known issue's state (QA-119).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueState {
    /// It can happen, with no workaround yet.
    Confirmed,
    /// A workaround exists: its fix.
    Mitigated,
    /// Fixed in the suite version `resolved_in`.
    Resolved,
}

/// One known issue, as `diagnostics.finding` shows it (its `matches` is not shown).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KnownIssue {
    /// `KI-<n>`.
    pub id: String,
    /// The problem in plain words.
    pub title: String,
    #[serde(skip_serializing)]
    #[schemars(skip)]
    pub matches: Matches,
    /// What to do.
    pub fix: String,
    pub state: IssueState,
    /// The suite version that fixed it, for a resolved one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_in: Option<String>,
}

/// What a known issue matches (module docs).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Matches {
    /// The finding's code is one of these.
    pub codes: Vec<String>,
    /// Every one holds on one occurrence's environment record.
    #[serde(default)]
    pub environment: Vec<Condition>,
}

/// A condition on one field of the environment record (module docs).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawCondition")]
pub struct Condition {
    /// A dotted path, one of [`FIELDS`].
    pub field: String,
    pub test: Test,
}

/// A condition's test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Test {
    /// The field's text is this.
    Equals(String),
    /// The field's version is below this one.
    Below(Vec<u64>),
    /// The field's version is this one or later.
    AtLeast(Vec<u64>),
}

/// A condition as the file writes it: `field` and exactly one of the three tests.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCondition {
    field: String,
    #[serde(default)]
    equals: Option<String>,
    #[serde(default)]
    below: Option<String>,
    #[serde(default)]
    at_least: Option<String>,
}

impl TryFrom<RawCondition> for Condition {
    type Error = String;

    fn try_from(raw: RawCondition) -> Result<Condition, String> {
        let field = raw.field;
        if !FIELDS.contains(&field.as_str()) {
            return Err(format!(
                "{field:?} is not a field of the environment record a condition may name ({})",
                FIELDS.join(", ")
            ));
        }
        let as_version =
            |v: String| version(&v).ok_or_else(|| format!("{field}: {v:?} is not a version"));
        let test = match (raw.equals, raw.below, raw.at_least) {
            (Some(v), None, None) => {
                if v.contains(['/', '\\']) {
                    return Err(format!(
                        "{field}: {v:?} looks like a path; a match holds none"
                    ));
                }
                Test::Equals(v)
            }
            (None, Some(v), None) => Test::Below(as_version(v)?),
            (None, None, Some(v)) => Test::AtLeast(as_version(v)?),
            _ => {
                return Err(format!(
                    "{field}: a condition has exactly one of equals, below and at_least"
                ));
            }
        };
        Ok(Condition { field, test })
    }
}

impl Condition {
    /// Whether it holds on `record` (module docs): never on a field the record doesn't have.
    pub fn holds(&self, record: &Value) -> bool {
        let Some(found) = self.field.split('.').try_fold(record, |v, key| v.get(key)) else {
            return false;
        };
        let text = match found {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => return false,
        };
        match &self.test {
            Test::Equals(want) => text == *want,
            Test::Below(than) => version(&text).is_some_and(|v| compare(&v, than).is_lt()),
            Test::AtLeast(than) => version(&text).is_some_and(|v| compare(&v, than).is_ge()),
        }
    }
}

/// The numeric parts of a version (module docs): `None` when it has none to read.
pub fn version(text: &str) -> Option<Vec<u64>> {
    let head = text
        .trim()
        .split(|c: char| c == '+' || c == '-' || c.is_whitespace())
        .next()
        .unwrap_or_default();
    let all: Vec<&str> = head.split('.').collect();
    let mut parts = Vec::new();
    for (i, part) in all.iter().enumerate() {
        let digits: &str = &part[..part.bytes().take_while(u8::is_ascii_digit).count()];
        if digits.is_empty() {
            break;
        }
        if digits.len() < part.len() && i + 1 < all.len() {
            return None;
        }
        parts.push(digits.parse().ok()?);
        if digits.len() < part.len() {
            break;
        }
    }
    (!parts.is_empty()).then_some(parts)
}

/// Two versions compared part by part, a missing part counting as 0.
pub fn compare(a: &[u64], b: &[u64]) -> Ordering {
    let len = a.len().max(b.len());
    let part = |v: &[u64], i: usize| v.get(i).copied().unwrap_or(0);
    (0..len)
        .map(|i| part(a, i).cmp(&part(b, i)))
        .find(|o| o.is_ne())
        .unwrap_or(Ordering::Equal)
}

impl KnownIssue {
    /// Whether it matches a finding of `code` whose occurrences' environment records are
    /// `records` (module docs).
    pub fn matches(&self, code: &str, records: &[Value]) -> bool {
        self.names(code)
            && (self.matches.environment.is_empty() || records.iter().any(|r| self.holds_on(r)))
    }

    /// Whether `code` is one of its codes.
    fn names(&self, code: &str) -> bool {
        self.matches.codes.iter().any(|c| c == code)
    }

    /// Whether every one of its conditions holds on `record`.
    fn holds_on(&self, record: &Value) -> bool {
        self.matches.environment.iter().all(|c| c.holds(record))
    }
}

/// A known-issues file: its entries and the ids it retired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownIssues {
    /// `n` of the highest id ever given, `KI-<n>`.
    pub last: u64,
    pub issues: Vec<KnownIssue>,
    /// The ids of the entries taken out: never given again.
    pub retired: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    last: u64,
    retired: Vec<String>,
    #[serde(default)]
    issue: Vec<KnownIssue>,
}

/// `n` of `KI-<n>`: 1 or more, written without a leading zero.
fn ki_number(id: &str) -> Option<u64> {
    let n = id.strip_prefix("KI-")?;
    let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && !n.starts_with('0');
    digits.then(|| n.parse().ok()).flatten()
}

impl KnownIssues {
    /// A known-issues file's text, checked (module docs).
    ///
    /// # Errors
    /// Text that isn't TOML of the file's shape; an id that isn't `KI-<n>`, used twice (by
    /// entries or retired), above `last`, or an id up to `last` neither an entry nor retired;
    /// an empty title or fix; no codes, or a code that
    /// isn't one; a condition on another field, without exactly one test, with a `below` or
    /// `at_least` that isn't a version or an `equals` that looks like a path; a resolved entry
    /// without `resolved_in`, or `resolved_in` on another, or one that isn't a version.
    pub fn parse(text: &str) -> Result<KnownIssues, String> {
        let file: File = toml::from_str(text).map_err(|e| e.to_string())?;
        for issue in &file.issue {
            issue.check().map_err(|e| format!("{}: {e}", issue.id))?;
        }
        let ids = file.issue.iter().map(|i| &i.id).chain(&file.retired);
        let mut seen = BTreeSet::new();
        for id in ids {
            let n = ki_number(id).ok_or_else(|| format!("{id:?} is not KI-<n>"))?;
            if n > file.last {
                return Err(format!(
                    "{id} is above last (KI-{}); a new id raises last",
                    file.last
                ));
            }
            if !seen.insert(n) {
                return Err(format!("{id} is used twice; an id is never reused"));
            }
        }
        if let Some(gap) = (1..=file.last).find(|n| !seen.contains(n)) {
            return Err(format!(
                "KI-{gap} is missing: an entry taken out moves its id to retired"
            ));
        }
        Ok(KnownIssues {
            last: file.last,
            issues: file.issue,
            retired: file.retired,
        })
    }

    /// The first issue that matches a finding of `code` whose occurrences' environment records
    /// are `records` (module docs).
    pub fn matching(&self, code: &str, records: &[Value]) -> Option<&KnownIssue> {
        self.find(code, || records.iter().collect(), |r| Some((*r).clone()))
    }

    /// The first issue that matches a finding of `code` (module docs). `hashes` gives the
    /// finding's distinct record hashes, newest first, and `record` each one's record; neither
    /// is called unless an issue that names `code` has conditions, and the records are read one
    /// at a time, only until one matches.
    pub fn find<H>(
        &self,
        code: &str,
        hashes: impl FnOnce() -> Vec<H>,
        record: impl Fn(&H) -> Option<Value>,
    ) -> Option<&KnownIssue> {
        let mut hashes = Some(hashes);
        let mut unread: Option<std::vec::IntoIter<H>> = None;
        let mut read: Vec<Value> = Vec::new();
        for issue in self.issues.iter().filter(|i| i.names(code)) {
            if issue.matches.environment.is_empty() || read.iter().any(|r| issue.holds_on(r)) {
                return Some(issue);
            }
            let rest = unread
                .get_or_insert_with(|| hashes.take().map(|h| h()).unwrap_or_default().into_iter());
            for hash in rest.by_ref() {
                let Some(r) = record(&hash) else { continue };
                let hit = issue.holds_on(&r);
                read.push(r);
                if hit {
                    return Some(issue);
                }
            }
        }
        None
    }
}

impl KnownIssue {
    /// The entry's own rules (module docs).
    fn check(&self) -> Result<(), String> {
        if self.title.trim().is_empty() || self.fix.trim().is_empty() {
            return Err("a title and a fix are required".to_string());
        }
        if self.matches.codes.is_empty() {
            return Err("matches names no code".to_string());
        }
        if let Some(code) = self
            .matches
            .codes
            .iter()
            .find(|c| !codes::ALL.iter().any(|s| s.code == c.as_str()))
        {
            return Err(format!("{code:?} is not an error code"));
        }
        match (self.state, &self.resolved_in) {
            (IssueState::Resolved, None) => {
                Err("a resolved issue names the suite version that fixed it (resolved_in)".into())
            }
            (IssueState::Resolved, Some(v)) if version(v).is_none() => {
                Err(format!("resolved_in {v:?} is not a version"))
            }
            (IssueState::Confirmed | IssueState::Mitigated, Some(_)) => {
                Err("only a resolved issue has resolved_in".to_string())
            }
            _ => Ok(()),
        }
    }
}

static SHIPPED: LazyLock<KnownIssues> = LazyLock::new(|| {
    KnownIssues::parse(TEXT).unwrap_or_else(|e| panic!("known_issues.toml can't be read: {e}"))
});

/// The shipped list.
pub fn shipped() -> &'static KnownIssues {
    &SHIPPED
}

/// **The seam for plan DF Task 19** (the environment record and its store): the environment
/// record whose hash is `hash` (an occurrence's `env_record`), as a [`Value`] in Appendix M's
/// shape (`{suite: {version, commit}, apps, windows_build, driver, comfyui: {version, nodes},
/// torch: {version, cuda}, git, git_lfs, models, settings}`), or `None` when the store holds
/// none. Until Task 19 records them it returns `None`, so an issue with conditions matches
/// nothing yet. Task 19 reads the `env_records` table here (through `diagnostics.store`) and
/// changes nothing else; `torch.cuda` is matched as a version (`13.0`, as PyTorch writes its
/// CUDA version), so a record that keeps it as `cu130` matches no condition on it.
///
/// [`for_finding`] calls it with the distinct hashes of all the finding's occurrences, newest
/// first (one store query, [`super::Store::env_record_hashes`]), one at a time, and stops at
/// the first record that matches; neither the query nor this runs unless an issue that names
/// the finding's code has conditions.
pub(crate) fn env_record(_diagnostics: &Diagnostics, _hash: &str) -> Option<Value> {
    None
}

/// The shipped issue `finding` matches (`diagnostics.finding`; module docs). It waits for the
/// store's reader: on the runtime, call it with `spawn_blocking`.
pub fn for_finding(diagnostics: &Diagnostics, finding: &Finding) -> Option<&'static KnownIssue> {
    let hashes = || {
        // The key as `Diagnostics::finding` found it, read without waking the snoozes again.
        let key = lock(&diagnostics.findings)
            .get(&finding.id)
            .map(|(_, key)| key);
        key.map(|key| diagnostics.store.env_record_hashes(&key))
            .unwrap_or_default()
    };
    shipped().find(&finding.code, hashes, |hash: &String| {
        env_record(diagnostics, hash)
    })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use serde_json::json;

    use super::*;

    /// A file with `entries` after `retired = [<retired>]`, `last` the highest id they name.
    fn file(retired: &str, entries: &str) -> String {
        let named = format!("{retired}\n{entries}");
        let last = named
            .match_indices("KI-")
            .filter_map(|(at, _)| {
                let digits: String = named[at + 3..]
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                digits.parse::<u64>().ok()
            })
            .max()
            .unwrap_or(0);
        with_last(last, retired, entries)
    }

    /// A file with `last = <last>`, then `retired = [<retired>]`, then `entries`.
    fn with_last(last: u64, retired: &str, entries: &str) -> String {
        format!("last = {last}\nretired = [{retired}]\n{entries}")
    }

    fn entry(id: &str, state: &str, extra: &str, matches: &str) -> String {
        format!(
            "[[issue]]\nid = \"{id}\"\ntitle = \"A problem.\"\nfix = \"Do this.\"\n\
             state = \"{state}\"\n{extra}\n[issue.matches]\n{matches}\n"
        )
    }

    #[test]
    fn the_shipped_list_parses() {
        let list = KnownIssues::parse(TEXT).expect("known_issues.toml");
        assert!(!list.issues.is_empty());
        assert_eq!(shipped(), &list);
    }

    #[test]
    fn known_issue_matches_by_code_and_environment() {
        let text = file(
            "",
            &[
                entry(
                    "KI-1",
                    "mitigated",
                    "",
                    "codes = [\"check.torch_build\"]\n\
                     environment = [{ field = \"torch.cuda\", below = \"13\" }]",
                ),
                entry(
                    "KI-2",
                    "confirmed",
                    "",
                    "codes = [\"check.git_floor\"]\n\
                     environment = [{ field = \"git\", at_least = \"2.47\" },\n\
                     { field = \"driver\", equals = \"581.57\" }]",
                ),
                entry(
                    "KI-3",
                    "confirmed",
                    "",
                    "codes = [\"comfyui.out_of_memory\", \"comfyui.unreachable\"]",
                ),
            ]
            .concat(),
        );
        let list = KnownIssues::parse(&text).expect("the fixture");
        let id = |code: &str, records: &[Value]| list.matching(code, records).map(|i| &i.id[..]);
        let torch = |cuda: Value| json!({"torch": {"version": "2.11.0+cu128", "cuda": cuda}});

        // below: 12.8 is below 13; 13.0 and 13 are not.
        assert_eq!(
            id("check.torch_build", &[torch(json!("12.8"))]),
            Some("KI-1")
        );
        assert_eq!(id("check.torch_build", &[torch(json!("13.0"))]), None);
        assert_eq!(id("check.torch_build", &[torch(json!(13))]), None);
        assert_eq!(id("check.torch_build", &[torch(json!(12.8))]), Some("KI-1"));
        // A code it doesn't name never matches, whatever the record.
        assert_eq!(id("check.git_floor", &[torch(json!("12.8"))]), None);

        // at_least and equals together, with Git for Windows' own version text.
        let git = |git: &str, driver: &str| json!({"git": git, "driver": driver});
        assert_eq!(
            id("check.git_floor", &[git("2.47.1.windows.1", "581.57")]),
            Some("KI-2")
        );
        assert_eq!(
            id("check.git_floor", &[git("2.47.0", "581.57")]),
            Some("KI-2")
        );
        assert_eq!(
            id("check.git_floor", &[git("2.46.9.windows.2", "581.57")]),
            None
        );
        assert_eq!(
            id("check.git_floor", &[git("2.47.1.windows.1", "581.42")]),
            None
        );
        // Every condition holds on one record: two records each holding one don't match.
        assert_eq!(
            id(
                "check.git_floor",
                &[git("2.40.0", "581.57"), git("2.50.0", "581.42")]
            ),
            None
        );
        assert_eq!(
            id(
                "check.git_floor",
                &[git("2.40.0", "581.57"), git("2.50.0", "581.57")]
            ),
            Some("KI-2")
        );

        // A missing field, a field of another type or a version that can't be read never
        // matches, and with no record an issue with conditions matches nothing.
        assert_eq!(
            id(
                "check.torch_build",
                &[json!({"torch": {"version": "2.11.0"}})]
            ),
            None
        );
        assert_eq!(
            id("check.torch_build", &[json!({"driver": "581.57"})]),
            None
        );
        assert_eq!(id("check.torch_build", &[torch(Value::Null)]), None);
        assert_eq!(id("check.torch_build", &[torch(json!("cu128"))]), None);
        assert_eq!(id("check.torch_build", &[torch(json!("13.1rc1"))]), None);
        assert_eq!(
            id("check.torch_build", &[torch(json!("12.10rc1"))]),
            Some("KI-1")
        );
        assert_eq!(id("check.torch_build", &[torch(json!("12.1x.3"))]), None);
        assert_eq!(id("check.torch_build", &[json!({"torch": "12.8"})]), None);
        assert_eq!(id("check.torch_build", &[]), None);
        assert_eq!(id("check.git_floor", &[json!({"driver": "581.57"})]), None);

        // A codes-only issue matches on its code, with or without a record.
        assert_eq!(id("comfyui.unreachable", &[]), Some("KI-3"));
        assert_eq!(
            id("comfyui.out_of_memory", &[torch(json!("12.8"))]),
            Some("KI-3")
        );
    }

    #[test]
    fn records_are_read_only_when_needed_newest_first_until_one_matches() {
        let conditioned = "codes = [\"check.torch_build\"]\n\
                           environment = [{ field = \"torch.cuda\", below = \"13\" }]";
        let text = file(
            "",
            &[
                entry("KI-1", "mitigated", "", conditioned),
                entry("KI-2", "confirmed", "", "codes = [\"comfyui.unreachable\"]"),
            ]
            .concat(),
        );
        let list = KnownIssues::parse(&text).expect("the fixture");
        let records = |h: &&str| match *h {
            "new" | "newer" => Some(json!({"torch": {"cuda": "13.0"}})),
            "old" => Some(json!({"torch": {"cuda": "12.8"}})),
            "older" => Some(json!({"torch": {"cuda": "12.4"}})),
            _ => None,
        };
        let queried = Cell::new(0);
        let looked: RefCell<Vec<String>> = RefCell::new(Vec::new());
        let find = |code: &str, hashes: Vec<&'static str>| {
            queried.set(0);
            looked.borrow_mut().clear();
            list.find(
                code,
                || {
                    queried.set(queried.get() + 1);
                    hashes
                },
                |h: &&str| {
                    looked.borrow_mut().push((*h).to_string());
                    records(h)
                },
            )
            .map(|i| i.id.clone())
        };

        // Newest first, stopping at the first record that matches: "older" is never read.
        let found = find("check.torch_build", vec!["newer", "gone", "old", "older"]);
        assert_eq!(found.as_deref(), Some("KI-1"));
        assert_eq!(
            (queried.get(), looked.borrow().clone()),
            (1, vec!["newer".into(), "gone".into(), "old".into()])
        );
        // No record matches: every one is read once, and nothing matches.
        assert_eq!(find("check.torch_build", vec!["new", "newer"]), None);
        assert_eq!(looked.borrow().len(), 2);
        // The seam as it is today, no record for any hash: the conditioned issue matches nothing.
        assert_eq!(find("check.torch_build", vec!["gone", "lost"]), None);
        // A codes-only issue, or a code no issue names: the hashes are never asked for.
        assert_eq!(
            find("comfyui.unreachable", vec!["old"]).as_deref(),
            Some("KI-2")
        );
        assert_eq!((queried.get(), looked.borrow().len()), (0, 0));
        assert_eq!(find("check.git_floor", vec!["old"]), None);
        assert_eq!((queried.get(), looked.borrow().len()), (0, 0));
    }

    #[test]
    fn ki_ids_are_never_reused() {
        // The shipped file: its ids and its retired ones are KI-1..KI-<last>, each once.
        let shipped = shipped();
        let mut ids: Vec<u64> = shipped
            .issues
            .iter()
            .map(|i| &i.id)
            .chain(&shipped.retired)
            .map(|id| ki_number(id).expect("KI-<n>"))
            .collect();
        ids.sort_unstable();
        let expected: Vec<u64> = (1..=shipped.last).collect();
        assert_eq!(ids, expected);

        let codes_only = "codes = [\"comfyui.unreachable\"]";
        let a = |id: &str| entry(id, "confirmed", "", codes_only);
        // Fine: KI-2 retired, KI-1 and KI-3 in the list.
        let fine = file("\"KI-2\"", &[a("KI-1"), a("KI-3")].concat());
        assert_eq!(KnownIssues::parse(&fine).expect("fine").retired, ["KI-2"]);
        let refused = |text: &str, says: &str| {
            let e = KnownIssues::parse(text).expect_err(text);
            assert!(e.contains(says), "{e:?} should say {says:?}");
        };
        // A retired id taken again.
        refused(
            &file("\"KI-2\"", &[a("KI-1"), a("KI-2")].concat()),
            "KI-2 is used twice",
        );
        // Two entries with one id.
        refused(
            &file("", &[a("KI-1"), a("KI-1")].concat()),
            "KI-1 is used twice",
        );
        // An entry deleted without retiring its id.
        refused(
            &file("", &[a("KI-1"), a("KI-3")].concat()),
            "KI-2 is missing",
        );
        refused(&file("\"KI-1\"", &a("KI-3")), "KI-2 is missing");
        // The highest entry deleted without retiring its id: last still names it.
        refused(&with_last(2, "", &a("KI-1")), "KI-2 is missing");
        assert!(KnownIssues::parse(&with_last(2, "\"KI-2\"", &a("KI-1"))).is_ok());
        // A new id without raising last.
        refused(
            &with_last(1, "", &[a("KI-1"), a("KI-2")].concat()),
            "KI-2 is above last",
        );
        refused(&with_last(1, "\"KI-2\"", &a("KI-1")), "KI-2 is above last");
        // Ids not of the form KI-<n>.
        for bad in ["KI-0", "KI-01", "KI-", "ki-1", "KI-1a", "K-1"] {
            refused(&file("", &a(bad)), "is not KI-<n>");
            refused(&file(&format!("{bad:?}"), &a("KI-1")), "is not KI-<n>");
        }
        // `last` and the retired list are required, so the file always keeps them.
        refused(&format!("retired = []\n{}", a("KI-1")), "last");
        refused(&format!("last = 1\n{}", a("KI-1")), "retired");
    }

    #[test]
    fn resolved_issue_names_its_version() {
        let codes_only = "codes = [\"comfyui.unreachable\"]";
        let one = |state: &str, extra: &str| file("", &entry("KI-1", state, extra, codes_only));
        let resolved = KnownIssues::parse(&one("resolved", "resolved_in = \"0.3.0\""))
            .expect("a resolved issue with its version");
        let issue = &resolved.issues[0];
        assert_eq!(
            (issue.state, issue.resolved_in.as_deref()),
            (IssueState::Resolved, Some("0.3.0"))
        );
        // As diagnostics.finding shows it: the version, and not what it matches.
        assert_eq!(
            serde_json::to_value(issue).expect("json"),
            json!({"id": "KI-1", "title": "A problem.", "fix": "Do this.",
                   "state": "resolved", "resolved_in": "0.3.0"})
        );

        let refused = |text: &str, says: &str| {
            let e = KnownIssues::parse(text).expect_err(text);
            assert!(e.contains(says), "{e:?} should say {says:?}");
        };
        refused(&one("resolved", ""), "resolved_in");
        refused(
            &one("resolved", "resolved_in = \"next\""),
            "is not a version",
        );
        refused(
            &one("mitigated", "resolved_in = \"0.3.0\""),
            "only a resolved issue",
        );
        refused(
            &one("confirmed", "resolved_in = \"0.3.0\""),
            "only a resolved issue",
        );
        refused(&one("fixed", ""), "fixed");
    }

    #[test]
    fn an_entry_is_checked_when_the_file_is_read() {
        let one = |matches: &str| file("", &entry("KI-1", "confirmed", "", matches));
        let refused = |text: &str, says: &str| {
            let e = KnownIssues::parse(text).expect_err(text);
            assert!(e.contains(says), "{e:?} should say {says:?}");
        };
        refused(&one("codes = []"), "names no code");
        refused(&one("codes = [\"no.such_code\"]"), "is not an error code");
        refused(
            &one(
                "codes = [\"check.git_floor\"]\nenvironment = [{ field = \"apps\", equals = \"x\" }]",
            ),
            "is not a field",
        );
        refused(
            &one("codes = [\"check.git_floor\"]\nenvironment = [{ field = \"git\" }]"),
            "exactly one of",
        );
        refused(
            &one("codes = [\"check.git_floor\"]\n\
                 environment = [{ field = \"git\", below = \"2.38\", at_least = \"2.0\" }]"),
            "exactly one of",
        );
        refused(
            &one(
                "codes = [\"check.git_floor\"]\nenvironment = [{ field = \"git\", below = \"new\" }]",
            ),
            "is not a version",
        );
        refused(
            &one("codes = [\"check.git_floor\"]\n\
                 environment = [{ field = \"driver\", equals = \"C:\\\\Users\\\\<user>\" }]"),
            "looks like a path",
        );
    }

    #[test]
    fn versions_are_read_and_compared_part_by_part() {
        assert_eq!(version("2.47.1.windows.1"), Some(vec![2, 47, 1]));
        assert_eq!(version("2.11.0+cu130"), Some(vec![2, 11, 0]));
        assert_eq!(version(" 581.57 "), Some(vec![581, 57]));
        assert_eq!(version("3.8.0-rc1"), Some(vec![3, 8, 0]));
        assert_eq!(version("cu130"), None);
        // A part with digits then letters counts by its digits only when it is the last part.
        assert_eq!(version("12.10rc1"), Some(vec![12, 10]));
        assert_eq!(version("12.10rc1.2"), None);
        assert_eq!(version("2.47.1.windows.1"), Some(vec![2, 47, 1]));
        assert_eq!(version("1.2.x"), Some(vec![1, 2]));
        assert_eq!(version(""), None);
        assert_eq!(compare(&[13], &[13, 0]), Ordering::Equal);
        assert_eq!(compare(&[2, 9], &[2, 10]), Ordering::Less);
        assert_eq!(compare(&[2, 47, 1], &[2, 47]), Ordering::Greater);
    }
}
