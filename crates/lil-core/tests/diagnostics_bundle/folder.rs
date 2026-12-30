//! The diagnostics folder and the bundles in it (ARCH-121, QA-084; P4a-R19): the entries a
//! bundle lists, that it writes nowhere else, that a canary of each kind, planted in a log line,
//! an error message, a job's arguments and a panic, is gone from every entry, and how many
//! bundles the folder keeps.

use std::time::SystemTime;

use super::by_name as entries;
use super::*;
use crate::common::diagnostics::{bundle, created_at, session_in as session};

fn diagnostics(env: &TestEnv, events: &Arc<EventBus>) -> Arc<Diagnostics> {
    let clock: Arc<dyn Clock> = FakeClock::new();
    Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        events.clone(),
        DiagnosticsSources::default(),
        Store::open(&env.env.local_dir().join(STORE_FILE), clock),
    )
}

/// The same folder, whatever its case or `\\?\` prefix.
fn same_folder(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_start_matches(r"\\?\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    norm(a) == norm(b)
}

const WS_CANARY: &str = "workspace-file-canary-41c7";
const SECRET: &str = "bundle-canary-secret-9d02";
const LABEL: &str = "Bundle Canary Label 3f5e";
const EMAIL: &str = "bundle.canary@example.com";

#[test] // spec: ARCH-121, QA-084
fn bundle_holds_the_listed_entries_and_no_workspace_file() {
    let env = TestEnv::new();
    let ws = env.make_workspace("diag");
    write_file(&ws.join("notes.txt"), WS_CANARY.as_bytes());
    env.register_workspace(&ws, true);
    let profile_dir = env.env.user_profile().join("claude-diag");
    env.suite_toml_set(&format!(
        "[bundle_redaction]\nSESSION_TOKEN = \"{SECRET}\"\nowner = \"{EMAIL}\"\n\
         folder = '{}'\n\n\
         [[claude_code.profiles]]\nid = \"p_diag\"\nlabel = \"{LABEL}\"\nconfig_dir = '{}'\n",
        env.env.user_profile().join("Documents").display(),
        profile_dir.display()
    ));
    let _core = CoreFixture::start(&env);
    let mut pipe = session(&env, Some(&ws));
    let status = env.lil(&["status"]);
    assert_eq!(status.code, 0, "{status:?}");

    let result = bundle(&mut pipe, json!({}), "bundle-1");
    let path = path_of(&result);
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let stamp = name
        .strip_prefix("lilith-diagnostics-")
        .and_then(|s| s.strip_suffix(".zip"))
        .unwrap_or_else(|| panic!("{name}"));
    assert!(
        stamp.len() == 16 && stamp.as_bytes()[8] == b'T' && stamp.ends_with('Z'),
        "{name}"
    );
    assert!(
        same_folder(path.parent().unwrap(), &env.env.diagnostics_dir()),
        "{result}"
    );
    assert_eq!(
        result["bytes"].as_u64(),
        Some(std::fs::metadata(&path).unwrap().len()),
        "{result}"
    );
    assert!(result["redactions"].as_u64().unwrap_or(0) >= 3, "{result}");

    let found = entries(&path);
    let names: BTreeSet<String> = found.keys().cloned().collect();
    let listed: BTreeSet<String> = result["files"]
        .as_array()
        .unwrap_or_else(|| panic!("no files: {result}"))
        .iter()
        .map(|f| f.as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, listed, "`files` names the zip's entries");
    let fixed: BTreeSet<&str> = names
        .iter()
        .map(String::as_str)
        .filter(|n| !n.starts_with("logs/"))
        .collect();
    assert_eq!(
        fixed,
        BTreeSet::from([
            "health.json",
            "manifest.json",
            "versions.json",
            "suite.toml",
            "errors.json",
            "hardware.json",
            "engines.json",
        ]),
        "{names:?}"
    );
    let logs: Vec<&String> = names.iter().filter(|n| n.starts_with("logs/")).collect();
    for prefix in ["logs/lil-core.", "logs/lil."] {
        assert!(
            logs.iter()
                .any(|l| l.starts_with(prefix) && l.ends_with(".log")),
            "no {prefix}<date>.log in {logs:?}"
        );
    }
    for log in &logs {
        assert!(!log[5..].contains('/'), "{log}");
        for line in found[*log].lines() {
            serde_json::from_str::<Value>(line)
                .unwrap_or_else(|e| panic!("{log} has a line that is not JSON ({e}): {line}"));
        }
    }

    let manifest: Value = serde_json::from_str(&found["manifest.json"]).unwrap();
    assert_eq!(manifest["bundle"], 1, "{manifest}");
    assert_eq!(manifest["build_id"], lil_protocol::BUILD_ID, "{manifest}");
    assert_eq!(
        manifest["channel"],
        env.env.channel().to_string(),
        "{manifest}"
    );
    assert_eq!(
        manifest["protocol"],
        lil_protocol::PROTOCOL.to_string(),
        "{manifest}"
    );
    assert!(
        manifest["created"]
            .as_str()
            .is_some_and(|c| c.ends_with('Z'))
    );
    let versions: Value = serde_json::from_str(&found["versions.json"]).unwrap();
    assert_eq!(
        versions["core"]["build_id"],
        lil_protocol::BUILD_ID,
        "{versions}"
    );
    for key in [
        "apps",
        "comfyui",
        "qt",
        "qt_webengine",
        "kddockwidgets",
        "driver",
    ] {
        assert!(versions.get(key).is_some(), "{key}: {versions}");
    }
    let errors: Value = serde_json::from_str(&found["errors.json"]).unwrap();
    assert!(errors["errors"].is_array(), "{errors}");
    let hardware: Value = serde_json::from_str(&found["hardware.json"]).unwrap();
    assert!(hardware["ts"].is_string(), "{hardware}");
    let engines: Value = serde_json::from_str(&found["engines.json"]).unwrap();
    assert!(engines["status"].is_array(), "{engines}");
    assert!(engines.get("environment").is_some(), "{engines}");

    let suite_toml = &found["suite.toml"];
    assert!(suite_toml.contains("<redacted>"), "{suite_toml}");
    // The profile's paths became `%USERPROFILE%`, and then `<path>` by the shared path rule.
    assert!(suite_toml.contains("<path>"), "{suite_toml}");
    assert!(suite_toml.contains("p_diag"), "{suite_toml}");
    let profile_text = env.env.user_profile().display().to_string().to_lowercase();
    for (entry, text) in &found {
        for canary in [WS_CANARY, SECRET, LABEL, EMAIL] {
            assert!(!text.contains(canary), "{entry} holds {canary:?}");
        }
        assert!(
            !text.to_lowercase().contains(&profile_text),
            "{entry} holds the profile folder"
        );
    }
}

#[test] // spec: ARCH-121, QA-084
fn bundle_writes_only_under_the_diagnostics_folder() {
    let env = TestEnv::new();
    let ws = env.make_workspace("only");
    env.register_workspace(&ws, true);
    let _core = CoreFixture::start(&env);
    let mut pipe = session(&env, Some(&ws));
    // A first call, so the workspace is open before the trees are read; `limit` is 1–200.
    pipe.tool_ok("diagnostics.recent", json!({"limit": 200}), None);
    for limit in [0, 201] {
        let refused = pipe.tool("diagnostics.recent", json!({"limit": limit}), None);
        assert_eq!(refused["error"]["code"], "params.invalid", "{refused}");
    }
    let before = tree(env.root());

    let result = bundle(&mut pipe, json!({}), "only-1");
    let zip = path_of(&result);
    let after = tree(env.root());

    let logs = env.env.logs_dir();
    let state_file = |p: &Path| {
        let name = p
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        name.ends_with(".db") || name.ends_with(".db-wal") || name.ends_with(".db-shm")
    };
    let changed: Vec<&PathBuf> = after
        .iter()
        .filter(|(p, meta)| before.get(*p) != Some(meta))
        .map(|(p, _)| p)
        .filter(|p| !same_folder(p.parent().unwrap(), &logs) && !state_file(p))
        .collect();
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert!(same_folder(changed[0], &zip), "{changed:?} {zip:?}");
    assert!(
        same_folder(zip.parent().unwrap(), &env.env.diagnostics_dir()),
        "{zip:?}"
    );
    // Nothing in the workspace changed, and no temp file was left.
    for (p, meta) in &before {
        if p.starts_with(&ws) {
            assert_eq!(after.get(p), Some(meta), "{} changed", p.display());
        }
    }
    let leftovers: Vec<String> = std::fs::read_dir(env.env.diagnostics_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

/// The canaries of [`every_canary_is_gone_from_every_entry`], one or more per redaction
/// stage, built at run time so no token-shaped literal is in the source.
struct Canaries {
    machine: String,
    label: String,
    config_dir: String,
    /// Every canary text, each kind once; the planted texts are built from it.
    parts: Vec<String>,
    /// What no entry, and no entry name, may hold, in any letter case.
    forbidden: Vec<String>,
    /// How many profile-folder paths [`Canaries::parts`] holds.
    paths: usize,
}

fn canaries(env: &TestEnv) -> Canaries {
    use base64::Engine as _;
    let machine = "CANARYBOX-7Q".to_string();
    let label = "Canary Label Kq7".to_string();
    let config_dir = env.root().join("canary-claude-dir").display().to_string();
    let profile = env.env.user_profile().display().to_string();
    let picture = format!(r"{profile}\Pictures\canary-pic.png");
    let sid = "S-1-5-21-4111111111-4222222222-4333333333-1042".to_string();
    let tokens = vec![
        format!("ghp_{}", "Ca1".repeat(12)),
        format!("gho_{}", "Cb2".repeat(12)),
        format!("ghu_{}", "Cc3".repeat(12)),
        format!("ghs_{}", "Cd4".repeat(12)),
        format!("ghr_{}", "Ce5".repeat(12)),
        format!("github_pat_11{}", "Cf6_".repeat(15)),
        format!("hf_{}", "Cg7".repeat(12)),
        format!("sk-ant-api03-{}", "Ch8-".repeat(12)),
        format!("sk-proj-{}", "Ci9".repeat(12)),
        format!("AGE-SECRET-KEY-1{}", "CJ0".repeat(20)),
        format!("xoxb-{}", "Cl2-".repeat(6)),
        format!("AKIA{}", "CM3".repeat(5) + "N"),
        format!(
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJjYW5hcnkifQ.{}",
            "Ck1".repeat(10)
        ),
    ];
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&picture);
    let open = format!("lil-{}:open/{payload}", env.env.channel());
    let deny_token = "c0ffee".repeat(5) + "ab";
    let deny = format!("lil-dev:deny/cf_0123456789abcdef/{deny_token}");
    let target = "LILITH-dev/canary-target-Zq9".to_string();
    let email = "canary.person@example.com".to_string();
    let pct_email = "canary.pct%40example.com".to_string();
    let secret = "canary-secret-value-5e1b".to_string();
    let mut parts = vec![
        // The account name alone.
        "profile".to_string(),
        label.clone(),
        config_dir.clone(),
        machine.clone(),
        sid.clone(),
        deny,
        target,
        email.clone(),
        pct_email,
        format!("api_key={secret}"),
    ];
    parts.extend(tokens.iter().cloned());
    // Last, as the shared path rule cuts from a path to its line's end: the profile folder,
    // four ways (each becomes `%USERPROFILE%`, then `<path>`), and the open link.
    parts.extend([
        picture.clone(),
        picture.replace('\\', "/"),
        picture.to_uppercase(),
        picture.replace('\\', "%5C").replace(':', "%3A"),
        open,
    ]);
    let mut forbidden = vec![
        profile.clone(),
        profile.replace('\\', "/"),
        profile.replace('\\', r"\\"),
        profile.replace('\\', "%5C"),
        label.clone(),
        config_dir.clone(),
        config_dir.replace('\\', r"\\"),
        machine.clone(),
        sid,
        payload,
        deny_token,
        "canary-target-zq9".to_string(),
        email,
        "canary.pct".to_string(),
        secret,
    ];
    forbidden.extend(tokens);
    Canaries {
        machine,
        label,
        config_dir,
        parts,
        forbidden,
        paths: 4,
    }
}

/// Whether `word` stands in `text` as a whole word (any case).
fn has_word(text: &str, word: &str) -> bool {
    let (text, word) = (text.to_lowercase(), word.to_lowercase());
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(&word).any(|(i, _)| {
        !text[..i].chars().next_back().is_some_and(is_word)
            && !text[i + word.len()..].chars().next().is_some_and(is_word)
    })
}

#[test] // spec: ARCH-121, QA-084, ARCH-119
fn every_canary_is_gone_from_every_entry() {
    let env = TestEnv::new();
    let canary = canaries(&env);
    env.suite_toml_set(&format!(
        "[[claude_code.profiles]]\nid = \"p_canary\"\nlabel = \"{}\"\nconfig_dir = '{}'\n",
        canary.label, canary.config_dir
    ));
    let _core = CoreFixture::start_with_env(&env, &[("COMPUTERNAME", &canary.machine)]);
    let mut pipe = session(&env, None);
    // Each canary after a space, after a `\n` (an escape before a value), after an ANSI colour
    // code and after `%3D`.
    let spaced = canary.parts.join(" ");
    let lined = canary.parts.join("\n");
    let coloured = format!("\u{1b}[32m{}", canary.parts.join("\u{1b}[0m\u{1b}[32m"));
    let encoded = canary.parts.join("%3D");

    // A log line holding the canaries five times: plain, `Debug`-escaped, line by line,
    // coloured and percent-joined; and a log whose file name holds the account name.
    let today = lil_schema::time::date(
        SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64,
    );
    let line = json!({"fields": {"message": spaced, "report": format!("{spaced:?}"),
                                 "lines": lined, "coloured": coloured, "encoded": encoded}});
    write_file(
        &env.env.logs_dir().join(format!("plant.{today}.log")),
        format!("{line}\n").as_bytes(),
    );
    write_file(
        &env.env
            .logs_dir()
            .join(format!("profile-tools.{today}.log")),
        b"{\"fields\":{\"message\":\"a log under the account's name\"}}\n",
    );
    // An error message, a job's arguments and a panic.
    let unknown = pipe.tool(&format!("no.such {spaced}"), json!({}), None);
    assert_eq!(unknown["error"]["code"], "tool.unknown", "{unknown}");
    let submitted = pipe.tool_ok(
        "test.job",
        json!({"lane": "cpu", "fail": "final", "estimate_key": lined}),
        Some("canary-job"),
    );
    let id = submitted["job"]["job_id"].as_str().unwrap().to_string();
    wait_done(&mut pipe, &id);
    let panicked = pipe.tool("test.panic", json!({"message": lined}), None);
    assert_eq!(panicked["error"]["code"], "core.bug", "{panicked}");

    let result = bundle(&mut pipe, json!({"job_id": id}), "canary-bundle");
    let found = entries(&path_of(&result));
    let plant = found
        .get(&format!("logs/plant.{today}.log"))
        .unwrap_or_else(|| panic!("no plant log: {:?}", found.keys()));
    for entry in ["errors.json", "job.json"] {
        assert!(found.contains_key(entry), "no {entry}: {:?}", found.keys());
    }
    assert!(
        found["errors.json"].contains("core.bug"),
        "{}",
        found["errors.json"]
    );
    assert!(
        found
            .iter()
            .any(|(name, text)| name.starts_with("logs/lil-core.") && text.contains("\"panic\"")),
        "the panic is in the core's log"
    );

    // No canary in any entry or entry name.
    for (name, text) in &found {
        let (name_l, text_l) = (name.to_lowercase(), text.to_lowercase());
        for c in &canary.forbidden {
            let c = c.to_lowercase();
            assert!(!name_l.contains(&c), "the entry name {name} holds {c:?}");
            assert!(!text_l.contains(&c), "{name} holds {c:?}:\n{text}");
        }
        assert!(!name_l.contains("profile-tools"), "{name}");
        let without = text.replace("%USERPROFILE%", "");
        assert!(
            !has_word(&without, "profile"),
            "{name} holds the account name:\n{text}"
        );
    }
    assert!(
        found.contains_key(&format!("logs/redacted-1.{today}.log")),
        "the log under the account's name is renamed: {:?}",
        found.keys()
    );

    // Each stage did its part in the plant log (so skipping one stage fails here), and no
    // terminal control sequence is left.
    assert!(!plant.contains(r"\u001b"), "{plant}");
    // Each planted profile path became `%USERPROFILE%` and then, with the rest of its line,
    // `<path>` (the shared path rule cuts from a path to its line's end): one for each of the
    // four lines of the copy with one canary a line, and one for each other copy, where the
    // paths come last.
    let copies = 5;
    assert!(
        plant.matches("<path>").count() >= canary.paths + copies - 1
            && !plant.contains("%USERPROFILE%"),
        "each planted profile path:\n{plant}"
    );
    // Each other stage's mark is in every copy: those canaries come before the paths.
    for (placeholder, at_least) in [
        ("<user>", copies),
        ("<sid>", copies),
        ("<machine>", copies),
        ("deny/cf_0123456789abcdef/<redacted>", copies),
    ] {
        assert!(
            plant.matches(placeholder).count() >= at_least,
            "{placeholder} at least {at_least} times:\n{plant}"
        );
    }
}

#[tokio::test] // spec: ARCH-121, P4a-R19
async fn a_bundle_in_the_same_second_never_replaces_another() {
    let env = TestEnv::new();
    let events = Arc::new(EventBus::new(FakeClock::new()));
    // The fake clock never moves: every bundle has the same second.
    let d = diagnostics(&env, &events);
    let ctx = common::ctx(&env, lil_protocol::CallerKind::Cli, &events);
    let first = d.bundle(&ctx, None, None).await.unwrap();
    let first_bytes = std::fs::read(&first.path).unwrap();
    d.record_error("x.changed", None, "the later bundles differ", 1);
    let mut made = vec![first.path.clone()];
    for _ in 0..14 {
        made.push(d.bundle(&ctx, None, None).await.unwrap().path);
    }
    // Fifteen paths, never one twice, each still there; the first one's bytes as they were.
    let distinct: BTreeSet<&String> = made.iter().collect();
    assert_eq!(distinct.len(), made.len(), "{made:?}");
    for (k, path) in made.iter().enumerate().skip(1) {
        assert_eq!(
            *path,
            first.path.replace(".zip", &format!("-{}.zip", k + 1)),
            "{made:?}"
        );
    }
    for path in &made {
        assert!(Path::new(path).exists(), "{path} was removed");
    }
    assert_eq!(
        std::fs::read(&first.path).unwrap(),
        first_bytes,
        "the first is kept"
    );
    assert!(entries(Path::new(&made[1]))["errors.json"].contains("x.changed"));

    // A file someone else put at the next name is skipped, never replaced.
    let next = first.path.replace(".zip", "-16.zip");
    write_file(Path::new(&next), b"not a bundle");
    let after = d.bundle(&ctx, None, None).await.unwrap();
    assert_eq!(after.path, first.path.replace(".zip", "-17.zip"));
    assert_eq!(std::fs::read(&next).unwrap(), b"not a bundle");
}

/// The folder keeps the newest 10 bundles, by time stamp and then number compared as a number:
/// a burst keeps every bundle of it while they are young, and once they are older than a
/// minute, a bundle a second later trims them back to 10, the oldest first.
#[tokio::test] // spec: ARCH-121, P4a-R19
async fn a_bundle_a_second_later_trims_the_folder_back_to_ten() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let events = Arc::new(EventBus::new(clock.clone()));
    let d = Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        events.clone(),
        DiagnosticsSources::default(),
        Store::open(&env.env.local_dir().join(STORE_FILE), clock.clone()),
    );
    let ctx = common::ctx(&env, lil_protocol::CallerKind::Cli, &events);
    let notes = env.env.diagnostics_dir().join("notes.txt");
    write_file(&notes, b"mine");
    let mut burst = Vec::new();
    for _ in 0..15 {
        burst.push(d.bundle(&ctx, None, None).await.unwrap().path);
    }
    let listed = || -> BTreeSet<String> {
        std::fs::read_dir(env.env.diagnostics_dir())
            .unwrap()
            .map(|e| e.unwrap().path().display().to_string())
            .collect()
    };
    let mut want: BTreeSet<String> = burst.iter().cloned().collect();
    want.insert(notes.display().to_string());
    assert_eq!(listed(), want, "a burst of 15 in one second keeps all 15");

    // Made 2 minutes ago, as far as the file system knows: old enough to remove.
    for path in &burst {
        created_ago(Path::new(path), Duration::from_secs(120));
    }
    clock.advance(Duration::from_secs(1));
    let later = d.bundle(&ctx, None, None).await.unwrap().path;
    // The oldest go: no suffix, then -2 … -6 (numbers, so -10 … -15 are newer than -2).
    let mut want: BTreeSet<String> = burst[6..].iter().cloned().collect();
    want.insert(later.clone());
    want.insert(notes.display().to_string());
    assert_eq!(listed(), want);
    assert!(!later.ends_with("-2.zip"), "{later}");
}

