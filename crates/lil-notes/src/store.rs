//! The note store (QA-092, QA-094; Appendix K, "Note folder"): one folder per note under
//! `Env::dev_notes_dir()`, never in the repo, holding `note.json`, `state.json` and
//! `replies.jsonl`.
//!
//! `note.json` is written while the note is a draft and made read-only when it is sent; a later
//! save is refused with `notes.locked`. Every write of `note.json` and `state.json` replaces the
//! whole file atomically: a reader sees the old file or the new one, never part of one.
//!
//! The app, the worker and `lil dev notes mark` are separate processes, so every save, send,
//! reply and move holds the note's lock file, `note.lock`, for its whole read, check and write.

use std::fs::OpenOptions;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lil_platform::fs::{LockedFile, RetryClass};
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::note::{Kind, Note, NoteError, NoteId, Size, State, move_allowed};

const NOTE_JSON: &str = "note.json";
const STATE_JSON: &str = "state.json";
const REPLIES: &str = "replies.jsonl";
const LOCK: &str = "note.lock";

/// How long a save, send, reply or move waits for another process to let go of the note.
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// Who may be recorded as making a move (`state.json`'s `by`).
const MOVERS: [&str; 4] = ["app", "lil", "worker", "orchestrator"];

/// How long a replace waits out another program's handle on the file.
const SHARE_WAIT: Duration = Duration::from_secs(2);

/// `state.json`: where the note is now (Appendix K).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateRecord {
    pub state: State,
    /// The size now: `note.json`'s until the note becomes `escalated`, then `big` for good.
    pub size: Size,
    /// Who made the last move: `app`, `lil`, `worker` or `orchestrator`.
    pub by: String,
    /// When, RFC 3339 in UTC.
    pub utc: String,
    /// The orchestrator's link.
    pub link: Option<String>,
    /// A reason or detail in words, from the last move.
    pub detail: Option<String>,
    /// Whether "Resend with pictures masked" was used.
    pub masked: bool,
}

/// One note in [`Store::list`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub id: NoteId,
    pub app: String,
    pub kind: Kind,
    /// The size now, `state.json`'s.
    pub size: Size,
    pub state: State,
    pub created_utc: String,
}

/// One line of `replies.jsonl`.
#[derive(Serialize)]
struct Reply<'a> {
    utc: String,
    text: &'a str,
}

