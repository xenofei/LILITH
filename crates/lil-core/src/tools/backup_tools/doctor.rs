//! `workspace.doctor`'s backup checks (OPS-103; Appendix L "`lil doctor`'s backup checks"): all of
//! them after the workspace's ([`Backups::doctor_checks`]), and each alone for Diagnostics
//! ([`Backups::doctor_check`]). They report; nothing here changes a record or a drive, but opening
//! a drive's backups may write restic's cache and, on the drive, its lock files.

use lil_platform::volume::Volume;

use super::{Backups, blocking, restic_error};
use crate::backup::drive::{self, Found, Missing};
use crate::backup::pin;
use crate::backup::records::{self, LastBackup, Record};
use crate::backup::restic::{self, RepoAddr};
use crate::backup::run;
use crate::backup::secret::entry;
use crate::backup::status;
use crate::state::StateError;

/// A failure's message inside a `lil doctor` line: its plain line ([`run::plain`]; restic's
/// text is never in a doctor line), with no full stop, as the line goes on after it.
fn doctor_words(message: &str) -> String {
    run::plain(message).trim_end_matches('.').to_string()
}

/// One backup check's result.
pub(crate) struct DoctorLine {
    pub(crate) id: String,
    /// The state it prints, in `lil doctor` and alone.
    pub(crate) state: &'static str,
    /// The state its finding takes it for (Appendix M "Diagnostics checks"): `state`, but for
    /// what another check tells of ([`Backups::drive_line`]) or its finding doesn't.
    pub(crate) taken_as: &'static str,
    pub(crate) detail: String,
}

impl DoctorLine {
    fn new(id: &str, state: &'static str, detail: impl Into<String>) -> DoctorLine {
        DoctorLine {
            id: id.to_string(),
            state,
            taken_as: state,
            detail: detail.into(),
        }
    }
}

/// The ids of the drives' checks: this, then the destination's id.
pub(crate) const DRIVE_CHECK: &str = "backup.drive.";

/// `backup.drive.<id>` of a drive whose entry in `suite.toml` isn't valid.
fn entry_damaged(id: &str) -> DoctorLine {
    DoctorLine::new(
        &format!("{DRIVE_CHECK}{id}"),
        "skipped",
        "a backup drive wasn't checked: its entry in suite.toml isn't valid; skipped",
    )
}

/// `backup.destinations` with no destination. The list was read, which is all its finding tells of.
fn no_drive_yet() -> DoctorLine {
    let detail = "backups: no backup drive yet; add one in the Backups panel";
    DoctorLine {
        taken_as: "ok",
        ..DoctorLine::new("backup.destinations", "warning", detail)
    }
}

/// `backup.destinations` when the list of them can't be read.
fn destinations_unread(why: &records::Unreadable) -> DoctorLine {
    let detail = format!("backups: {}", why.words());
    DoctorLine::new("backup.destinations", "problem", detail)
}

/// `lil doctor`'s line for a drive whose password here doesn't open its backups.
const DOCTOR_WRONG_PASSWORD: &str =
    "the password on this PC doesn't open its backups; run lil backup reconnect";
/// `lil doctor`'s words, after a drive's label and after "last backup:", when the record of a
/// destination's backups can't be read from the state database (Appendix L).
const DOCTOR_HISTORY_UNREAD: &str = "LILITH's record of its backups can't be read";

impl Backups {
    /// The backup drives `suite.toml` lists, by destination id (`backup.drive.<id>`), one whose
    /// entry there isn't valid too, or `None` when the list of them can't be read.
    pub(crate) fn doctor_drives(&self) -> Option<Vec<String>> {
        let (records, damaged) = records::read_all(&self.env).ok()?;
        let shown = self.visible(records).into_iter().map(|(r, _)| r.id);
        Some(shown.chain(damaged).collect())
    }

    /// `lil doctor`'s backup checks (Appendix L "`lil doctor`'s backup checks"): `backup.restic`,
    /// then `backup.destinations` when there is no destination, one
    /// `backup.drive.<destination id>` per destination, the damaged entries last, and
    /// `backup.age`, the newest backup of `workspace` (the doctor's) on any of them. A drive's
    /// repository is opened with `snapshots` (its operation open, a stale lock unlocked once),
    /// except while a run or restore is out. No path is in any detail.
    pub(crate) async fn doctor_checks(&self, workspace: &str) -> Vec<DoctorLine> {
        let mut checks = vec![self.restic_check().await];
        let (shown, damaged) = match records::read_all(&self.env) {
            Ok((records, damaged)) => (self.visible(records), damaged),
            Err(why) => {
                checks.push(destinations_unread(&why));
                return checks;
            }
        };
        if shown.is_empty() && damaged.is_empty() {
            checks.push(no_drive_yet());
        }
        let volumes = self.volumes().await;
        let mut history = Vec::new();
        for (record, checking) in shown {
            let learned = self.learned_of(&record).await;
            history.push((record.id.clone(), learned.is_some()));
            checks.push(
                self.drive_line(&record, checking, learned.as_ref(), &volumes)
                    .await,
            );
        }
        checks.extend(damaged.iter().map(|id| entry_damaged(id)));
        checks.push(self.age_check(workspace, history, &damaged).await);
        checks
    }