/// No bundle removes the one made most recently before it (by creation time), whatever the
/// clocks say. The production form of a clock moved back: the bundles made while it ran an
/// hour ahead carry that hour in their names and in their files' creation times, so they stay
/// young; still, a bundle minutes after the last one never removes it.
#[tokio::test] // spec: ARCH-121, P4a-R19
async fn a_bundle_never_removes_the_one_made_just_before_it() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let events = Arc::new(EventBus::new(clock.clone()));
    let d = Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        events.clone(),
        DiagnosticsSources::default(),
        Store::open(&env.env.local_dir().join(STORE_FILE), clock.clone()),
    );
    let ctx = common::ctx(&env, lil_protocol::CallerKind::Cli, &events);
    clock.shift_utc(3600);
    for _ in 0..10 {
        let path = d.bundle(&ctx, None, None).await.unwrap().path;
        created_at(
            Path::new(&path),
            SystemTime::now() + Duration::from_secs(3600),
        );
        clock.advance(Duration::from_secs(1));
    }
    clock.shift_utc(-3700);
    // A, then B made "4 minutes" after it, then C "2 minutes" after B.
    let a = d.bundle(&ctx, None, None).await.unwrap().path;
    created_ago(Path::new(&a), Duration::from_secs(240));
    clock.advance(Duration::from_secs(240));
    let b = d.bundle(&ctx, None, None).await.unwrap().path;
    assert!(Path::new(&a).exists(), "B removed A");
    created_ago(Path::new(&b), Duration::from_secs(120));
    clock.advance(Duration::from_secs(120));
    let c = d.bundle(&ctx, None, None).await.unwrap().path;
    assert!(Path::new(&b).exists(), "C removed B");
    assert!(Path::new(&c).exists(), "{c}");
}

