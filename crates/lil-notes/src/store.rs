//! The note store (QA-092, QA-094; Appendix K, "Note folder"): one folder per note under
//! `Env::dev_notes_dir()`, never in the repo, holding `note.json`, `state.json` and
//! `replies.jsonl`.
//!
//! `note.json` is written while the note is a draft and made read-only when it is sent; a later
//! save is refused with `notes.locked`. Every write of `note.json` and `state.json` replaces the
//! whole file: a reader that opens it gets the old file or the new one, never part of one. The
//! name itself may be missing for a moment, so a read without the note's lock tries again.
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
use crate::note::{
    Kind, NOTE_RESTORED, Note, NoteError, NoteId, Size, State, app_may_move, may_move, move_allowed,
};
use crate::runner::RunnerPaths;

const NOTE_JSON: &str = "note.json";
const STATE_JSON: &str = "state.json";
const REPLIES: &str = "replies.jsonl";
const LOCK: &str = "note.lock";
/// The commit the runner proposed for a small note (`note/<id>`'s, when it became `proposed`).
const COMMIT_JSON: &str = "commit.json";

/// The record of a note's checks, relative to its folder ([`crate::checks::CHECKS_JSON`]).
const RUN_CHECKS_JSON: &str = "run/checks.json";

/// The files of a note the runner records at a run's start, for every note but the running
/// one, and puts back when a run changed them: a request for checks among them, so no run can
/// ask for another note's.
pub(crate) const NOTE_FILES: [&str; 4] = [STATE_JSON, NOTE_JSON, COMMIT_JSON, RUN_CHECKS_JSON];

/// How long a save, send, reply or move waits for another process to let go of the note.
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// Who may be recorded as making a move (`state.json`'s `by`).
const MOVERS: [&str; 4] = ["app", "lil", "worker", "orchestrator"];

/// How long a replace waits out another program's handle on the file.
const SHARE_WAIT: Duration = Duration::from_secs(2);

/// How long a read without the note's lock waits out a replace of the file.
const REPLACED_READ_WAIT: Duration = Duration::from_millis(100);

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
    /// The other notes its last run changed and the runner put back, so a move made during
    /// that run has to be made again: the [`NOTE_RESTORED`] lines of its `run/log.jsonl`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub restored: Vec<NoteId>,
}

/// One line of `replies.jsonl`, as [`Store::replies`] reads it back.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReplyLine {
    pub utc: String,
    pub text: String,
}

/// One line of `replies.jsonl`.
#[derive(Serialize)]
struct Reply<'a> {
    utc: String,
    text: &'a str,
}

