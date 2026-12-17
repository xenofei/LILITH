//! `lil note "<text>" [--kind change|broken|idea] [--attach <file>]...` (ARCH-016; QA-092,
//! QA-097; Appendix K, "`lil note` and `lil dev notes`"): a big note with no picture, made and
//! sent through `lil-notes` alone, for the orchestrator's queue. It prints the note's id.
//!
//! The note holds the core's last [`EVENTS`] events ([`EVENTS_BROKEN`] for `broken`) on the
//! topics the apps' event log follows, scrubbed ([`Scrubber`]); a telemetry `sample` is a
//! heartbeat and is left out, as the event log leaves it out. Like the other `lil` commands it
//! starts the core when none runs; when it can't reach one (with `--no-start`, say) it makes
//! the note anyway, with no events, and says so on stderr.
//!
//! Each `--attach` file is copied into the note folder under its own name. A folder, a link (a
//! junction or a symbolic link, which leads out of where it is), a file over
//! [`MAX_ATTACHMENT`], a name the note folder uses itself and a name holding a `:` or ending in
//! a dot or a space (which Windows changes) are refused before anything is made. The note goes from `draft` to `queued` at once, as `lil` ([`Store::send`]). Nothing is
//! written into the folder `lil` runs in.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lil_client::ClientConfig;
use lil_client::blocking::BlockingClient;
use lil_notes::{BuildStamp, Kind, Note, NoteId, Recent, Scrubber, Size, Store};
use lil_platform::Env;
use lil_protocol::EventKind;
use serde_json::{Value, json};

use super::{EXIT_OK, Exit, GlobalArgs, cannot_run, config, print_line};

/// The events a note keeps (Appendix K's Recent).
pub const EVENTS: usize = 50;
/// The events a `broken` note keeps.
pub const EVENTS_BROKEN: usize = 200;
/// The largest file `--attach` takes: 50 MB.
pub const MAX_ATTACHMENT: u64 = 50 * 1024 * 1024;
/// The topics the apps' event log follows.
const TOPICS: [&str; 5] = ["engines", "diagnostics", "desktop", "telemetry", "jobs"];
/// How long `lil note` waits for the core's replay of its recent events.
const REPLAY_WAIT: Duration = Duration::from_secs(3);
/// The names the note folder uses itself, which an attachment can't take (compared without
/// case); `window-<n>.png` and `pick-<n>.png` are refused by their start.
const RESERVED: [&str; 7] = [
    "note.json",
    "note.md",
    "state.json",
    "replies.jsonl",
    "note.lock",
    "commit.json",
    "run",
];

pub(super) fn run(
    global: &GlobalArgs,
    text: &str,
    kind: Kind,
    attach: &[PathBuf],
) -> Result<i32, Exit> {
    let env = Env::from_process()
        .map_err(|e| cannot_run(format!("Cannot tell which LILITH folders to use: {e}")))?;
    // No workspace: the events asked for are the core's own.
    let cfg = config(global, lil_client::StartPolicy::StartIfNeeded)?;
    let store = Store::open(env.dev_notes_dir());
    let scrub = Scrubber::for_env(&env, &[], &[]);
    let made = note_with(&cfg, &store, &scrub, text, kind, attach).map_err(cannot_run)?;
    if let Some(why) = &made.no_events {
        eprintln!("The note was made with no events: {why}");
    }
    print_line(made.id.as_str()).map_err(|e| cannot_run(format!("Cannot print the id: {e}")))?;
    Ok(EXIT_OK)
}

/// `--kind`: `change`, `broken` or `idea`.
pub(super) fn parse_kind(s: &str) -> Result<Kind, String> {
    match s {
        "change" => Ok(Kind::Change),
        "broken" => Ok(Kind::Broken),
        "idea" => Ok(Kind::Idea),
        _ => Err(format!(
            "{s:?} isn't a kind of note: change, broken or idea"
        )),
    }
}

/// A file to attach, open, with the name it gets in the note folder.
struct Attachment {
    file: File,
    from: PathBuf,
    name: String,
}