/// The diagnostics folder's files.
fn diagnostics_files(env: &TestEnv) -> BTreeSet<String> {
    std::fs::read_dir(env.env.diagnostics_dir())
        .unwrap()
        .map(|e| e.unwrap().path().display().to_string())
        .collect()
}

/// Retention never removes a bundle whose file was made less than 60 s ago, judged by the
/// file system's creation time, not the name's time stamp. After the clock moves back, the
/// bundles stamped later sort as the newest; still no bundle removes the one made before it,
/// and the older files go instead.
#[tokio::test] // spec: ARCH-121, P4a-R19
async fn a_clock_moved_back_never_makes_a_bundle_remove_the_one_before_it() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let events = Arc::new(EventBus::new(clock.clone()));
    let d = Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        events.clone(),
        DiagnosticsSources::default(),
        Store::open(&env.env.local_dir().join(STORE_FILE), clock.clone()),
    );
    let ctx = common::ctx(&env, lil_protocol::CallerKind::Cli, &events);
    // Ten bundles an hour ahead, made 2 minutes ago as far as the file system knows.
    clock.shift_utc(3600);
    let mut ahead = Vec::new();
    for _ in 0..10 {
        ahead.push(d.bundle(&ctx, None, None).await.unwrap().path);
        clock.advance(Duration::from_secs(1));
    }
    for path in &ahead {
        created_ago(Path::new(path), Duration::from_secs(120));
    }
    // The clock goes back past them; three bundles a second apart.
    clock.shift_utc(-3700);
    let mut made: Vec<String> = Vec::new();
    for _ in 0..3 {
        made.push(d.bundle(&ctx, None, None).await.unwrap().path);
        for path in &made {
            assert!(Path::new(path).exists(), "{path} was removed: {made:?}");
        }
        clock.advance(Duration::from_secs(1));
    }
    // Back to 10: the three new ones, and the newest seven by time stamp.
    let want: BTreeSet<String> = ahead[3..].iter().chain(&made).cloned().collect();
    assert_eq!(diagnostics_files(&env), want);
}