/// A note and where it is now.
type Got = (Note, StateRecord);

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

    /// The note's folder: the runner writes `note.md` and `run/` there.
    pub fn note_dir(&self, id: &NoteId) -> PathBuf {
        self.dir.join(id.as_str())
    }

    /// The note's replies, oldest first; none when it has no `replies.jsonl`. A line that isn't
    /// a reply is passed over.
    pub fn replies(&self, id: &NoteId) -> Result<Vec<ReplyLine>> {
        let path = self.note_dir(id).join(REPLIES);
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(text
                .lines()
                .filter_map(|line| serde_json::from_str(line).ok())
                .collect()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(NoteError::Io(path, e)),
        }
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
    /// `queued`, as `lil` for a note `lil note` made and as `app` otherwise, when the move is
    /// theirs ([`may_move`]; else [`NoteError::NotTheirMove`], and nothing changes). It is the
    /// only way out of `draft`. A send that stopped after `note.json` was made read-only is
    /// finished.
    pub fn send(&self, id: &NoteId) -> Result<()> {
        let _held = self.lock(id)?;
        // Nobody replaces a file while the lock is held: one read is enough.
        let (mut note, record) = self.get_waiting(id, &|_| false)?;
        if record.state != State::Draft {
            return Err(NoteError::Locked(id.clone()));
        }
        let by = mover_for(&note);
        if !may_move(by, record.size, State::Draft, State::Queued) {
            return Err(NoteError::NotTheirMove {
                by: by.to_string(),
                size: record.size,
                from: State::Draft,
                to: State::Queued,
            });
        }
        let note_path = self.note_dir(id).join(NOTE_JSON);
        if !read_only(&note_path)? {
            note.sent_utc = Some(now_utc());
            write_json(&note_path, &note)?;
            lil_platform::fs::set_readonly(&note_path, true)
                .map_err(|e| NoteError::Io(note_path.clone(), e))?;
        }
        self.move_to(id, State::Queued, by, None)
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
        // "Reply" is the owner's move back to `queued` where the app may make it.
        if app_may_move(record.size, record.state, State::Queued) && record.state != State::Draft {
            self.move_to(id, State::Queued, "app", None)?;
        }
        Ok(())
    }

    /// Moves the note to `to` along the table of its size now (Appendix K, "States"), recording
    /// `by` and `detail`; a move into `escalated` makes the note big for good. Any other move is
    /// refused, naming both states, and `state.json` is left as it was. `link` and `masked` are
    /// kept. A draft is refused with [`NoteError::NotSent`]: only [`Store::send`] moves it out of
    /// `draft`.
    pub fn set_state(&self, id: &NoteId, to: State, by: &str, detail: Option<&str>) -> Result<()> {
        self.set_state_checked(id, to, by, detail, |_| Ok(()))
    }

    /// [`Store::set_state`], with `check` run on the note's state first under the same hold of
    /// its lock: the move is made only when `check` returns `Ok`, and no other move can come in
    /// between. A refusal from `check` is returned as it is, and nothing changes.
    pub fn set_state_checked(
        &self,
        id: &NoteId,
        to: State,
        by: &str,
        detail: Option<&str>,
        check: impl FnOnce(&StateRecord) -> Result<()>,
    ) -> Result<()> {
        if !MOVERS.contains(&by) {
            return Err(NoteError::UnknownBy(by.to_string()));
        }
        let _held = self.lock(id)?;
        let record = self.read_state(id)?;
        if record.state == State::Draft {
            return Err(NoteError::NotSent(id.clone()));
        }
        check(&record)?;
        self.move_to(id, to, by, detail)
    }

    /// A move made as `by` (Appendix K, "Who makes each move"): [`Store::set_state`], refused
    /// first when the move isn't `by`'s ([`may_move`]), with [`NoteError::NotAppMove`] for the
    /// app and [`NoteError::NotTheirMove`] for the others. A refused move leaves `state.json`
    /// as it was. The app, the worker and `lil dev notes mark` move notes through it.
    pub fn move_as(&self, id: &NoteId, to: State, by: &str, detail: Option<&str>) -> Result<()> {
        self.set_state_checked(id, to, by, detail, |record| {
            let (size, from) = (record.size, record.state);
            if may_move(by, size, from, to) {
                Ok(())
            } else if by == "app" {
                Err(NoteError::NotAppMove { size, from, to })
            } else {
                Err(NoteError::NotTheirMove {
                    by: by.to_string(),
                    size,
                    from,
                    to,
                })
            }
        })
    }

    /// One of the owner's moves, made by the app ("Approve", "Reject", "Make it big"; Appendix
    /// K, "Who makes each move"): [`Store::set_state`] as `app`, refused with
    /// [`NoteError::NotAppMove`] when the move is the worker's or the orchestrator's. A refused
    /// move leaves `state.json` as it was.
    pub fn set_state_as_app(&self, id: &NoteId, to: State) -> Result<()> {
        self.move_as(id, to, "app", None)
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
    /// over; all of them together cost one short wait ([`Store::get_all`]).
    pub fn list(&self) -> Vec<Summary> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let ids = entries
            .filter_map(|entry| NoteId::parse(entry.ok()?.file_name().to_str()?).ok())
            .collect();
        let mut list: Vec<Summary> = self
            .get_all(ids, &wait_out_replace)
            .into_iter()
            .filter_map(|(id, got)| {
                let (note, record) = got.ok()?;
                let restored = self.restored(&id);
                Some(Summary {
                    id,
                    app: note.app,
                    kind: note.kind,
                    size: record.size,
                    state: record.state,
                    created_utc: note.created_utc,
                    restored,
                })
            })
            .collect();
        list.sort_by(|a, b| (&a.created_utc, &a.id).cmp(&(&b.created_utc, &b.id)));
        list
    }

    /// The notes named by the [`NOTE_RESTORED`] lines of the note's `run/log.jsonl`, in order.
    fn restored(&self, id: &NoteId) -> Vec<NoteId> {
        let log = self.note_dir(id).join("run").join("log.jsonl");
        let Ok(text) = std::fs::read_to_string(log) else {
            return Vec::new();
        };
        text.lines()
            .filter(|line| line.contains(NOTE_RESTORED))
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|line| line["type"] == NOTE_RESTORED)
            .filter_map(|line| NoteId::parse(line["id"].as_str()?).ok())
            .collect()
    }

    /// The note and its state, read without its lock: a file another process is replacing just
    /// then is read again ([`Store::get_all`]).
    pub fn get(&self, id: &NoteId) -> Result<(Note, StateRecord)> {
        self.get_waiting(id, &wait_out_replace)
    }

    /// [`Store::get`], with `wait` between two reads.
    fn get_waiting(&self, id: &NoteId, wait: &dyn Fn(Instant) -> bool) -> Result<Got> {
        let (_, got) = self
            .get_all(vec![id.clone()], wait)
            .pop()
            .expect("one note asked for, one answer");
        got
    }

    /// The notes `ids`, in no order. Those a file of which may be being replaced
    /// ([`Store::may_be_replaced`]) are all read again together until `wait`, given the time of
    /// the first look's end, says to stop, so notes that are broken for good cost one wait in all.
    fn get_all(
        &self,
        ids: Vec<NoteId>,
        wait: &dyn Fn(Instant) -> bool,
    ) -> Vec<(NoteId, Result<Got>)> {
        let mut done = Vec::new();
        let mut unread = ids;
        let mut start = None;
        loop {
            let (missing, read): (Vec<_>, Vec<_>) = unread
                .into_iter()
                .map(|id| {
                    let got = self.read_note(&id);
                    (id, got)
                })
                .partition(|(id, got)| self.may_be_replaced(id, got));
            done.extend(read);
            if missing.is_empty() || !wait(*start.get_or_insert_with(Instant::now)) {
                done.extend(missing);
                return done;
            }
            unread = missing.into_iter().map(|(id, _)| id).collect();
        }
    }

    /// Whether `got` may only say that another process is replacing a file of the note: "not
    /// found" or "access denied", with the note's folder there. The folder is never replaced, so a
    /// note without one is gone. `note.json` can't tell: its own name may be the one missing.
    fn may_be_replaced(&self, id: &NoteId, got: &Result<Got>) -> bool {
        let passing = match got {
            Err(NoteError::NotFound(_)) => true,
            Err(NoteError::Io(_, e)) => e.kind() == io::ErrorKind::PermissionDenied,
            _ => false,
        };
        passing && self.note_dir(id).is_dir()
    }

    /// The note and its state, each file read once.
    fn read_note(&self, id: &NoteId) -> Result<Got> {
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
    pub(crate) fn lock(&self, id: &NoteId) -> Result<LockedFile> {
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
                return Err(NoteError::LockTimeout(id.clone()));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Whether the note was sent: its `note.json` is read-only, or it has left `draft`.
    fn is_locked(&self, id: &NoteId) -> Result<bool> {
        if read_only(&self.note_dir(id).join(NOTE_JSON))? {
            return Ok(true);
        }
        match self.read_state(id) {
            Ok(record) => Ok(record.state != State::Draft),
            Err(NoteError::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Records `commit` as the one the runner proposed for the note, under the note's lock.
    pub(crate) fn set_commit(&self, id: &NoteId, commit: &str) -> Result<()> {
        let _held = self.lock(id)?;
        write_json(
            &self.note_dir(id).join(COMMIT_JSON),
            &serde_json::json!({ "commit": commit }),
        )
    }

    /// The commit the runner proposed for the note (`commit.json`), when it has one.
    pub fn commit(&self, id: &NoteId) -> Option<String> {
        let bytes = std::fs::read(self.note_dir(id).join(COMMIT_JSON)).ok()?;
        let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        value["commit"].as_str().map(str::to_string)
    }

    /// Records, in the runner's `build.json`, that its build folder holds its build of `commit`
    /// for the note, made at `built` (Unix seconds).
    pub(crate) fn record_build(&self, id: &NoteId, commit: &str, built: u64) -> Result<()> {
        write_json(
            &RunnerPaths::of(self.dir()).build_record,
            &serde_json::json!({ "note": id.as_str(), "commit": commit, "built": built }),
        )
    }

    /// Removes the runner's `build.json`: its build folder holds no note's build.
    pub(crate) fn clear_build(&self) -> Result<()> {
        let path = RunnerPaths::of(self.dir()).build_record;
        remove_if_there(&path).map_err(|e| NoteError::Io(path, e))
    }

    /// Whether the runner's build folder holds its build of the note: `build.json` names the
    /// note and the commit in its `commit.json`. "Try this build" starts only such a build.
    pub fn build_holds(&self, id: &NoteId) -> bool {
        let Some(record) = std::fs::read(RunnerPaths::of(self.dir()).build_record)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        else {
            return false;
        };
        record["note"].as_str() == Some(id.as_str())
            && record["commit"]
                .as_str()
                .is_some_and(|built| self.commit(id).as_deref() == Some(built))
    }

    /// Puts the note's file `name` (one of [`NOTE_FILES`]) back to `bytes`, or removes it when
    /// it had none (`None`), under the note's lock: the runner undoes a change another process
    /// made while a run went. It is read-only again when `was_read_only`.
    pub(crate) fn put_back(
        &self,
        id: &NoteId,
        name: &str,
        bytes: Option<&[u8]>,
        was_read_only: bool,
    ) -> Result<()> {
        let _held = self.lock(id)?;
        let path = self.note_dir(id).join(name);
        let io = |e| NoteError::Io(path.clone(), e);
        if read_only(&path)? {
            lil_platform::fs::set_readonly(&path, false).map_err(io)?;
        }
        let Some(bytes) = bytes else {
            return remove_if_there(&path).map_err(io);
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        write_atomic(&path, bytes).map_err(io)?;
        if was_read_only {
            lil_platform::fs::set_readonly(&path, true).map_err(io)?;
        }
        Ok(())
    }

    /// `state.json`, read once: a missing file is "not found" at once, as a new draft's is under
    /// the note's lock.
    pub(crate) fn read_state(&self, id: &NoteId) -> Result<StateRecord> {
        let path = self.note_dir(id).join(STATE_JSON);
        let bytes = read(id, &path)?;
        serde_json::from_slice(&bytes).map_err(|e| NoteError::Json(path, e))
    }

    fn write_state(&self, id: &NoteId, record: &StateRecord) -> Result<()> {
        write_json(&self.note_dir(id).join(STATE_JSON), record)
    }
}

impl Store {
    /// "Resend with pictures masked" (QA-093; Appendix K): a small note that ended `refused`
    /// goes back to `queued` with `state.json`'s `masked` set, so the runner gives the model the
    /// `.masked.png` pictures. The caller writes those pictures first. Any other note is refused
    /// with the move it would make, and left as it was.
    pub fn resend_masked(&self, id: &NoteId) -> Result<()> {
        let _held = self.lock(id)?;
        let mut record = self.read_state(id)?;
        if record.state != State::Refused || !app_may_move(record.size, record.state, State::Queued)
        {
            return Err(NoteError::Move {
                size: record.size,
                from: record.state,
                to: State::Queued,
            });
        }
        record.state = State::Queued;
        record.masked = true;
        record.by = "app".to_string();
        record.utc = now_utc();
        record.detail = None;
        self.write_state(id, &record)
    }

    /// Sets `state.json`'s `link` to `link` (`lil dev notes mark --link`), under the note's
    /// lock; nothing else of `state.json` changes. The link is plain text: it is stored and
    /// shown as given, never opened.
    pub fn set_link(&self, id: &NoteId, link: &str) -> Result<()> {
        let _held = self.lock(id)?;
        let mut record = self.read_state(id)?;
        record.link = Some(link.to_string());
        self.write_state(id, &record)
    }

    /// Each note folder's id and the modification time of its `state.json` (`None` when it has
    /// none yet), for polling (P4e-R8): only a note whose time changed is read again. Nothing is
    /// opened but the folder, so no writer is ever kept waiting.
    pub fn state_stamps(&self) -> Vec<(NoteId, Option<SystemTime>)> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut stamps: Vec<(NoteId, Option<SystemTime>)> = entries
            .filter_map(|entry| {
                let id = NoteId::parse(entry.ok()?.file_name().to_str()?).ok()?;
                let modified = std::fs::metadata(self.note_dir(&id).join(STATE_JSON))
                    .and_then(|m| m.modified())
                    .ok();
                Some((id, modified))
            })
            .collect();
        stamps.sort();
        stamps
    }
}

/// Whether the file at `path` is read-only; `false` when there is none.
fn read_only(path: &Path) -> Result<bool> {
    match std::fs::metadata(path) {
        Ok(meta) => Ok(meta.permissions().readonly()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(NoteError::Io(path.to_path_buf(), e)),
    }
}

/// `lil` for a note `lil note` made, `app` for the rest.
fn mover_for(note: &Note) -> &'static str {
    if note.app == "lil" { "lil" } else { "app" }
}

/// Now, as RFC 3339 UTC: the store's clock, for a note's `created_utc`.
pub fn now_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    lil_schema::time::rfc3339(i64::try_from(secs).unwrap_or(i64::MAX))
}

/// Waits a little between two reads, without the note's lock, of a file another process may be
/// replacing. `false`, at once, when [`REPLACED_READ_WAIT`] has passed since `start`.
pub(crate) fn wait_out_replace(start: Instant) -> bool {
    let again = start.elapsed() < REPLACED_READ_WAIT;
    if again {
        std::thread::sleep(Duration::from_millis(5));
    }
    again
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

pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut bytes =
        serde_json::to_vec_pretty(value).map_err(|e| NoteError::Json(path.to_path_buf(), e))?;
    bytes.push(b'\n');
    write_atomic(path, &bytes).map_err(|e| NoteError::Io(path.to_path_buf(), e))
}

/// The temporary file's name [`write_atomic`] writes `name` through, beside it.
pub(crate) fn temp_name(name: &str) -> String {
    format!(".{name}.tmp")
}

/// Writes `bytes` to `path` through a new temporary file beside it, flushed to disk with
/// `lil_platform::fs::flush`, then renamed over `path`, so a reader that opens `path` gets the
/// old file or the new one, never part of one. The name can be missing for a moment (seen with
/// `ReplaceFileW` and with this rename): a read without the note's lock waits that out
/// ([`wait_out_replace`]). A failed write's temporary file is removed.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path has no folder or file name",
        ));
    };
    let temp = dir.join(temp_name(&name.to_string_lossy()));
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
        // Only `send` moves a draft out of `draft`: a plain move is refused, naming `send`,
        // and the note stays an editable draft.
        let err = store
            .set_state(&note.id, State::Queued, "app", None)
            .unwrap_err();
        assert!(matches!(err, NoteError::NotSent(_)), "{err}");
        assert!(err.to_string().contains("`send`"), "{err}");
        assert_eq!(store.get(&note.id).unwrap().1.state, State::Draft);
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

        // A send that stopped after making note.json read-only, before the move, is finished
        // by the next send.
        let mut halted = sample(Kind::Change, Size::Small);
        store.save_draft(&halted).unwrap();
        let halted_json = store.dir().join(halted.id.as_str()).join("note.json");
        halted.sent_utc = Some("2026-12-14T10:05:00Z".into());
        std::fs::write(&halted_json, serde_json::to_vec_pretty(&halted).unwrap()).unwrap();
        lil_platform::fs::set_readonly(&halted_json, true).unwrap();
        let frozen = std::fs::read(&halted_json).unwrap();
        assert_eq!(store.get(&halted.id).unwrap().1.state, State::Draft);
        let unsent = Note {
            sent_utc: None,
            ..halted.clone()
        };
        assert!(matches!(
            store.save_draft(&unsent),
            Err(NoteError::Locked(_))
        ));
        store.send(&halted.id).unwrap();
        let (sent, record) = store.get(&halted.id).unwrap();
        assert_eq!(record.state, State::Queued);
        assert_eq!(sent.sent_utc.as_deref(), Some("2026-12-14T10:05:00Z"));
        assert_eq!(std::fs::read(&halted_json).unwrap(), frozen);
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
                    // Out of `draft` only `send` moves a note (checked in
                    // `a_sent_note_is_locked_and_a_save_is_refused_with_notes_locked`).
                    let expected = ALLOWED.contains(&(size, from, to)) && from != Draft;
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
                            if from == Draft {
                                assert!(matches!(e, NoteError::NotSent(_)), "{msg}");
                                assert!(msg.contains("`send`"), "{msg}");
                            } else {
                                assert!(
                                    msg.contains(&format!("`{from}`"))
                                        && msg.contains(&format!("`{to}`")),
                                    "{msg}"
                                );
                            }
                            assert_eq!(std::fs::read(&state_json).unwrap(), before);
                        }
                    }
                }
            }
        }
        // Every allowed move but the two `draft → queued` rows, which are `send`'s.
        assert_eq!(allowed_moves, ALLOWED.len() - 2);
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

        let stop = Arc::new(AtomicBool::new(false));
        let reader = {
            let (stop, store, id) = (Arc::clone(&stop), store.clone(), note.id.clone());
            std::thread::spawn(move || {
                let mut reads = 0u32;
                while !stop.load(Ordering::Relaxed) {
                    // The store's own read: the name alone can be missing during a rename. Its
                    // wait is long here, so a busy PC fails nothing.
                    let (_, record) = store
                        .get_waiting(&id, &|start| {
                            std::thread::sleep(Duration::from_millis(1));
                            start.elapsed() < Duration::from_secs(30)
                        })
                        .unwrap_or_else(|e| panic!("a missing or partial state.json: {e}"));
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
        let reads = reader
            .join()
            .expect("the reader saw a missing or partial state.json");
        assert!(reads > 0);
        // No temporary file is left beside it.
        let mut names: Vec<String> = std::fs::read_dir(store.dir().join(note.id.as_str()))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["note.json", "note.lock", "state.json"]);
    }

    /// Another process's save can take the name away for a moment; a note that is gone stays
    /// "not found".
    #[test] // spec: QA-094
    fn a_state_file_missing_for_a_moment_is_read_again() {
        let (_tmp, store) = store();
        let note = sample(Kind::Change, Small);
        store.save_draft(&note).unwrap();
        let folder = store.note_dir(&note.id);
        let (state, aside) = (folder.join(STATE_JSON), folder.join("aside"));
        std::fs::rename(&state, &aside).unwrap();
        // The other process finishes its replace while the read waits, however long that takes.
        let got = store.get_waiting(&note.id, &|_| {
            std::fs::rename(&aside, &state).unwrap();
            true
        });
        assert_eq!(got.unwrap().1.state, Draft);

        // Gone for good, the state alone or the whole note.
        for name in [STATE_JSON, NOTE_JSON] {
            std::fs::remove_file(folder.join(name)).unwrap();
            let err = store.get(&note.id).unwrap_err();
            assert!(matches!(err, NoteError::NotFound(_)), "{name}: {err}");
        }
    }

    /// The name of `note.json` can be gone for the read and for whatever is looked at after it.
    #[test] // spec: QA-094
    fn a_note_file_missing_for_a_moment_is_read_again() {
        let (_tmp, store) = store();
        let note = sample(Kind::Change, Small);
        store.save_draft(&note).unwrap();
        let folder = store.note_dir(&note.id);
        let (file, aside) = (folder.join(NOTE_JSON), folder.join("aside"));
        std::fs::rename(&file, &aside).unwrap();
        // The other process finishes its replace while the read waits, however long that takes.
        let got = store.get_waiting(&note.id, &|_| {
            std::fs::rename(&aside, &file).unwrap();
            true
        });
        assert_eq!(got.unwrap().0.text, note.text);

        // A note whose folder is gone is waited for not at all.
        std::fs::remove_dir_all(&folder).unwrap();
        let err = store
            .get_waiting(&note.id, &|_| panic!("waited for a note that is gone"))
            .unwrap_err();
        assert!(matches!(err, NoteError::NotFound(_)), "{err}");
    }

    /// A list with several notes that can't be read waits once, not once for each.
    #[test] // spec: QA-094
    fn notes_missing_for_a_moment_are_waited_for_together() {
        let (_tmp, store) = store();
        let notes = [sample(Kind::Change, Small), sample(Kind::Change, Small)];
        let files = notes.each_ref().map(|note| {
            store.save_draft(note).unwrap();
            let file = store.note_dir(&note.id).join(NOTE_JSON);
            let aside = file.with_file_name("aside");
            std::fs::rename(&file, &aside).unwrap();
            (file, aside)
        });
        let waits = std::cell::Cell::new(0);
        let got = store.get_all(notes.iter().map(|n| n.id.clone()).collect(), &|_| {
            waits.set(waits.get() + 1);
            for (file, aside) in &files {
                std::fs::rename(aside, file).unwrap();
            }
            true
        });
        assert_eq!(waits.get(), 1);
        assert_eq!(got.len(), 2);
        assert!(got.iter().all(|(_, got)| got.is_ok()), "{got:?}");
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

    /// Runs `a` and `b` at once, each on its own thread, and returns both results.
    fn race<RA: Send + 'static, RB: Send + 'static>(
        a: impl FnOnce() -> RA + Send + 'static,
        b: impl FnOnce() -> RB + Send + 'static,
    ) -> (RA, RB) {
        let start = Arc::new(std::sync::Barrier::new(2));
        let (sa, sb) = (Arc::clone(&start), start);
        let ta = std::thread::spawn(move || {
            sa.wait();
            a()
        });
        let tb = std::thread::spawn(move || {
            sb.wait();
            b()
        });
        (ta.join().unwrap(), tb.join().unwrap())
    }

    #[test] // spec: QA-092
    fn a_reply_and_a_move_never_both_win() {
        let (tmp, first) = store();
        let second = Store::open(tmp.path().join("dev-notes"));
        let note = sample(Kind::Change, Small);
        first.save_draft(&note).unwrap();
        let proposed = StateRecord {
            state: Proposed,
            size: Small,
            by: "worker".into(),
            utc: "2026-12-14T00:00:00Z".into(),
            link: None,
            detail: None,
            masked: false,
        };
        let replies = tmp
            .path()
            .join("dev-notes")
            .join(note.id.as_str())
            .join("replies.jsonl");
        for round in 1..=50 {
            first.write_state(&note.id, &proposed).unwrap();
            // A reply sends a proposed note back to the queue; "Approve" moves it on.
            let (replied, approved) = race(
                {
                    let (store, id) = (first.clone(), note.id.clone());
                    move || store.reply(&id, "Again, bolder.")
                },
                {
                    let (store, id) = (second.clone(), note.id.clone());
                    move || store.set_state(&id, Approved, "app", None)
                },
            );
            replied.unwrap();
            let state = first.get(&note.id).unwrap().1.state;
            match approved {
                // The reply came second: appended only.
                Ok(()) => assert_eq!(state, Approved),
                // The reply came first: the note was queued, and approving it is refused.
                Err(e) => {
                    assert!(matches!(e, NoteError::Move { from: Queued, .. }), "{e}");
                    assert_eq!(state, Queued);
                }
            }
            let lines = std::fs::read_to_string(&replies).unwrap().lines().count();
            assert_eq!(lines, round);
        }
    }

    #[test] // spec: QA-092
    fn a_send_and_a_save_never_both_win() {
        let (tmp, first) = store();
        let second = Store::open(tmp.path().join("dev-notes"));
        for _ in 0..30 {
            let note = sample(Kind::Change, Small);
            first.save_draft(&note).unwrap();
            let edited = Note {
                text: "Edited while it was sent.".into(),
                ..note.clone()
            };
            let (sent, saved) = race(
                {
                    let (store, id) = (first.clone(), note.id.clone());
                    move || store.send(&id)
                },
                {
                    let (store, edited) = (second.clone(), edited.clone());
                    move || store.save_draft(&edited)
                },
            );
            sent.unwrap();
            let (got, record) = first.get(&note.id).unwrap();
            assert_eq!(record.state, Queued);
            assert!(got.sent_utc.is_some());
            let note_json = first.dir().join(note.id.as_str()).join("note.json");
            assert!(
                std::fs::metadata(&note_json)
                    .unwrap()
                    .permissions()
                    .readonly()
            );
            match saved {
                // The save came first, and the send sent what it saved.
                Ok(()) => assert_eq!(got.text, edited.text),
                // The save came second, and was refused with notes.locked.
                Err(e) => {
                    assert!(matches!(e, NoteError::Locked(_)), "{e}");
                    assert_eq!(got.text, note.text);
                }
            }
        }
    }

    #[test] // spec: QA-092
    fn a_held_lock_times_out_with_notes_lock_timeout() {
        let (tmp, store) = store();
        let note = sample(Kind::Change, Small);
        store.save_draft(&note).unwrap();
        let lock = store.dir().join(note.id.as_str()).join("note.lock");
        // Another program holds the note's lock.
        let held = lil_platform::fs::try_lock_exclusive(&lock)
            .unwrap()
            .unwrap();
        let started = Instant::now();
        let err = store.send(&note.id).unwrap_err();
        assert!(started.elapsed() >= LOCK_WAIT, "{:?}", started.elapsed());
        assert!(matches!(err, NoteError::LockTimeout(_)), "{err}");
        assert_eq!(err.code(), Some("notes.lock_timeout"));
        let msg = err.to_string();
        assert!(msg.contains(note.id.as_str()), "{msg}");
        // The message names the note, not a local folder.
        let folder = tmp.path().to_string_lossy().into_owned();
        assert!(!msg.contains(&folder), "{msg}");
        assert_eq!(store.get(&note.id).unwrap().1.state, Draft);
        drop(held);
        store.send(&note.id).unwrap();
        assert_eq!(store.get(&note.id).unwrap().1.state, Queued);
    }

    #[test] // spec: QA-092
    fn state_json_has_appendix_k_names() {
        let (_tmp, store) = store();
        let note = sample(Kind::Change, Small);
        store.save_draft(&note).unwrap();
        store.send(&note.id).unwrap();
        let path = store.dir().join(note.id.as_str()).join("state.json");
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            ["state", "size", "by", "utc", "link", "detail", "masked"]
        );
        assert_eq!(v["state"], "queued");
        assert_eq!(v["size"], "small");
        assert_eq!(v["by"], "app");
        assert!(v["utc"].as_str().unwrap().ends_with('Z'));
        assert_eq!(v["link"], serde_json::Value::Null);
        assert_eq!(v["detail"], serde_json::Value::Null);
        assert_eq!(v["masked"], false);
        // The 16 state names, as Appendix K writes them.
        let names = [
            "draft",
            "queued",
            "running",
            "waiting_quota",
            "proposed",
            "approved",
            "landed",
            "rejected",
            "escalated",
            "interrupted",
            "failed",
            "refused",
            "taken",
            "waiting_owner",
            "building",
            "in_review",
        ];
        for (state, name) in State::ALL.into_iter().zip(names) {
            assert_eq!(serde_json::to_value(state).unwrap(), name);
            assert_eq!(state.as_str(), name);
            assert_eq!(serde_json::from_value::<State>(name.into()).unwrap(), state);
        }
        assert_eq!(serde_json::to_value(Big).unwrap(), "big");
    }

    #[test] // spec: QA-093
    fn resend_masked_requeues_only_a_refused_note_and_sets_masked() {
        let (_tmp, store) = store();
        let note = sample(Kind::Change, Small);
        store.save_draft(&note).unwrap();
        // A draft or a queued note isn't refused: nothing changes.
        assert!(matches!(
            store.resend_masked(&note.id),
            Err(NoteError::Move { .. })
        ));
        store.send(&note.id).unwrap();
        store.set_state(&note.id, Running, "worker", None).unwrap();
        store
            .set_state(&note.id, Refused, "worker", Some("pictures"))
            .unwrap();
        let before = store.get(&note.id).unwrap().1;
        assert!(!before.masked);

        store.resend_masked(&note.id).unwrap();
        let after = store.get(&note.id).unwrap().1;
        assert_eq!(
            (
                after.state,
                after.by.as_str(),
                after.masked,
                after.detail.as_deref()
            ),
            (Queued, "app", true, None)
        );
        let err = store.resend_masked(&note.id).unwrap_err();
        assert!(matches!(err, NoteError::Move { from: Queued, .. }), "{err}");
        assert_eq!(store.get(&note.id).unwrap().1, after);
    }

    #[test] // spec: QA-092
    fn the_app_makes_only_the_owners_moves() {
        use Size::{Big, Small};
        use State::*;
        // Appendix K: "Send", "Approve", "Reject", "Reply", "Make it big" and "Resend with
        // pictures masked".
        let owners = [
            (Small, Draft, Queued),
            (Big, Draft, Queued),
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
        ];
        for size in [Small, Big] {
            for from in State::ALL {
                for to in State::ALL {
                    assert_eq!(
                        app_may_move(size, from, to),
                        owners.contains(&(size, from, to)),
                        "{size} {from} -> {to}"
                    );
                }
            }
        }
    }

    #[test] // spec: QA-092
    fn a_move_the_app_may_not_make_is_refused_and_leaves_the_note() {
        let (_tmp, store) = store();
        let state_bytes = |id: &NoteId| std::fs::read(store.note_dir(id).join(STATE_JSON)).unwrap();
        // "Make it big" on a running note is the worker's move.
        let small = sample(Kind::Change, Size::Small);
        store.save_draft(&small).unwrap();
        store.send(&small.id).unwrap();
        store
            .set_state(&small.id, State::Running, "worker", None)
            .unwrap();
        let before = state_bytes(&small.id);
        let err = store
            .set_state_as_app(&small.id, State::Escalated)
            .unwrap_err();
        assert!(matches!(err, NoteError::NotAppMove { .. }), "{err}");
        assert!(
            err.to_string().contains("worker's or the orchestrator's"),
            "{err}"
        );
        assert_eq!(state_bytes(&small.id), before);
        // Dropping a queued big note is the orchestrator's move.
        let big = sample(Kind::Change, Size::Big);
        store.save_draft(&big).unwrap();
        store.send(&big.id).unwrap();
        let before = state_bytes(&big.id);
        let err = store
            .set_state_as_app(&big.id, State::Rejected)
            .unwrap_err();
        assert!(matches!(err, NoteError::NotAppMove { .. }), "{err}");
        assert_eq!(state_bytes(&big.id), before);
        // "Approve" on a proposed note is the owner's.
        store
            .set_state(&small.id, State::Proposed, "worker", None)
            .unwrap();
        store.set_state_as_app(&small.id, State::Approved).unwrap();
        let after = store.get(&small.id).unwrap().1;
        assert_eq!((after.state, after.by.as_str()), (State::Approved, "app"));
    }

    #[test] // spec: QA-092
    fn state_stamps_name_every_note_and_change_with_a_move() {
        let (_tmp, store) = store();
        assert!(store.state_stamps().is_empty());
        let note = sample(Kind::Change, Small);
        store.save_draft(&note).unwrap();
        std::fs::create_dir_all(store.dir().join("n_0123456789ab")).unwrap();
        let first = store.state_stamps();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].0, note.id);
        let t0 = first[0].1.expect("state.json's time");
        // A reply to a draft leaves state.json alone; a move writes it again.
        std::thread::sleep(Duration::from_millis(30));
        store.reply(&note.id, "and the icon").unwrap();
        assert_eq!(store.state_stamps()[0].1, Some(t0));
        store.send(&note.id).unwrap();
        assert_ne!(store.state_stamps()[0].1, Some(t0));
    }

    #[test] // spec: QA-095
    fn a_build_holds_only_for_the_note_and_commit_it_names() {
        let (_tmp, store) = store();
        let note = sample(Kind::Change, Size::Small);
        let other = sample(Kind::Change, Size::Small);
        for n in [&note, &other] {
            store.save_draft(n).unwrap();
            store.send(&n.id).unwrap();
        }
        let id = &note.id;
        std::fs::create_dir_all(store.dir().join("runner")).unwrap();
        // No record, or a record without a recorded commit: nothing holds.
        assert!(!store.build_holds(id));
        store.record_build(id, "abc1234", 7).unwrap();
        assert!(!store.build_holds(id));
        store.set_commit(id, "abc1234").unwrap();
        assert!(store.build_holds(id));
        assert!(!store.build_holds(&other.id));
        // The note's recorded commit moved on: the build is of an older one.
        store.set_commit(id, "def5678").unwrap();
        assert!(!store.build_holds(id));
        store.set_commit(id, "abc1234").unwrap();
        // Another note's commit is never enough.
        store.set_commit(&other.id, "abc1234").unwrap();
        assert!(!store.build_holds(&other.id));
        // A record that isn't JSON holds nothing.
        std::fs::write(store.dir().join("runner").join("build.json"), "{").unwrap();
        assert!(!store.build_holds(id));
        store.record_build(id, "abc1234", 7).unwrap();
        assert!(store.build_holds(id));
        store.clear_build().unwrap();
        assert!(!store.build_holds(id));
        // Clearing what isn't there is fine.
        store.clear_build().unwrap();
    }

    #[test] // spec: QA-095
    fn who_makes_each_move_is_one_table() {
        use Size::{Big, Small};
        use State::*;
        // Appendix K, "Who makes each move": the worker makes `queued → running`, every move
        // out of `running` and `waiting_quota`, and `proposed → escalated` when its re-check
        // after "Run checks" refuses (P4e-R13); `lil note` its own `draft → queued`; the
        // orchestrator the big table's moves but `draft → queued`, `approved → landed`, and
        // `approved → escalated` or `rejected`.
        let worker = |size: Size, from: State, to: State| {
            size == Small
                && (matches!(from, Queued | Running | WaitingQuota)
                    || (from, to) == (Proposed, Escalated))
                && move_allowed(size, from, to)
        };
        let lil = |size: Size, from: State, to: State| (size, from, to) == (Big, Draft, Queued);
        let orchestrator = |size: Size, from: State, to: State| {
            (from == Approved
                && matches!(to, Landed | Escalated | Rejected)
                && move_allowed(size, from, to))
                || (size == Big && from != Draft && move_allowed(size, from, to))
        };
        for size in [Small, Big] {
            for from in State::ALL {
                for to in State::ALL {
                    let all = [
                        ("worker", worker(size, from, to)),
                        ("lil", lil(size, from, to)),
                        ("orchestrator", orchestrator(size, from, to)),
                        ("app", app_may_move(size, from, to)),
                    ];
                    for (by, expected) in all {
                        assert_eq!(
                            may_move(by, size, from, to),
                            expected,
                            "{by}: {size} {from} -> {to}"
                        );
                    }
                    // Every move of the states table is someone's, and no one makes another.
                    assert_eq!(
                        all.iter().any(|(_, may)| *may),
                        move_allowed(size, from, to),
                        "{size} {from} -> {to}"
                    );
                }
            }
        }
        assert!(!may_move("someone", Small, Queued, Running));
    }

    #[test] // spec: QA-095
    fn a_move_as_one_mover_is_refused_when_it_is_anothers_and_leaves_the_note() {
        let (_tmp, store) = store();
        let state_bytes = |id: &NoteId| std::fs::read(store.note_dir(id).join(STATE_JSON)).unwrap();
        let note = sample(Kind::Change, Size::Small);
        store.save_draft(&note).unwrap();
        store.send(&note.id).unwrap();
        let id = &note.id;
        // The orchestrator doesn't start a run, and the worker doesn't approve.
        let before = state_bytes(id);
        let err = store
            .move_as(id, State::Running, "orchestrator", None)
            .unwrap_err();
        assert!(matches!(err, NoteError::NotTheirMove { .. }), "{err}");
        assert!(err.to_string().contains("can't move"), "{err}");
        assert_eq!(state_bytes(id), before);
        store.move_as(id, State::Running, "worker", None).unwrap();
        store
            .move_as(id, State::Proposed, "worker", Some("1 file"))
            .unwrap();
        let before = state_bytes(id);
        let err = store
            .move_as(id, State::Approved, "worker", None)
            .unwrap_err();
        assert!(matches!(err, NoteError::NotTheirMove { .. }), "{err}");
        assert_eq!(state_bytes(id), before);
        // The app's refusal keeps its own error.
        store.move_as(id, State::Approved, "app", None).unwrap();
        let err = store.move_as(id, State::Landed, "app", None).unwrap_err();
        assert!(matches!(err, NoteError::NotAppMove { .. }), "{err}");
        store
            .move_as(id, State::Landed, "orchestrator", None)
            .unwrap();
        let after = store.get(id).unwrap().1;
        assert_eq!(
            (after.state, after.by.as_str()),
            (State::Landed, "orchestrator")
        );
    }
}