/// Opens each of `files` to attach, refusing a folder, a link, a file over
/// [`MAX_ATTACHMENT`], a name the note folder uses itself and two files of one name.
fn check_attachments(files: &[PathBuf]) -> Result<Vec<Attachment>, String> {
    let mut out: Vec<Attachment> = Vec::new();
    for from in files {
        let shown = from.display();
        let meta =
            std::fs::symlink_metadata(from).map_err(|e| format!("Cannot attach {shown}: {e}"))?;
        // A link is refused as it is: it leads out of where it is.
        let link = meta.file_type().is_symlink()
            || lil_platform::fs::reparse_tag(from)
                .map_err(|e| format!("Cannot attach {shown}: {e}"))?
                .is_some_and(lil_platform::fs::is_name_surrogate);
        if link {
            return Err(format!(
                "{shown} is a link (a junction or a symbolic link) that leads out of it; attach \
                 the file itself"
            ));
        }
        if meta.is_dir() {
            return Err(format!("{shown} is a folder; attach its files one by one"));
        }
        let name = from
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("{shown} has no file name lil can use"))?
            .to_string();
        // Windows drops trailing dots and spaces, and `:` names a stream: such a name could
        // become, or write into, one of the note folder's own.
        if name.contains(':') || name.ends_with(['.', ' ']) {
            return Err(format!(
                "{name:?} holds a `:` or ends in a dot or a space, which Windows changes; rename \
                 {shown} and attach it again"
            ));
        }
        let lower = name.to_ascii_lowercase();
        let ours = RESERVED.contains(&lower.as_str())
            || ((lower.starts_with("window-") || lower.starts_with("pick-"))
                && lower.ends_with(".png"));
        if ours {
            return Err(format!(
                "{name} is a name the note folder uses itself; rename {shown} and attach it again"
            ));
        }
        if out.iter().any(|a| a.name.eq_ignore_ascii_case(&name)) {
            return Err(format!(
                "two attachments are named {name}; rename one of them and attach them again"
            ));
        }
        // The file as it is now, opened without following a link put there since.
        let file = lil_platform::fs::open_read_no_follow(from)
            .map_err(|e| format!("Cannot attach {shown}: {e}"))?;
        let now = lil_platform::fs::reparse_tag_of(&file)
            .map_err(|e| format!("Cannot attach {shown}: {e}"))?;
        if now.is_some() {
            return Err(format!("{shown} is a link; attach the file itself"));
        }
        let len = file
            .metadata()
            .map_err(|e| format!("Cannot attach {shown}: {e}"))?
            .len();
        if len > MAX_ATTACHMENT {
            return Err(format!(
                "{shown} is {:.1} MB, over the 50 MB a file attached to a note may be",
                len as f64 / (1024.0 * 1024.0)
            ));
        }
        out.push(Attachment {
            file,
            from: from.clone(),
            name,
        });
    }
    Ok(out)
}

/// What `lil note` made: the note, and why it has no events when it couldn't get them.
struct Made {
    id: NoteId,
    no_events: Option<String>,
}

/// `lil note` but printing: checks the attachments, asks the core for its recent events as
/// `cfg` says, and makes the note in `store`.
fn note_with(
    cfg: &ClientConfig,
    store: &Store,
    scrub: &Scrubber,
    text: &str,
    kind: Kind,
    attach: &[PathBuf],
) -> Result<Made, String> {
    let attachments = check_attachments(attach)?;
    let (events, no_events) = match recent_events(cfg, keep(kind)) {
        Ok(events) => (events, None),
        Err(why) => (Vec::new(), Some(why)),
    };
    let channel = cfg.env.channel().to_string();
    let id = make_note(store, &channel, text, kind, attachments, &events, scrub)?;
    Ok(Made { id, no_events })
}

/// The events a note of `kind` keeps.
fn keep(kind: Kind) -> usize {
    if kind == Kind::Broken {
        EVENTS_BROKEN
    } else {
        EVENTS
    }
}

/// Makes and sends the note (module docs) in `store`, the newest `events` scrubbed by
/// `scrub`, then the attachments copied in. A note whose attachment couldn't be copied is
/// removed again, before it is sent.
fn make_note(
    store: &Store,
    channel: &str,
    text: &str,
    kind: Kind,
    attachments: Vec<Attachment>,
    events: &[Value],
    scrub: &Scrubber,
) -> Result<NoteId, String> {
    let mut events = events[events.len().saturating_sub(keep(kind))..].to_vec();
    events.iter_mut().for_each(|v| scrub.value(v));
    let note = Note {
        schema: Note::SCHEMA,
        id: NoteId::new(),
        created_utc: lil_notes::store::now_utc(),
        sent_utc: None,
        app: "lil".to_string(),
        kind,
        size: Size::Big,
        size_reason: "Made with `lil note`, whose notes are always big.".to_string(),
        text: text.to_string(),
        picks: Vec::new(),
        windows: Vec::new(),
        context: json!({
            "visible_panels": [], "workspace_id": null, "selection": null,
            "review_view": null, "filter": null, "theme": "", "window": null,
        }),
        recent: Recent {
            events,
            diagnostics: Vec::new(),
            log: None,
        },
        build: BuildStamp {
            commit: None,
            dirty: false,
            channel: channel.to_string(),
            plan_branch: None,
        },
        capture_failed: false,
    };
    let id = note.id.clone();
    store
        .save_draft(&note)
        .map_err(|e| format!("Cannot make the note: {e}"))?;
    let dir = store.note_dir(&id);
    for attachment in attachments {
        if let Err(why) = copy_in(attachment, &dir) {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(why);
        }
    }
    store
        .send(&id)
        .map_err(|e| format!("Cannot send note {id}: {e}"))?;
    Ok(id)
}

