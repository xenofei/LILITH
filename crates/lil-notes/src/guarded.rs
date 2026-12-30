//! The files of the other notes the runner guards during a model run ([`NOTE_FILES`]), read
//! without the notes' locks. The app or another process may be replacing one just then, and its
//! name is missing for a moment: that is neither a change nor an absent file.

use std::collections::BTreeMap;
use std::io::{self, Read as _};
use std::path::Path;
use std::time::Instant;

use crate::store::NOTE_FILES;
use crate::{NoteId, Store};

/// A guarded file that is there.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Guarded {
    /// Its bytes, and whether it is read-only.
    Read(Vec<u8>, bool),
    /// It couldn't be read, for this reason: what it holds, or held, isn't known.
    Unreadable(String),
}

impl Guarded {
    /// Its bytes, when they are known.
    pub(crate) fn bytes(&self) -> Option<&[u8]> {
        match self {
            Guarded::Read(bytes, _) => Some(bytes),
            Guarded::Unreadable(_) => None,
        }
    }
}

/// The guarded files that are there; an absent one has no entry.
pub(crate) type GuardedFiles = BTreeMap<(NoteId, &'static str), Guarded>;

impl Store {
    /// The guarded files of the notes `ids`. Those that can't be read at first are all read again
    /// together until `wait` says to stop ([`crate::store::wait_out_replace`]), so the files most
    /// notes don't have cost one short wait in all.
    pub(crate) fn guarded_files<'a>(
        &self,
        ids: impl Iterator<Item = &'a NoteId>,
        wait: &dyn Fn(Instant) -> bool,
    ) -> GuardedFiles {
        let start = Instant::now();
        let mut files = GuardedFiles::new();
        let mut unread: Vec<(NoteId, &'static str)> = ids
            .flat_map(|id| NOTE_FILES.map(|file| (id.clone(), file)))
            .collect();
        loop {
            let mut failed = Vec::new();
            for key in unread {
                match read_guarded(&self.note_dir(&key.0).join(key.1)) {
                    Ok(read) => {
                        files.insert(key, read);
                    }
                    Err(e) => failed.push((key, e)),
                }
            }
            if failed.is_empty() || !wait(start) {
                files.extend(
                    failed
                        .into_iter()
                        .filter(|(_, e)| e.kind() != io::ErrorKind::NotFound)
                        .map(|(key, e)| (key, Guarded::Unreadable(e.to_string()))),
                );
                return files;
            }
            unread = failed.into_iter().map(|(key, _)| key).collect();
        }
    }
}

/// The file as it is now: its bytes and whether it is read-only are of the one file opened.
fn read_guarded(path: &Path) -> io::Result<Guarded> {
    let mut file = std::fs::File::open(path)?;
    let read_only = file.metadata()?.permissions().readonly();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Guarded::Read(bytes, read_only))
}