    /// The backup check `id` alone (`diagnostics.check_run`, or by itself), which opens no other
    /// drive; `default` is the default workspace, whose newest backup `backup.age` is about.
    /// `backup.destinations`, which `workspace.doctor` leaves out while there is
    /// a drive, is `ok` then, saying so; the check of a drive that isn't listed, or whose entry
    /// isn't valid, looks at nothing, so it is `skipped`.
    pub(crate) async fn doctor_check(&self, id: &str, default: Option<&str>) -> DoctorLine {
        if id == "backup.restic" {
            return self.restic_check().await;
        }
        let line = |state, detail: &str| DoctorLine::new(id, state, detail);
        let (shown, damaged) = match records::read_all(&self.env) {
            Ok((records, damaged)) => (self.visible(records), damaged),
            Err(why) if id == "backup.destinations" => return destinations_unread(&why),
            Err(why) => {
                let why = why.words();
                return line("skipped", &format!("this wasn't checked: {why}; skipped"));
            }
        };
        if id == "backup.destinations" {
            return match shown.is_empty() && damaged.is_empty() {
                true => no_drive_yet(),
                false => line("ok", "backups: the list of backup drives can be read"),
            };
        }
        if let ("backup.age", Some(workspace)) = (id, default) {
            let mut history = Vec::new();
            for (record, _) in shown {
                let read = self.learned_of(&record).await.is_some();
                history.push((record.id, read));
            }
            return self.age_check(workspace, history, &damaged).await;
        }
        let drive = id.strip_prefix(DRIVE_CHECK);
        if let Some(id) = damaged.iter().find(|d| drive == Some(d.as_str())) {
            return entry_damaged(id);
        }
        let Some((record, checking)) = shown.into_iter().find(|(r, _)| drive == Some(&r.id)) else {
            return line("skipped", "this backup drive was removed; skipped");
        };
        let learned = self.learned_of(&record).await;
        let volumes = self.volumes().await;
        let line = self
            .drive_line(&record, checking, learned.as_ref(), &volumes)
            .await;
        if learned.is_none() && default.is_none() {
            // `backup.age` is about no workspace then, so its finding can't tell it.
            return DoctorLine {
                taken_as: line.state,
                ..line
            };
        }
        line
    }

    /// `backup.restic`: the tool against its pin.
    async fn restic_check(&self) -> DoctorLine {
        let (exe, pin) = (self.setup.restic_exe.clone(), self.setup.restic_pin.clone());
        let version = pin.version.clone();
        let (state, found) = match blocking(move || pin::check(&exe, &pin)).await {
            pin::ExeState::Matches => ("ok", format!("restic {version}, matching its pin")),
            pin::ExeState::Missing => ("problem", pin::MISSING.to_string()),
            pin::ExeState::Mismatch => ("problem", pin::MISMATCH.to_string()),
            pin::ExeState::Unreadable => ("problem", pin::UNREADABLE.to_string()),
            pin::ExeState::Linked => ("problem", pin::LINKED.to_string()),
        };
        DoctorLine::new("backup.restic", state, format!("backup tool: {found}"))
    }

    /// What `record`'s runs learned; `None`, logged, when it can't be read.
    async fn learned_of(&self, record: &Record) -> Option<records::Learned> {
        let read = match self.fp.hit("backup.learned_read") {
            Ok(()) => records::learned(self.states.suite(), &record.id).await,
            Err(e) => Err(StateError::Io(e.to_string())),
        };
        read.map_err(|e| {
            tracing::warn!(destination = %record.id, kind = e.kind(), "what this backup drive's runs learned can't be read");
        })
        .ok()
    }

    /// `backup.drive.<destination id>`, with what its runs `learned`. `None`: that can't be read,
    /// for any drive, so `backup.age`'s finding alone tells it and the drive's stays as it is
    /// ([`Backups::doctor_check`] has the one exception).
    async fn drive_line(
        &self,
        record: &Record,
        checking: bool,
        learned: Option<&records::Learned>,
        volumes: &[Volume],
    ) -> DoctorLine {
        let (state, detail) = match learned {
            None => ("problem", DOCTOR_HISTORY_UNREAD.to_string()),
            Some(_) if checking => (
                "warning",
                "LILITH is checking this drive's backups".to_string(),
            ),
            Some(learned) => self.drive_check(record, learned, volumes).await,
        };
        let line = DoctorLine::new(
            &format!("{DRIVE_CHECK}{}", record.id),
            state,
            format!("backup drive {}: {detail}", record.label),
        );
        match learned {
            None => DoctorLine {
                taken_as: "skipped",
                ..line
            },
            Some(_) => line,
        }
    }