/// Copies the open `attachment` into the note folder `dir`, as a new file, refusing one that
/// grew past [`MAX_ATTACHMENT`] since it was checked.
fn copy_in(attachment: Attachment, dir: &Path) -> Result<(), String> {
    let Attachment { file, from, name } = attachment;
    let to = dir.join(&name);
    let copied = (|| {
        let mut out = File::create_new(&to)?;
        let n = std::io::copy(&mut file.take(MAX_ATTACHMENT + 1), &mut out)?;
        out.sync_all()?;
        Ok::<u64, std::io::Error>(n)
    })()
    .map_err(|e| format!("Cannot copy {} into the note: {e}", from.display()))?;
    if copied > MAX_ATTACHMENT {
        return Err(format!(
            "{} grew over the 50 MB a file attached to a note may be",
            from.display()
        ));
    }
    Ok(())
}

/// The core's last events on [`TOPICS`], at most `keep` ([`newest`]), oldest first; why there
/// are none when the core can't be reached.
///
/// A first connection learns each topic's sequence number; a second asks for the `keep`
/// events before it with a cursor (a cursor is honoured only for a topic new to a connection),
/// and the core replays those it still holds. Where it holds fewer, it sends a snapshot or a
/// `resync_required` instead, which the note keeps as it is.
fn recent_events(cfg: &ClientConfig, keep: usize) -> Result<Vec<Value>, String> {
    let topics: Vec<String> = TOPICS.iter().map(|t| t.to_string()).collect();
    let now: BTreeMap<String, u64> = {
        let client = BlockingClient::connect(cfg).map_err(|e| e.to_string())?;
        let events = client
            .subscribe(topics.clone(), BTreeMap::new())
            .map_err(|e| e.to_string())?;
        events
            .topics()
            .iter()
            .map(|t| (t.topic.clone(), t.seq))
            .collect()
    };
    let since: BTreeMap<String, u64> = now
        .iter()
        .map(|(topic, seq)| (topic.clone(), seq.saturating_sub(keep as u64)))
        .collect();
    let client = BlockingClient::connect(cfg).map_err(|e| e.to_string())?;
    let mut stream = client
        .subscribe(topics, since.clone())
        .map_err(|e| e.to_string())?;
    // A topic is done once its replay reached the seq it had, or nothing was to come.
    let mut waiting: Vec<String> = now
        .iter()
        .filter(|(topic, seq)| since.get(*topic).is_some_and(|s| s < *seq))
        .map(|(topic, _)| topic.clone())
        .collect();
    let mut got = Vec::new();
    let deadline = Instant::now() + REPLAY_WAIT;
    while !waiting.is_empty() {
        let left = deadline.saturating_duration_since(Instant::now());
        let Ok(Some(event)) = stream.next_within(left) else {
            break;
        };
        let Some(&top) = now.get(&event.topic) else {
            continue;
        };
        if event.kind != EventKind::Event || event.seq >= top {
            waiting.retain(|t| *t != event.topic);
        }
        // Live events after the note was asked for aren't its.
        if event.seq > top && event.kind == EventKind::Event {
            continue;
        }
        let heartbeat = event.topic == "telemetry"
            && event.kind == EventKind::Event
            && event.data.get("kind").and_then(Value::as_str) == Some("sample");
        if !heartbeat {
            got.push(serde_json::to_value(&event).map_err(|e| e.to_string())?);
        }
    }
    Ok(newest(got, keep))
}