/// A message is redacted whole before the 2,000-character cut, and the cut never leaves part
/// of a word, so no fragment of a secret or a path is left that no rule knows. A label with a
/// space straddling the cut shows that the order matters: cut first, its first word would
/// stay.
#[tokio::test] // spec: ARCH-121, QA-084
async fn a_long_error_message_is_redacted_before_it_is_cut() {
    let env = TestEnv::new();
    env.suite_toml_set(
        "[[claude_code.profiles]]\nid = \"p_cut\"\nlabel = \"Straddle Qz7 Label\"\n",
    );
    let events = Arc::new(EventBus::new(FakeClock::new()));
    let d = diagnostics(&env, &events);
    let token = format!("ghp_{}", "Zz9".repeat(12));
    // The token straddles the cut.
    let message = format!("{} {token} after", "x".repeat(1990));
    d.record_error("long.message", Some("x.tool"), &message, 1);
    let shown = &d.recent(1)[0].last_message;
    assert!(shown.chars().count() <= 2000, "{}", shown.len());
    assert!(
        !shown.contains("ghp_"),
        "the tool shows no fragment: {shown}"
    );
    let ctx = common::ctx(&env, lil_protocol::CallerKind::Cli, &events);
    let result = d.bundle(&ctx, None, None).await.unwrap();
    let errors: Value =
        serde_json::from_str(&entries(Path::new(&result.path))["errors.json"]).unwrap();
    let last = errors["errors"][0]["last_message"].as_str().unwrap();
    assert!(!last.contains("ghp_") && !last.contains("Zz9"), "{last}");
    assert!(last.chars().count() <= 2000, "{}", last.len());

    // The label straddles the cut: the cut keeps 1,999 characters and goes back to the last
    // space, so cut first, "Straddle" (characters 1,989 to 1,996) would stay and the rest go.
    let message = format!("{} Straddle Qz7 Label after", "x".repeat(1988));
    d.record_error("long.label", None, &message, 2);
    let result = d.bundle(&ctx, None, None).await.unwrap();
    let text = &entries(Path::new(&result.path))["errors.json"];
    let errors: Value = serde_json::from_str(text).unwrap();
    assert_eq!(errors["errors"][0]["code"], "long.label", "{errors}");
    for part in ["Straddle", "Qz7", "Label"] {
        assert!(!text.contains(part), "{part} is in errors.json:\n{text}");
    }
}