    /// `backup.age`: the newest backup of `workspace` on any of the drives of `history`, each
    /// with whether what its runs learned could be read, and of the `damaged` entries' drives.
    async fn age_check(
        &self,
        workspace: &str,
        history: Vec<(String, bool)>,
        damaged: &[String],
    ) -> DoctorLine {
        let mut last = LastBackup::None;
        let mut unread = false;
        let damaged = damaged.iter().map(|id| (id.clone(), true));
        for (id, read) in history.into_iter().chain(damaged) {
            if !read {
                unread = true;
                continue;
            }
            let ids = std::slice::from_ref(&id);
            match records::last_backup(self.states.suite(), ids, Some(workspace)).await {
                Ok(its) => last = last.max(its),
                Err(e) => {
                    tracing::warn!(destination = %id, kind = e.kind(), "this workspace's backups to the drive can't be read");
                    unread = true;
                }
            }
        }
        let now = self.now();
        let (state, found) = match last {
            _ if unread => ("problem", DOCTOR_HISTORY_UNREAD.to_string()),
            LastBackup::None => ("warning", "none yet".to_string()),
            LastBackup::NotKnown => (
                "warning",
                "not known, because a backup drive's entry in suite.toml isn't valid".to_string(),
            ),
            LastBackup::At(at) if now - at >= status::WARN_AFTER_SECS => (
                "warning",
                format!("{} days ago; back up now", (now - at) / 86_400),
            ),
            LastBackup::At(at) => ("ok", status::when(now - at)),
        };
        DoctorLine::new("backup.age", state, format!("last backup: {found}"))
    }

    /// One destination's doctor line, its state and the words after its label.
    async fn drive_check(
        &self,
        record: &Record,
        learned: &records::Learned,
        volumes: &[Volume],
    ) -> (&'static str, String) {
        let check_failed = || {
            let message = learned
                .check_message
                .as_deref()
                .or_else(|| learned.last_run.as_ref().and_then(|r| r.message.as_deref()))
                .map(doctor_words)
                .unwrap_or_default();
            (
                "problem",
                format!(
                    "its last check found a problem: {message}; back up again to check it again"
                ),
            )
        };
        let without_backups = || {
            (
                "problem",
                "connected, but its backups weren't found".to_string(),
            )
        };
        let found = drive::find(&record.drive(), volumes);
        if drive::backups_missing(&record.drive(), &found, volumes) {
            return without_backups();
        }
        let repo = match found {
            Found::Imposter => {
                return (
                    "problem",
                    "the drive that holds its backups isn't the one that was added, so nothing \
                     is written to it"
                        .to_string(),
                );
            }
            Found::Absent => return ("warning", "not connected".to_string()),
            Found::Here(repo) => repo,
        };
        if !matches!(self.shared.secrets.get(&entry(&record.id)), Ok(Some(_))) {
            return ("problem", DOCTOR_WRONG_PASSWORD.to_string());
        }
        if self.busy_now() {
            // Not looked at, so neither a problem nor a pass.
            let detail = if self.shared.lock.reconnecting() {
                "connected; its backups aren't opened while LILITH reconnects a backup drive"
            } else {
                "connected; its backups aren't opened while a backup or a restore runs"
            };
            return ("skipped", detail.to_string());
        }
        let operation = self.shared.operations.open(&record.id, None);
        let restic = self.probe(RepoAddr::Folder(repo), &record.id, &operation);
        let outcome = blocking(move || restic.run_unlocking(&["snapshots"], |_| {})).await;
        drop(operation);
        if outcome == restic::Outcome::NoRepo {
            let (facts, record) = (self.setup.facts.clone(), record.clone());
            match blocking(move || run::look(&facts, &record)).await {
                Missing::NoBackups => return without_backups(),
                Missing::Unopened => {
                    return (
                        "problem",
                        "connected, but its backups can't be opened: a file they need is missing"
                            .to_string(),
                    );
                }
                Missing::Away | Missing::Copied => {}
            }
        }
        match outcome {
            restic::Outcome::Ok => {}
            restic::Outcome::WrongPassword => {
                return ("problem", DOCTOR_WRONG_PASSWORD.to_string());
            }
            other => {
                let message = restic_error(other, &record.label, "")
                    .map(|e| doctor_words(&e.message))
                    .unwrap_or_default();
                return ("problem", format!("its backups can't be read: {message}"));
            }
        }
        if learned.check_failed {
            return check_failed();
        }
        let cleanup = learned.last_run.as_ref().filter(|r| {
            matches!(
                r.failed_step,
                Some(records::Step::Retention | records::Step::Prune)
            )
        });
        if let Some(run) = cleanup {
            return (
                "warning",
                format!(
                    "old backups couldn't be removed: {}",
                    doctor_words(run.message.as_deref().unwrap_or_default())
                ),
            );
        }
        ("ok", "connected, and its backups open".to_string())
    }
}