/// The newest `keep` of `events`, which come topic by topic, each topic's in order: while
/// there are too many, the topic with the most (the later one, on a tie) gives up its oldest.
/// The order is kept.
fn newest(events: Vec<Value>, keep: usize) -> Vec<Value> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let topic = |e: &Value| e["topic"].as_str().unwrap_or_default().to_string();
    let order: Vec<String> = events.iter().map(topic).fold(Vec::new(), |mut seen, t| {
        if !seen.contains(&t) {
            seen.push(t);
        }
        seen
    });
    for e in &events {
        *counts.entry(topic(e)).or_default() += 1;
    }
    let mut drop: BTreeMap<String, usize> = BTreeMap::new();
    let mut total = events.len();
    while total > keep {
        // The last of the busiest, in the order topics came.
        let Some(busiest) = order
            .iter()
            .max_by_key(|t| counts[*t] - drop.get(*t).copied().unwrap_or(0))
        else {
            break;
        };
        *drop.entry(busiest.clone()).or_default() += 1;
        total -= 1;
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    events
        .into_iter()
        .filter(|e| {
            let t = topic(e);
            let n = seen.entry(t.clone()).or_default();
            *n += 1;
            *n > drop.get(&t).copied().unwrap_or(0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lil_client::StartPolicy;
    use lil_notes::{Size, State, Terms};
    use lil_platform::{Channel, Env, Roots};
    use lil_protocol::CallerKind;
    use serde_json::json;

    /// A test channel's `Env` with every folder in `tmp`: nothing of this PC's is read.
    fn test_env(tmp: &std::path::Path) -> Env {
        Env::with_roots(
            Channel::Test(format!("lilnote-{}", std::process::id())),
            Roots {
                roaming: tmp.join("R"),
                local: tmp.join("L"),
                user_profile: tmp.join("U"),
            },
            "S-1-5-21-1-2-3-1001".to_string(),
        )
    }

    /// A configuration that never starts a core, for `env`.
    fn no_start(env: &Env) -> ClientConfig {
        let mut cfg = ClientConfig::for_env(env.clone(), CallerKind::Cli).unwrap();
        cfg.start = StartPolicy::NoStart;
        cfg
    }

    /// A scrubber that knows one profile folder, so a test can see it scrubbed.
    fn scrubber() -> Scrubber {
        Scrubber::new(
            &Terms {
                labels: Vec::new(),
                profile_dir: Some(r"C:\Users\Fake".into()),
                machine: Some("PC-SAMPLE".into()),
                machine_names: Vec::new(),
                names: Vec::new(),
            },
            None,
        )
    }

    fn event(topic: &str, seq: u64) -> Value {
        json!({"topic": topic, "seq": seq, "kind": "event",
               "data": {"path": r"C:\Users\Fake\work\a.png", "host": "PC-SAMPLE"}})
    }

    fn read(store: &Store, id: &NoteId) -> (Value, Value) {
        let dir = store.note_dir(id);
        let json = |name: &str| -> Value {
            serde_json::from_slice(&std::fs::read(dir.join(name)).unwrap()).unwrap()
        };
        (json("note.json"), json("state.json"))
    }

    #[test] // spec: QA-096, QA-097
    fn lil_note_makes_a_big_note_with_events() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("dev-notes"));
        let attached = tmp.path().join("crash.txt");
        std::fs::write(&attached, b"the stack, as it was\n").unwrap();
        let events: Vec<Value> = (1..=260).map(|n| event("engines", n)).collect();

        // `broken`: the newest 200 events, scrubbed, and the file copied in.
        let attachments = check_attachments(std::slice::from_ref(&attached)).unwrap();
        let id = make_note(
            &store,
            "test-notes",
            "The queue stops after an engine restart.",
            Kind::Broken,
            attachments,
            &events,
            &scrubber(),
        )
        .unwrap();
        let (note, state) = read(&store, &id);
        assert_eq!(note["app"], "lil");
        assert_eq!(note["kind"], "broken");
        assert_eq!(note["size"], "big");
        assert_eq!(note["text"], "The queue stops after an engine restart.");
        assert!(note["sent_utc"].is_string());
        assert_eq!(note["picks"], json!([]));
        assert_eq!(note["windows"], json!([]));
        assert_eq!(note["capture_failed"], false);
        assert_eq!(
            note["context"],
            json!({"visible_panels": [], "workspace_id": null, "selection": null,
                   "review_view": null, "filter": null, "theme": "", "window": null})
        );
        assert_eq!(
            note["build"],
            json!({"commit": null, "dirty": false, "channel": "test-notes", "plan_branch": null})
        );
        let kept = note["recent"]["events"].as_array().unwrap();
        assert_eq!(kept.len(), EVENTS_BROKEN);
        assert_eq!(kept[0]["seq"], 61);
        assert_eq!(kept[EVENTS_BROKEN - 1]["seq"], 260);
        let text = note["recent"]["events"].to_string();
        assert!(
            !text.contains("Fake") && !text.contains("PC-SAMPLE"),
            "{text}"
        );
        assert_eq!(note["recent"]["diagnostics"], json!([]));
        assert_eq!(
            std::fs::read(store.note_dir(&id).join("crash.txt")).unwrap(),
            b"the stack, as it was\n"
        );
        // Sent at once, as `lil`, into the orchestrator's queue.
        assert_eq!(state["state"], "queued");
        assert_eq!(state["by"], "lil");
        assert_eq!(state["size"], "big");
        let (_, record) = store.get(&id).unwrap();
        assert_eq!((record.state, record.size), (State::Queued, Size::Big));

        // Any other kind keeps 50; with no events, none.
        let id = make_note(
            &store,
            "test-notes",
            "Idea.",
            Kind::Idea,
            Vec::new(),
            &events,
            &scrubber(),
        )
        .unwrap();
        let (note, _) = read(&store, &id);
        assert_eq!(note["recent"]["events"].as_array().unwrap().len(), EVENTS);
        assert_eq!(note["recent"]["events"][0]["seq"], 211);
        let id = make_note(
            &store,
            "test-notes",
            "Bare.",
            Kind::Change,
            Vec::new(),
            &[],
            &scrubber(),
        )
        .unwrap();
        assert_eq!(read(&store, &id).0["recent"]["events"], json!([]));
        assert_eq!(store.list().len(), 3);
    }

    #[test] // spec: QA-097
    fn the_newest_events_share_the_room_between_topics() {
        // Replays come topic by topic: each topic keeps its newest, and the busiest topic gives
        // way first.
        let mut events: Vec<Value> = (1..=40).map(|n| event("telemetry", n)).collect();
        events.extend((1..=5).map(|n| event("engines", n)));
        events.extend((1..=30).map(|n| event("jobs", n)));
        let kept = newest(events.clone(), 50);
        assert_eq!(kept.len(), 50);
        let count = |topic: &str| kept.iter().filter(|e| e["topic"] == topic).count();
        assert_eq!(
            (count("engines"), count("telemetry"), count("jobs")),
            (5, 23, 22)
        );
        // Each topic's are its newest, in order, and topics stay in their order.
        let seqs = |topic: &str| -> Vec<u64> {
            kept.iter()
                .filter(|e| e["topic"] == topic)
                .map(|e| e["seq"].as_u64().unwrap())
                .collect()
        };
        assert_eq!(seqs("telemetry"), (18..=40).collect::<Vec<_>>());
        assert_eq!(seqs("jobs"), (9..=30).collect::<Vec<_>>());
        assert_eq!(kept[0]["topic"], "telemetry");
        assert_eq!(kept[49]["topic"], "jobs");
        // Fewer than room: all of them.
        assert_eq!(newest(events.clone(), 200), events);
    }

    #[test] // spec: QA-097
    fn an_attachment_that_is_a_folder_a_junction_or_too_big_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let env = test_env(tmp.path());
        let store = Store::open(tmp.path().join("dev-notes"));
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), b"x").unwrap();
        let junction = tmp.path().join("leads-out");
        lil_platform::fs::create_junction(&junction, &outside).unwrap();
        let big = tmp.path().join("big.bin");
        File::create(&big)
            .unwrap()
            .set_len(MAX_ATTACHMENT + 1)
            .unwrap();
        let fine = tmp.path().join("fine.bin");
        File::create(&fine)
            .unwrap()
            .set_len(MAX_ATTACHMENT)
            .unwrap();
        let reserved = tmp.path().join("named").join("State.JSON");
        std::fs::create_dir_all(reserved.parent().unwrap()).unwrap();
        std::fs::write(&reserved, b"{}").unwrap();
        for (file, want) in [
            (outside.clone(), "is a folder"),
            (junction.clone(), "is a link"),
            (big.clone(), "over the 50 MB"),
            (tmp.path().join("missing.txt"), "missing.txt"),
            (reserved.clone(), "the note folder uses"),
        ] {
            let err = note_with(
                &no_start(&env),
                &store,
                &scrubber(),
                "With a file.",
                Kind::Change,
                &[fine.clone(), file.clone()],
            )
            .err()
            .unwrap_or_else(|| panic!("{} was attached", file.display()));
            assert!(err.contains(want), "{want}: {err}");
            assert!(
                err.contains(&file.display().to_string()) || want == "the note folder uses",
                "{err}"
            );
            // Refused before anything was made.
            assert!(store.list().is_empty(), "{want}");
        }
        // Two files of one name.
        let twin = tmp.path().join("named").join("fine.bin");
        std::fs::write(&twin, b"y").unwrap();
        let err = check_attachments(&[fine.clone(), twin]).err().unwrap();
        assert!(err.contains("fine.bin"), "{err}");
        // 50 MB exactly is taken.
        assert_eq!(check_attachments(&[fine]).unwrap().len(), 1);
    }

    #[test] // spec: QA-097
    fn an_attachment_name_windows_would_change_is_refused() {
        // Windows drops a name's trailing dots and spaces, and `:` names a stream of a file:
        // each of these would become, or write into, one of the note folder's own names.
        let tmp = tempfile::tempdir().unwrap();
        let from = tmp.path().join("from");
        std::fs::create_dir_all(&from).unwrap();
        for name in [
            "replies.jsonl",
            "commit.json",
            "window-1.png",
            "run",
            "note.json",
        ] {
            std::fs::write(from.join(name), b"planted").unwrap();
        }
        std::fs::write(from.join("note.json:evil"), b"planted").unwrap();
        for name in [
            "replies.jsonl.",
            "replies.jsonl::$DATA",
            "commit.json ",
            "window-1.png.",
            "run.",
            "note.json:evil",
        ] {
            let err = check_attachments(&[from.join(name)])
                .err()
                .unwrap_or_else(|| panic!("{name:?} was taken"));
            assert!(
                err.contains("holds a `:` or ends in a dot or a space"),
                "{name:?}: {err}"
            );
        }
        // A plain name with dots inside is taken.
        std::fs::write(from.join("crash.2026.log"), b"x").unwrap();
        assert_eq!(
            check_attachments(&[from.join("crash.2026.log")])
                .unwrap()
                .len(),
            1
        );
    }

    #[test] // spec: QA-097
    fn lil_note_with_no_core() {
        let tmp = tempfile::tempdir().unwrap();
        let env = test_env(tmp.path());
        let store = Store::open(env.dev_notes_dir());
        let made = note_with(
            &no_start(&env),
            &store,
            &scrubber(),
            "Make the queue panel wider.",
            Kind::Change,
            &[],
        )
        .unwrap();
        // The note is made anyway, with no events, and says why.
        let why = made.no_events.unwrap();
        assert!(why.contains("not running"), "{why}");
        let (note, state) = read(&store, &made.id);
        assert_eq!(note["recent"]["events"], json!([]));
        assert_eq!(note["build"]["channel"], env.channel().to_string());
        assert_eq!(
            (state["state"].as_str(), state["by"].as_str()),
            (Some("queued"), Some("lil"))
        );
    }

    #[test] // spec: QA-097
    fn lil_note_takes_a_kind_and_repeated_attachments() {
        use clap::Parser as _;
        #[derive(clap::Parser)]
        struct Lil {
            #[command(subcommand)]
            command: super::super::UserCommand,
        }
        let parse = |args: &[&str]| Lil::try_parse_from(args).map(|l| l.command);
        match parse(&["lil", "note", "Make it so."]).unwrap() {
            super::super::UserCommand::Note { text, kind, attach } => {
                assert_eq!(text, "Make it so.");
                assert_eq!(kind, Kind::Change);
                assert!(attach.is_empty());
            }
            _ => panic!("not note"),
        }
        match parse(&[
            "lil",
            "note",
            "It broke.",
            "--kind",
            "broken",
            "--attach",
            "a.txt",
            "--attach",
            "b.log",
        ])
        .unwrap()
        {
            super::super::UserCommand::Note { kind, attach, .. } => {
                assert_eq!(kind, Kind::Broken);
                assert_eq!(attach, [PathBuf::from("a.txt"), PathBuf::from("b.log")]);
            }
            _ => panic!("not note"),
        }
        assert_eq!(parse_kind("idea"), Ok(Kind::Idea));
        for bad in ["huge", "Change", ""] {
            assert!(
                parse(&["lil", "note", "x", "--kind", bad]).is_err(),
                "{bad}"
            );
        }
        assert!(parse(&["lil", "note"]).is_err(), "the text is needed");
    }
}