/// The note folders of one channel.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// The store in `dir`, `Env::dev_notes_dir()` outside tests. Nothing is made until a save.
    pub fn open(dir: PathBuf) -> Store {
        Store { dir }
    }

    /// The folder that holds the note folders.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn note_dir(&self, id: &NoteId) -> PathBuf {
        self.dir.join(id.as_str())
    }

    /// Writes a draft's `note.json`, and its `state.json` (`draft`, at the note's size) the first
    /// time. A sent note is refused with `notes.locked` and left as it was.
    pub fn save_draft(&self, note: &Note) -> Result<()> {
        let dir = self.note_dir(&note.id);
        let note_path = dir.join(NOTE_JSON);
        if note.sent_utc.is_some() {
            return Err(NoteError::Locked(note.id.clone()));
        }
        std::fs::create_dir_all(&dir).map_err(|e| NoteError::Io(dir.clone(), e))?;
        let _held = self.lock(&note.id)?;
        if self.is_locked(&note.id)? {
            return Err(NoteError::Locked(note.id.clone()));
        }
        write_json(&note_path, note)?;
        match self.read_state(&note.id) {
            Ok(mut record) => {
                // A draft's size may be flipped before it is sent; it is no move.
                if record.size != note.size {
                    record.size = note.size;
                    self.write_state(&note.id, &record)?;
                }
                Ok(())
            }
            Err(NoteError::NotFound(_)) => self.write_state(
                &note.id,
                &StateRecord {
                    state: State::Draft,
                    size: note.size,
                    by: mover_for(note).to_string(),
                    utc: now_utc(),
                    link: None,
                    detail: None,
                    masked: false,
                },
            ),
            Err(e) => Err(e),
        }
    }

    /// Sends a draft: stamps `sent_utc`, makes `note.json` read-only and moves the note to
    /// `queued`, as `lil` for a note `lil note` made and as `app` otherwise.
    pub fn send(&self, id: &NoteId) -> Result<()> {
        let _held = self.lock(id)?;
        let (mut note, _) = self.get(id)?;
        if self.is_locked(id)? {
            return Err(NoteError::Locked(id.clone()));
        }
        let note_path = self.note_dir(id).join(NOTE_JSON);
        note.sent_utc = Some(now_utc());
        write_json(&note_path, &note)?;
        lil_platform::fs::set_readonly(&note_path, true)
            .map_err(|e| NoteError::Io(note_path.clone(), e))?;
        self.move_to(id, State::Queued, mover_for(&note), None)
    }

    /// Appends a reply to `replies.jsonl`; `note.json` is never touched. A small note that is
    /// `proposed`, `failed`, `refused` or `interrupted` goes back to `queued`; in any other state
    /// the reply is only appended.
    pub fn reply(&self, id: &NoteId, text: &str) -> Result<()> {
        let _held = self.lock(id)?;
        let record = self.read_state(id)?;
        let path = self.note_dir(id).join(REPLIES);
        let mut line = serde_json::to_vec(&Reply {
            utc: now_utc(),
            text,
        })
        .map_err(|e| NoteError::Json(path.clone(), e))?;
        line.push(b'\n');
        let appended = (|| {
            let mut file = OpenOptions::new().append(true).create(true).open(&path)?;
            file.write_all(&line)?;
            lil_platform::fs::flush(&file)
        })();
        appended.map_err(|e| NoteError::Io(path, e))?;
        let reruns = matches!(
            record.state,
            State::Proposed | State::Failed | State::Refused | State::Interrupted
        );
        if record.size == Size::Small && reruns {
            self.move_to(id, State::Queued, "app", None)?;
        }
        Ok(())
    }

    /// Moves the note to `to` along the table of its size now (Appendix K, "States"), recording
    /// `by` and `detail`; a move into `escalated` makes the note big for good. Any other move is
    /// refused, naming both states, and `state.json` is left as it was. `link` and `masked` are
    /// kept.
    pub fn set_state(&self, id: &NoteId, to: State, by: &str, detail: Option<&str>) -> Result<()> {
        if !MOVERS.contains(&by) {
            return Err(NoteError::UnknownBy(by.to_string()));
        }
        let _held = self.lock(id)?;
        self.move_to(id, to, by, detail)
    }

    /// [`Store::set_state`]'s move, under a lock the caller holds.
    fn move_to(&self, id: &NoteId, to: State, by: &str, detail: Option<&str>) -> Result<()> {
        let mut record = self.read_state(id)?;
        if !move_allowed(record.size, record.state, to) {
            return Err(NoteError::Move {
                size: record.size,
                from: record.state,
                to,
            });
        }
        record.state = to;
        if to == State::Escalated {
            record.size = Size::Big;
        }
        record.by = by.to_string();
        record.utc = now_utc();
        record.detail = detail.map(str::to_string);
        self.write_state(id, &record)
    }

    /// Every note in the store, oldest first. A folder that isn't a readable note is passed
    /// over.
    pub fn list(&self) -> Vec<Summary> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut list: Vec<Summary> = entries
            .filter_map(|entry| {
                let name = entry.ok()?.file_name();
                let id = NoteId::parse(name.to_str()?).ok()?;
                let (note, record) = self.get(&id).ok()?;
                Some(Summary {
                    id,
                    app: note.app,
                    kind: note.kind,
                    size: record.size,
                    state: record.state,
                    created_utc: note.created_utc,
                })
            })
            .collect();
        list.sort_by(|a, b| (&a.created_utc, &a.id).cmp(&(&b.created_utc, &b.id)));
        list
    }

    /// The note and its state.
    pub fn get(&self, id: &NoteId) -> Result<(Note, StateRecord)> {
        let path = self.note_dir(id).join(NOTE_JSON);
        let bytes = read(id, &path)?;
        let note = Note::from_json(&bytes).map_err(|e| match e {
            NoteError::Json(_, e) => NoteError::Json(path.clone(), e),
            e => e,
        })?;
        if note.id != *id {
            return Err(NoteError::BadId(note.id.to_string()));
        }
        Ok((note, self.read_state(id)?))
    }

    /// Takes the note's lock, waiting up to [`LOCK_WAIT`] for another process to let go of it.
    /// Dropping the result lets go.
    fn lock(&self, id: &NoteId) -> Result<LockedFile> {
        let dir = self.note_dir(id);
        if !dir.is_dir() {
            return Err(NoteError::NotFound(id.clone()));
        }
        let path = dir.join(LOCK);
        let start = Instant::now();
        loop {
            match lil_platform::fs::try_lock_exclusive(&path) {
                Ok(Some(held)) => return Ok(held),
                Ok(None) => {}
                Err(e) if lil_platform::fs::classify(&e) == RetryClass::SharingViolation => {}
                Err(e) => return Err(NoteError::Io(path, e)),
            }
            if start.elapsed() >= LOCK_WAIT {
                let e = io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("note {id} is held by another program; gave up after 5 s"),
                );
                return Err(NoteError::Io(path, e));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Whether the note was sent: its `note.json` is read-only, or it has left `draft`.
    fn is_locked(&self, id: &NoteId) -> Result<bool> {
        let path = self.note_dir(id).join(NOTE_JSON);
        match std::fs::metadata(&path) {
            Ok(meta) if meta.permissions().readonly() => return Ok(true),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(NoteError::Io(path, e)),
        }
        match self.read_state(id) {
            Ok(record) => Ok(record.state != State::Draft),
            Err(NoteError::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn read_state(&self, id: &NoteId) -> Result<StateRecord> {
        let path = self.note_dir(id).join(STATE_JSON);
        let bytes = read(id, &path)?;
        serde_json::from_slice(&bytes).map_err(|e| NoteError::Json(path, e))
    }

    fn write_state(&self, id: &NoteId, record: &StateRecord) -> Result<()> {
        write_json(&self.note_dir(id).join(STATE_JSON), record)
    }
}

/// `lil` for a note `lil note` made, `app` for the rest.
fn mover_for(note: &Note) -> &'static str {
    if note.app == "lil" { "lil" } else { "app" }
}

fn now_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    lil_schema::time::rfc3339(i64::try_from(secs).unwrap_or(i64::MAX))
}

fn read(id: &NoteId, path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            NoteError::NotFound(id.clone())
        } else {
            NoteError::Io(path.to_path_buf(), e)
        }
    })
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut bytes =
        serde_json::to_vec_pretty(value).map_err(|e| NoteError::Json(path.to_path_buf(), e))?;
    bytes.push(b'\n');
    write_atomic(path, &bytes).map_err(|e| NoteError::Io(path.to_path_buf(), e))
}

/// Writes `bytes` to `path` through a new temporary file beside it, flushed to disk with
/// `lil_platform::fs::flush`, then renamed over `path` in one step, so a reader sees the old file
/// or the new one and the name is never missing. (`ReplaceFileW`, `lil_platform::fs::replace_file`,
/// leaves the name missing for a moment: `writes_are_atomic` caught it.) A failed write's
/// temporary file is removed.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path has no folder or file name",
        ));
    };
    let temp = dir.join(format!(".{}.tmp", name.to_string_lossy()));
    let written = (|| {
        // Made new, never written through whatever is already at the temporary name.
        remove_if_there(&temp)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        lil_platform::fs::flush(&file)?;
        drop(file);
        retry_shared(|| std::fs::rename(&temp, path))
    })();
    if written.is_err() {
        let _ = remove_if_there(&temp);
    }
    written
}

/// Retries `op` while another program's handle on the file blocks it (a reader that opened it
/// without delete sharing), for up to [`SHARE_WAIT`].
fn retry_shared(mut op: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let start = Instant::now();
    let mut pause = Duration::from_millis(10);
    loop {
        match op() {
            Err(e)
                if (e.kind() == io::ErrorKind::PermissionDenied
                    || lil_platform::fs::classify(&e) == RetryClass::SharingViolation)
                    && start.elapsed() + pause <= SHARE_WAIT =>
            {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::sample;
    use crate::{Kind, NoteError, Size, State};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn store() -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("dev-notes"));
        (tmp, store)
    }

    #[test] // spec: QA-094
    fn the_store_lives_in_local_data_not_the_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let env = lil_platform::Env::with_roots(
            lil_platform::Channel::Test("notes".into()),
            lil_platform::Roots {
                roaming: tmp.path().join("R"),
                local: tmp.path().join("L"),
                user_profile: tmp.path().join("U"),
            },
            "S-1-5-21-1-2-3-1001".to_string(),
        );
        let dir = env.dev_notes_dir();
        assert_eq!(dir, env.local_dir().join("dev-notes"));
        assert_eq!(
            dir,
            tmp.path()
                .join("L")
                .join("LILITH-test-notes")
                .join("dev-notes")
        );

        let store = Store::open(dir.clone());
        let note = sample(Kind::Change, Size::Small);
        store.save_draft(&note).unwrap();
        store.send(&note.id).unwrap();
        store.reply(&note.id, "and the icon too").unwrap();
        let folder = dir.join(note.id.as_str());
        for name in ["note.json", "state.json", "replies.jsonl"] {
            assert!(folder.join(name).is_file(), "{name}");
        }
        // The list reads the same folder, passing over anything that isn't a note.
        std::fs::create_dir_all(dir.join("n_0123456789ab")).unwrap();
        let list = store.list();
        assert_eq!(list.len(), 1);
        assert_eq!(
            (&list[0].id, list[0].kind, list[0].size, list[0].state),
            (&note.id, Kind::Change, Size::Small, State::Queued)
        );

        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .canonicalize()
            .unwrap();
        let folder = folder.canonicalize().unwrap();
        assert!(folder.starts_with(tmp.path().canonicalize().unwrap()));
        assert!(!folder.starts_with(&repo), "{}", folder.display());
    }

    #[test] // spec: QA-092
    fn a_sent_note_is_locked_and_a_save_is_refused_with_notes_locked() {
        let (_tmp, store) = store();
        let mut note = sample(Kind::Change, Size::Small);
        store.save_draft(&note).unwrap();
        // A draft can still be edited, its size flipped with it.
        note.text = "Make the label bold, and larger.".into();
        note.size = Size::Big;
        store.save_draft(&note).unwrap();
        let (got, record) = store.get(&note.id).unwrap();
        assert_eq!(got.text, note.text);
        assert_eq!((record.state, record.size), (State::Draft, Size::Big));
        assert_eq!(got.sent_utc, None);

        store.send(&note.id).unwrap();
        let note_json = store.dir().join(note.id.as_str()).join("note.json");
        assert!(
            std::fs::metadata(&note_json)
                .unwrap()
                .permissions()
                .readonly()
        );
        let before = std::fs::read(&note_json).unwrap();
        let (sent, record) = store.get(&note.id).unwrap();
        assert!(sent.sent_utc.is_some());
        assert_eq!((record.state, record.by.as_str()), (State::Queued, "app"));

        note.text = "Changed after sending".into();
        let err = store.save_draft(&note).unwrap_err();
        assert!(matches!(err, NoteError::Locked(_)), "{err}");
        assert_eq!(err.code(), Some("notes.locked"));
        assert!(err.to_string().contains("notes.locked"), "{err}");
        assert_eq!(std::fs::read(&note_json).unwrap(), before);
        // Sending twice is refused the same way.
        assert_eq!(
            store.send(&note.id).unwrap_err().code(),
            Some("notes.locked")
        );
        assert_eq!(std::fs::read(&note_json).unwrap(), before);

        // `lil note` sends its own notes: the move is recorded as `lil`'s.
        let mut by_lil = sample(Kind::Idea, Size::Big);
        by_lil.app = "lil".into();
        store.save_draft(&by_lil).unwrap();
        assert_eq!(store.get(&by_lil.id).unwrap().1.by, "lil");
        store.send(&by_lil.id).unwrap();
        assert_eq!(store.get(&by_lil.id).unwrap().1.by, "lil");
    }

    #[test] // spec: QA-092
    fn a_reply_appends_and_never_edits_note_json() {
        let (_tmp, store) = store();
        let note = sample(Kind::Change, Small);
        store.save_draft(&note).unwrap();
        store.send(&note.id).unwrap();
        store.set_state(&note.id, Running, "worker", None).unwrap();
        store
            .set_state(&note.id, Proposed, "worker", Some("2 files"))
            .unwrap();
        let folder = store.dir().join(note.id.as_str());
        let before = std::fs::read(folder.join("note.json")).unwrap();

        // A reply to a proposed small note sends it back to the queue.
        store.reply(&note.id, "Bolder, please.").unwrap();
        let record = store.get(&note.id).unwrap().1;
        assert_eq!((record.state, record.by.as_str()), (Queued, "app"));
        // In any other state it is only appended.
        store.reply(&note.id, "And keep the colour.").unwrap();
        assert_eq!(store.get(&note.id).unwrap().1.state, Queued);

        let lines: Vec<serde_json::Value> = std::fs::read_to_string(folder.join("replies.jsonl"))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["text"], "Bolder, please.");
        assert_eq!(lines[1]["text"], "And keep the colour.");
        assert!(lines.iter().all(|l| l["utc"].is_string()));
        assert_eq!(std::fs::read(folder.join("note.json")).unwrap(), before);

        // Failed, refused and interrupted small notes go back to the queue on a reply too.
        for side in [Failed, Refused, Interrupted] {
            store.set_state(&note.id, Running, "worker", None).unwrap();
            store.set_state(&note.id, side, "worker", None).unwrap();
            store.reply(&note.id, "Try again.").unwrap();
            assert_eq!(store.get(&note.id).unwrap().1.state, Queued, "{side}");
        }
        // A big note's state never changes on a reply.
        let big = sample(Kind::Idea, Big);
        store.save_draft(&big).unwrap();
        store.send(&big.id).unwrap();
        store
            .set_state(&big.id, Taken, "orchestrator", None)
            .unwrap();
        store.reply(&big.id, "Also the menu.").unwrap();
        assert_eq!(store.get(&big.id).unwrap().1.state, Taken);
        assert_eq!(std::fs::read(folder.join("note.json")).unwrap(), before);
    }

    use crate::note::Size::{Big, Small};
    use State::*;

    /// Appendix K's States, written out move by move: (size, from, to).
    const ALLOWED: &[(Size, State, State)] = &[
        (Small, Draft, Queued),
        (Small, Queued, Running),
        (Small, Running, Proposed),
        (Small, Running, Escalated),
        (Small, Running, Failed),
        (Small, Running, Refused),
        (Small, Running, WaitingQuota),
        (Small, Running, Interrupted),
        (Small, WaitingQuota, Running),
        (Small, Proposed, Approved),
        (Small, Proposed, Rejected),
        (Small, Proposed, Queued),
        (Small, Failed, Queued),
        (Small, Interrupted, Queued),
        (Small, Refused, Queued),
        (Small, Proposed, Escalated),
        (Small, Failed, Escalated),
        (Small, Refused, Escalated),
        (Small, Interrupted, Escalated),
        (Small, Approved, Landed),
        (Small, Approved, Escalated),
        (Small, Approved, Rejected),
        (Big, Draft, Queued),
        (Big, Queued, Taken),
        (Big, Escalated, Taken),
        (Big, Taken, WaitingOwner),
        (Big, Taken, Building),
        (Big, Taken, InReview),
        (Big, Taken, Landed),
        (Big, WaitingOwner, Building),
        (Big, WaitingOwner, InReview),
        (Big, WaitingOwner, Landed),
        (Big, Building, InReview),
        (Big, Building, Landed),
        (Big, InReview, Landed),
        (Big, InReview, Building),
        (Big, Queued, Rejected),
        (Big, Escalated, Rejected),
        (Big, Taken, Rejected),
        (Big, WaitingOwner, Rejected),
        (Big, Building, Rejected),
        (Big, InReview, Rejected),
    ];

    #[test] // spec: QA-092
    fn states_move_only_along_the_table() {
        let (_tmp, store) = store();
        let mut allowed_moves = 0;
        for size in [Small, Big] {
            let note = sample(Kind::Change, size);
            store.save_draft(&note).unwrap();
            let state_json = store.dir().join(note.id.as_str()).join("state.json");
            for from in State::ALL {
                for to in State::ALL {
                    let start = StateRecord {
                        state: from,
                        size,
                        by: "app".into(),
                        utc: "2026-12-14T00:00:00Z".into(),
                        link: Some("https://example.invalid/pr/1".into()),
                        detail: None,
                        masked: true,
                    };
                    store.write_state(&note.id, &start).unwrap();
                    let before = std::fs::read(&state_json).unwrap();
                    let expected = ALLOWED.contains(&(size, from, to));
                    match store.set_state(&note.id, to, "orchestrator", Some("why")) {
                        Ok(()) => {
                            assert!(expected, "{size} {from} -> {to} was allowed");
                            allowed_moves += 1;
                            let after = store.get(&note.id).unwrap().1;
                            assert_eq!(after.state, to);
                            let now = if to == Escalated { Big } else { size };
                            assert_eq!(after.size, now, "{size} {from} -> {to}");
                            assert_eq!(after.by, "orchestrator");
                            assert_eq!(after.detail.as_deref(), Some("why"));
                            assert_ne!(after.utc, start.utc);
                            assert_eq!(after.link, start.link);
                            assert!(after.masked);
                        }
                        Err(e) => {
                            assert!(!expected, "{size} {from} -> {to} was refused: {e}");
                            let msg = e.to_string();
                            assert!(
                                msg.contains(&format!("`{from}`"))
                                    && msg.contains(&format!("`{to}`")),
                                "{msg}"
                            );
                            assert_eq!(std::fs::read(&state_json).unwrap(), before);
                        }
                    }
                }
            }
        }
        assert_eq!(allowed_moves, ALLOWED.len());
        // `landed` and `rejected` are final, for both sizes.
        assert!(
            ALLOWED
                .iter()
                .all(|(_, from, _)| !matches!(from, Landed | Rejected))
        );
        // A small note that becomes big moves on along the big table.
        let note = sample(Kind::Change, Small);
        store.save_draft(&note).unwrap();
        store.send(&note.id).unwrap();
        store.set_state(&note.id, Running, "worker", None).unwrap();
        store
            .set_state(&note.id, Escalated, "worker", Some("4 files"))
            .unwrap();
        assert!(store.set_state(&note.id, Running, "worker", None).is_err());
        store
            .set_state(&note.id, Taken, "orchestrator", None)
            .unwrap();
        let (sent, record) = store.get(&note.id).unwrap();
        assert_eq!((record.state, record.size), (Taken, Big));
        // note.json keeps the size as sent.
        assert_eq!(sent.size, Small);
        // Only the four movers of Appendix K are recorded.
        assert!(
            store
                .set_state(&note.id, Building, "someone", None)
                .is_err()
        );
    }

    #[test] // spec: QA-094
    fn writes_are_atomic() {
        let (_tmp, store) = store();
        let note = sample(Kind::Change, Small);
        store.save_draft(&note).unwrap();
        store.send(&note.id).unwrap();
        store.set_state(&note.id, Running, "worker", None).unwrap();
        let path = store.dir().join(note.id.as_str()).join("state.json");

        let stop = Arc::new(AtomicBool::new(false));
        let reader = {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut reads = 0u32;
                while !stop.load(Ordering::Relaxed) {
                    let bytes = std::fs::read(&path)
                        .unwrap_or_else(|e| panic!("state.json could not be read: {e}"));
                    let record: StateRecord = serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                        panic!(
                            "a partial state.json ({e}): {}",
                            String::from_utf8_lossy(&bytes)
                        )
                    });
                    assert!(matches!(record.state, Running | WaitingQuota));
                    reads += 1;
                }
                reads
            })
        };
        // The two states' files differ in length, so a torn read can't parse.
        let long = "the plan limit was reached; ".repeat(200);
        for _ in 0..200 {
            store
                .set_state(&note.id, WaitingQuota, "worker", Some(&long))
                .unwrap();
            store.set_state(&note.id, Running, "worker", None).unwrap();
        }
        stop.store(true, Ordering::Relaxed);
        let reads = reader.join().expect("the reader saw a partial state.json");
        assert!(reads > 0);
        // No temporary file is left beside it.
        let mut names: Vec<String> = std::fs::read_dir(store.dir().join(note.id.as_str()))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["note.json", "note.lock", "state.json"]);
    }

    #[test] // spec: QA-092
    fn moves_from_two_processes_never_both_win() {
        let (tmp, first) = store();
        // A second store on the same folder stands for another process (the worker, `mark`).
        let second = Store::open(tmp.path().join("dev-notes"));
        let note = sample(Kind::Change, Small);
        first.save_draft(&note).unwrap();
        let running = StateRecord {
            state: Running,
            size: Small,
            by: "worker".into(),
            utc: "2026-12-14T00:00:00Z".into(),
            link: None,
            detail: None,
            masked: false,
        };
        for _ in 0..50 {
            first.write_state(&note.id, &running).unwrap();
            let start = Arc::new(std::sync::Barrier::new(2));
            // From `running` either move is allowed, and neither leads on to the other.
            let racers: Vec<_> = [(first.clone(), Proposed), (second.clone(), Failed)]
                .into_iter()
                .map(|(store, to)| {
                    let (start, id) = (Arc::clone(&start), note.id.clone());
                    std::thread::spawn(move || {
                        start.wait();
                        (to, store.set_state(&id, to, "worker", None))
                    })
                })
                .collect();
            let results: Vec<(State, Result<()>)> =
                racers.into_iter().map(|r| r.join().unwrap()).collect();
            let winners: Vec<State> = results
                .iter()
                .filter(|(_, r)| r.is_ok())
                .map(|(to, _)| *to)
                .collect();
            assert_eq!(winners.len(), 1, "{results:?}");
            let loser = results.iter().find(|(_, r)| r.is_err()).unwrap();
            assert!(
                matches!(loser.1, Err(NoteError::Move { from, .. }) if from == winners[0]),
                "{results:?}"
            );
            assert_eq!(first.get(&note.id).unwrap().1.state, winners[0]);
        }
    }
}
