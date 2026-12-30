//! The backups' owner-facing words name no internal id, field or code (OPS-087, OPS-103,
//! OPS-109): the Backups panel's and the Diagnostics status lines' words (their QML and JS),
//! the quit ask and a backup drive's confirmation, `lil backup`'s printed lines and its
//! `--help`, and the messages the backup and integrity code gives (`lil doctor`'s backup lines,
//! `backup/password` and `backup/reconnect`, and the refusals and errors of the `backup.*` and
//! `integrity.mismatch` codes, which live in `lil-core`'s backup modules and tools).
//!
//! The test reads those sources and checks every string literal that has a space and isn't
//! SQL, or is only a label (`"destination: "`), and in `lil backup`'s `--help` every doc
//! comment, with the one check
//! (`lil_testkit::owner_words`) that the tests of the messages given at run time use too: no
//! internal name, and no run of two or more spaces past a line's indentation outside a line in
//! columns.
//! Comments, log calls (`tracing::…!(…)`, to the parenthesis that closes the one it opens) and
//! test modules are not read. A literal that must name something internal (a message only for
//! a bug report, or a reason only logged) is listed in [`EXCEPTIONS`] by its exact text, with
//! the reason. Files shared with other plans are read only in their backup parts. The
//! diagnostics' files are read too, for runs of spaces only ([`diagnostics_sources`]).
//!
//! # Checked at run time
//!
//! A source scan can't see a message built at run time, so the tests below run each 6c refusal
//! and error path through the real tool calls (or `lil`) of a core a test starts, and put the
//! message that comes back through the same check (`assert_owner_words`). Every path, and the
//! test that exercises it (`core` is `crates/lil-core/tests`, `cli` is `crates/lil-cli/tests`):
//!
//! - **`backup.restore`'s `params.invalid` refusals** of what it restores (a project name that
//!   isn't a valid one, a project without its name, an asset not named `<project>/<asset>`, an
//!   asset with a path, a file path that leaves the workspace, a file with a project or asset, a
//!   whole workspace with either, a kind that isn't one) and of where to (not a full path, a
//!   file): `core/backup_restore.rs` `each_refusal_of_the_backup_tools_names_nothing_internal`.
//!   Its refusals of the folder (not empty, inside a workspace or LILITH's folders, synced, no
//!   room) and of the backup (not on the drive, a part it doesn't hold, an id two backups
//!   share): `every_refusal_comes_before_restic_restores_anything`, through `refusal`.
//! - **`backup.destination_add`'s and `backup.run`'s own refusals** (not a drive, a name that
//!   isn't 1 to 64 characters, a drive not connected, a tag that isn't `manual`), **a drive that
//!   holds a destination already**, and **an id no destination has**, to `backup.run`,
//!   `backup.list`, `backup.destination_remove` and `backup.restore`: the same test.
//! - **An add of a drive whose last add is being undone, and a retry of that add with its key**
//!   (`backup.busy`): `core/backup_tools/add.rs`
//!   `an_add_being_undone_is_never_replayed_and_its_drive_waits`. A retry with its key of an add
//!   whose answer isn't settled yet (`backup.busy`), and of an undone add whose key couldn't be
//!   released (`state.unavailable`): `a_retry_while_an_adds_answer_is_unsettled_is_refused` and
//!   `an_undone_adds_key_that_cant_be_released_stays_refused`; with no record to give its
//!   label, "Nothing was added. Add the backup drive again.": `core/backup_tools/left.rs`
//!   `a_held_key_with_no_record_is_refused_in_words_naming_no_drive`. A retry with its key of an add
//!   in a workspace whose open couldn't release that key (`state.unavailable`), and of any
//!   stored add in a workspace opened while the new drives' marks couldn't be read
//!   (`state.unavailable`): `core/backup_tools/replay.rs`
//!   `a_pending_key_that_cant_be_released_is_refused_till_a_retry_releases_it`
//!   and `while_the_marks_are_unreadable_an_adds_replay_is_refused`. A retry with its key of
//!   an add whose destination has no record now, undone or removed since
//!   (`state.unavailable`): `an_undone_adds_replay_after_a_re_add_is_refused_by_content`.
//! - **Every job plan 6c runs**: its kind's words ("Backup", "Restore from backup", "Integrity
//!   check") and each phase's (a run's and a restore's keys, through `lil_protocol::words`, the
//!   map the Jobs panel and `lil` share), and the words of each error it can end with:
//!   `core/backup_tools/owner_words.rs` `every_6c_job_kind_phase_and_error_has_owner_words`; as
//!   the Jobs panel shows them, `tst_jobs_panel.qml`
//!   `test_backup_restore_and_integrity_jobs_read_as_words`. The six warning lines of the
//!   status: `every_warning_status_line_is_appendix_ls`. An undo whose record stays (a live one,
//!   or a start's) gets "LILITH couldn't finish undoing the add of <label>. …" till the retry
//!   finishes it: `core/backup_tools/left.rs`
//!   `a_live_undo_whose_record_stays_is_finished_by_the_retry` and
//!   `an_unseen_add_whose_record_stays_is_never_used`. An add of a drive whose earlier undone
//!   add's entry or folders can't be removed first gets "LILITH is still finishing undoing an
//!   earlier add of a backup drive. …": `an_unseen_add_whose_entry_stays_is_finished_by_the_retry`.
//!   A left drive while the list of backup drives can't be read gets "LILITH couldn't read its
//!   list of backup drives. …": `a_left_drive_whose_list_cant_be_read_names_no_drive`. The builders of
//!   6c's messages, against Appendix D: `core/backup_tools/owner_words.rs`
//!   `every_6c_message_builder_has_appendix_ds_words`. Marks a start couldn't read refuse an
//!   add till the next start: `core/backup_tools/keys_and_marks.rs`
//!   `marks_a_start_couldnt_read_refuse_an_add_till_the_next_start`.
//! - **Every `backup.tool` main line**: one plain line for each way a restic call ends
//!   (`restic::End`, through `run::end_line`), " Details below." after it when restic said why,
//!   and LILITH's own lines (no backup saved, no repository named, a folder a restore has no
//!   place for), read from every `backup.tool` site of 6c's sources:
//!   `core/backup_tools/owner_words.rs`
//!   `every_backup_tool_line_is_plain_and_appendix_ls`. As runs, checks and `lil doctor` give
//!   them: `core/backup_run.rs`
//!   `a_failed_step_after_the_backup_is_a_warning_and_a_failed_check_is_due_again` and
//!   `a_failed_second_pass_keeps_the_first`; `core/backup_tools/doctor.rs`
//!   `the_doctor_reports_unreadable_backups_a_missing_entry_and_an_imposter` and
//!   `the_doctor_reports_a_failed_check_after_a_failed_second_pass_too`. restic's own text, the
//!   error's `detail`, isn't owner words and is out of scope; the "Details" heading over it is
//!   the panels' (`tst_jobs_panel.qml` `test_a_failed_jobs_detail_is_collapsed_under_its_message`,
//!   `tst_backups.qml` `test_a_backup_tools_detail_is_collapsed_under_its_line`), and lil's
//!   "Details: " line is `lil backup`'s (`an_errors_detail_follows_on_a_details_line`). A
//!   caller that gets no detail gets the plain line without " Details below.":
//!   `core/backup_tools/agents.rs` `an_mcp_callers_status_has_the_plain_line_and_no_detail`, and
//!   in jobs (`job.wait`, `jobs.list`, job events)
//!   `an_mcp_callers_jobs_have_the_plain_line_and_no_detail`.
//! - **Every `backups` event's owner text**: `backup_changed`'s status `line` and
//!   `integrity_mismatch`'s `message` ("A sealed file or a database no longer matches its
//!   record. Restore it from a backup."): `core/backup_tools/owner_words.rs`
//!   `every_owner_visible_backups_event_carries_its_words`.
//! - **Restoring from a backup whose record of where its local data goes is damaged**: an item
//!   naming a folder LILITH doesn't know, one naming no folder, a path that leads out of its
//!   folder, a copy with no checksum, an item that doesn't say clearly where its copy is, and a
//!   file already where an item goes (the overlay's `store.io`): `core/backup_restore.rs`
//!   `a_damaged_record_of_where_local_data_goes_fails_in_plain_words`. A target outside the
//!   folders a restore may write and a copy that doesn't match its checksum, through the
//!   overlay itself, and a backup's failed copy, in `core/backup_stage.rs`:
//!   - `overlay_refuses_a_path_that_leaves_its_target_and_writes_nothing`;
//!   - `overlay_refuses_a_target_outside_the_side_folder_and_the_new_local_data_folder`;
//!   - `overlay_checks_each_staged_copy_against_the_map`;
//!   - `a_failed_copy_removes_the_stage_and_fails_the_run`;
//!   - `a_database_copy_that_fails_names_no_path`.
//! - **The pin's words**: missing and mismatch as an add's `backup.tool` error,
//!   `core/backup_restore.rs` `an_add_the_pin_refuses_fails_in_its_words`; missing, mismatch,
//!   unreadable and linked as `lil doctor`'s line, `core/doctor_tool.rs`
//!   `doctor_checks_restic_against_its_pin`, through `check`.
//! - **The reconnect refusals**, through `backup/reconnectable` and `backup/reconnect`
//!   (`core/backup_tools/reconnect.rs`, the `reconnect_*` tests, through `reconnect` and
//!   `reconnectable`): a wrong password, another password than the others', a drive still
//!   checked, the marks unread or a run out, a password without a sheet's shape, an entry or record
//!   that can't be saved, an agent's session. Through `lil backup reconnect`: no terminal, a
//!   password without a sheet's shape, a wrong password, no backups on a connected drive,
//!   `cli/backup_cli.rs`
//!   `reconnects_refusals_name_nothing_internal`.
//! - **`lil doctor`'s backup lines**: every state of a drive and of the newest backup in
//!   `core/backup_tools/doctor.rs`'s `the_doctor_*` tests, through `backup_lines` (opens, not
//!   connected, connected without its backups, a password that doesn't open it, unreadable,
//!   another drive than the one added, its last check's problem, old backups not removed,
//!   unopened while a run or a reconnect is out, still checked, records unreadable; none yet, just now, days ago); no drive yet and
//!   none yet in `core/doctor_tool.rs`. As `lil` prints them: opens, a password that doesn't open
//!   it, unreadable, not connected, the tool's and the newest backup's lines,
//!   `cli/backup_cli.rs` `lil_doctors_backup_lines_name_nothing_internal`; the line it says
//!   before them, `lil_doctor_says_the_backup_checks_may_take_a_while_before_they_run`.
//! - **`backup/sheet_shown`'s refusals**: another session's, an id no add has, late while the
//!   add is undone and once it is, `core/backup_tools/sheet.rs`
//!   `an_acknowledgement_from_another_session_is_refused`,
//!   `an_acknowledgement_while_the_add_is_undone_is_refused` and
//!   `a_late_acknowledgement_is_refused_and_the_add_undone`. What the panel shows when it is
//!   refused: `tst_backups.qml` `test_a_refused_acknowledgement_replaces_the_sheet`. When the
//!   acknowledgement gets no answer and `backup/add_state` then reads `stood` or `undone`:
//!   `core/backup_tools/sheet.rs`
//!   `an_acknowledgement_whose_answer_is_lost_stands_and_one_lost_before_it_counts_is_undone`;
//!   the panel's words, in `tst_backups.qml`'s `test_an_unanswered_acknowledgement_*`. The
//!   panel's lines under the sheet while it asks (slow, a drive away, a drive it can't read):
//!   `tst_backups.qml` `test_a_slow_add_says_so_under_the_sheet` and
//!   `test_the_cores_reason_shows_under_the_sheet`; under the panel's status once the sheet is
//!   closed, and the lost words in its banner:
//!   `test_a_sheet_closed_while_undecided_leaves_the_line_in_the_panel`.
//! - **`lil`'s add, refused** (only the app adds a drive): `core/backup_tools/add.rs`
//!   `lil_cant_add_a_drive_the_panel_does_and_a_remove_keeps_the_backups`, and as `lil call`
//!   prints it, `cli/backup_cli.rs` `lil_call_cant_add_a_backup_drive`.
//! - **The refusals while a drive a stopped core left is checked** (away, unreadable, held), as
//!   the retries leave them: `core/backup_tools/left.rs`
//!   `a_left_add_is_decided_once_its_drive_is_back_with_no_restart`,
//!   `a_left_add_whose_undo_failed_is_decided_again_by_the_retry` and
//!   `a_left_add_whose_key_was_held_is_decided_once_the_key_is_released`, through `add_refused`;
//!   a drive connected again before its retry, to an add, a run and a list:
//!   `a_connected_drive_is_never_told_to_be_connected` and
//!   `a_refusal_for_a_left_drive_reads_no_volume`.
//! - **`backup/add_state`'s refusals** (an id that isn't one, a session without `backups.v1`):
//!   `core/backup_tools/sheet.rs` `add_state_of_an_id_never_added_is_undone`.
//! - **The refusals while an add waits for its sheet** (`backup.busy`): an add of another drive
//!   at its ask, `backup/reconnectable` and `backup/reconnect`, `core/backup_tools/sheet.rs`
//!   `while_an_add_waits_for_its_sheet_others_are_refused_and_a_remove_goes_ahead`; an add
//!   approved, `core/backup_tools/add.rs` `two_adds_at_once_make_one_password`.
//! - **`backup/password`'s refusals** (the guard's, and an id that isn't one):
//!   `core/backup_password.rs` `the_guard_comes_before_the_destination_is_looked_up`.
//! - **The integrity lines**: the give-way line, `core/integrity.rs`
//!   `nothing_runs_during_a_backup` and `core/backup_restore.rs`
//!   `an_integrity_check_gives_way_to_a_backup_and_a_restore`; the queued and checking lines,
//!   `core/integrity.rs` `a_second_run_waits_for_the_first_and_says_so`.
//! - **`job.retry` of a restore** (`job.not_retryable`): `core/backup_restore.rs`
//!   `a_restore_queued_at_a_restart_ends_interrupted`, through `refusal`.
//! - **`suite.toml`'s backup drives that can't be read**, as `lil doctor`'s line (damaged,
//!   with and without the line the parse error points at): `core/backup_tools/doctor.rs`
//!   `the_doctor_reports_records_it_cant_read`.
//! - **A backup run's message**: every run `core/backup_run.rs` waits for, through `words`
//!   (busy, a stale lock, a partial backup, the checks before restic, a failed step or second
//!   pass, an unknown id, a tag that isn't `manual`, a workspace this core doesn't hold).
//! - **The README on a backup drive**: its words against Appendix L in the core's
//!   `backup/readme.rs`; the report when it can't be written in `core/backup_run/readme.rs`.
//! - **What `lil backup run`, `list` and `restore` print**, on stdout and stderr, through
//!   `printed_words` in `cli/backup_cli.rs`: no core, no destination, each drive's phases and
//!   outcome, a partial backup's files, a failed drive, an unknown id, the human status, a
//!   drive's backups, a drive not connected, a restore's result and a folder that isn't empty.
//! - Besides, every refusal `core/backup_tools.rs` and its parts read through `code`,
//!   `add_refused` and `checking_words`, and every ended job's error and line
//!   `core/backup_restore.rs` waits for.
//!
//! Not reached, and why:
//!
//! - `backup.destination_add`'s own refusal of a call with no idempotency key: the dispatcher
//!   refuses every write call without one first, in its own words shared by every tool.
//! - Malformed arguments (a field missing or of the wrong type): the dispatcher's own
//!   "Invalid arguments for …" answers first, for every tool, so the add's and the remove's
//!   "invalid arguments: …" after it is never reached.
//! - The overlay's "the backup's copy of a … can't be read": a restore lists a copy it can't
//!   read as not matching before the overlay runs, and no test makes one unreadable to the
//!   overlay itself.
//! - "That backup drive isn't set up here any more." (a drive removed between a restore's
//!   submit and its run, or during a remove) and a run's "No backup drive here has that id."
//!   for a record gone between the tool's check and the run: each needs a remove to land inside
//!   that gap, which no test can time.

use std::path::{Path, PathBuf};

use lil_testkit::owner_words::{
    internal_names, is_columns, is_words, names_in, plain, space_runs, without,
};

/// Literals that may name something internal, by exact text, each with the reason.
const EXCEPTIONS: &[(&str, &str)] = &[
    (
        "backup.run's job arguments can't be read: {e}",
        "core.bug: a bug in LILITH itself; the tool's name is what its report needs",
    ),
    (
        "backup.restore's job arguments can't be read: {e}",
        "core.bug: a bug in LILITH itself; the tool's name is what its report needs",
    ),
    (
        "integrity.run's job arguments can't be read: {e}",
        "core.bug: a bug in LILITH itself; the tool's name is what its report needs",
    ),
    (
        "the session doesn't share backups.v1",
        "a reason only written to the log (`why` in tracing::warn!); the caller gets other words",
    ),
    (
        "Without LILITH: these are restic backups (restic.net, free). Type the password in \
         capitals without spaces.",
        "restic's web address, on the recovery sheet",
    ),
    (
        "to get your work back. restic is free: https://restic.net. These were made with restic \
         <version>.",
        "restic's web address, in the README on a backup drive",
    ),
    (
        "  - In \"items\", copy each \"staged\" file from backup-stage to its \"restores_to\" place.",
        "the README on a backup drive explains the names inside stage-map.json",
    ),
];

/// A file read: its path from the repository root, how it is read, and the part read when the
/// file is shared with other plans (from the first line holding `start` to the first line after
/// it holding `end`).
struct Source {
    path: String,
    rust: bool,
    /// Its `///` doc comments are words too (`lil backup`'s `--help`).
    docs: bool,
    part: Option<(&'static str, &'static str)>,
}

fn whole(path: &str, rust: bool) -> Source {
    Source {
        path: path.to_string(),
        rust,
        docs: false,
        part: None,
    }
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

#[test] // spec: OPS-103
fn a_folders_files_are_read_at_every_depth() {
    let read = whole_folders(&[("crates/lil-core/src/diagnostics", &["rs"])]);
    let paths: Vec<&str> = read.iter().map(|s| s.path.as_str()).collect();
    for path in ["store.rs", "detectors/mod.rs"] {
        let path = format!("crates/lil-core/src/diagnostics/{path}");
        assert!(paths.contains(&path.as_str()), "{path}: {paths:?}");
    }
}

/// Every file with one of the extensions in each folder, at any depth.
fn whole_folders(folders: &[(&str, &[&str])]) -> Vec<Source> {
    let mut out = Vec::new();
    for (dir, exts) in folders {
        let mut names: Vec<PathBuf> = std::fs::read_dir(repo().join(dir))
            .unwrap_or_else(|e| panic!("{dir}: {e}"))
            .map(|e| e.unwrap().path())
            .collect();
        names.sort();
        for name in names {
            let path = format!("{dir}/{}", name.file_name().unwrap().to_string_lossy());
            if name.is_dir() {
                out.extend(whole_folders(&[(path.as_str(), *exts)]));
            } else if let Some(ext) = name.extension()
                && exts.iter().any(|e| ext == *e)
            {
                out.push(whole(&path, ext == "rs"));
            }
        }
    }
    out
}

/// The diagnostics' files, whose words are read for runs of spaces only: most of what their
/// sources hold is an agent's (tool descriptions, refusals), which names tools and fields.
fn diagnostics_sources() -> Vec<Source> {
    let mut out = whole_folders(&[
        ("apps/lil-ui-kit/qml/panels/diagnostics", &["qml", "js"]),
        ("crates/lil-core/src/diagnostics", &["rs"]),
        ("crates/lil-core/src/tools/doctor_tools", &["rs"]),
    ]);
    out.extend([
        whole("crates/lil-core/src/tools/doctor_tools.rs", true),
        whole("crates/lil-cli/src/user/doctor.rs", true),
    ]);
    out
}

/// The files read (module docs).
fn sources() -> Vec<Source> {
    let mut out = whole_folders(&[
        ("apps/lil-ui-kit/qml/panels/backups", &["qml", "js"]),
        ("crates/lil-core/src/backup", &["rs"]),
        ("crates/lil-core/src/tools/backup_tools", &["rs"]),
    ]);
    out.extend([
        whole(
            "apps/lil-ui-kit/qml/panels/diagnostics/StatusLines.qml",
            false,
        ),
        whole(
            "apps/lil-ui-kit/qml/panels/diagnostics/DiagnosticsText.js",
            false,
        ),
        whole(
            "apps/lil-ui-kit/qml/panels/diagnostics/DiagnosticsPanel.qml",
            false,
        ),
        whole("apps/lil-ui-kit/qml/shell/QuitAsk.qml", false),
        Source {
            part: Some((
                "readonly property var backupLines",
                "readonly property alias backupItems",
            )),
            ..whole(
                "apps/lil-ui-kit/qml/panels/confirmations/ConfirmationCard.qml",
                false,
            )
        },
        whole("crates/lil-core/src/tools/backup_tools.rs", true),
        whole("crates/lil-core/src/tools/integrity_tools.rs", true),
        whole("crates/lil-protocol/src/words.rs", true),
        Source {
            part: Some(("/// `backup/sheet_shown` (Appendix D", "async fn hello(")),
            ..whole("crates/lil-core/src/rpc.rs", true)
        },
        whole("crates/lil-cli/src/user/backup.rs", true),
        Source {
            docs: true,
            part: Some(("pub enum BackupCommand", "\n}")),
            ..whole("crates/lil-cli/src/user/mod.rs", true)
        },
    ]);
    out
}

/// A piece of text read as words: its 1-based line and the text.
struct Piece {
    line: usize,
    text: String,
}

/// The string literals of QML or JS `text`, double- or single-quoted, a line at a time; a line
/// stops at `//`.
fn script_pieces(text: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '"' || c == '\'' {
                let mut s = String::new();
                let mut j = i + 1;
                while j < chars.len() && chars[j] != c {
                    if chars[j] == '\\' && j + 1 < chars.len() {
                        j += 1;
                    }
                    s.push(chars[j]);
                    j += 1;
                }
                out.push(Piece {
                    line: n + 1,
                    text: s,
                });
                i = j + 1;
            } else if c == '/' && chars.get(i + 1) == Some(&'/') {
                break;
            } else {
                i += 1;
            }
        }
    }
    out
}

/// The string literals of Rust `text` outside comments and log calls, and, with `docs`, each
/// run of `///` doc lines as one piece. A log call is skipped from `tracing::` to the
/// parenthesis that closes the one it opens.
fn rust_pieces(text: &str, docs: bool) -> Vec<Piece> {
    let c: Vec<char> = text.chars().collect();
    let at = |i: usize, s: &str| {
        s.chars()
            .enumerate()
            .all(|(k, ch)| c.get(i + k) == Some(&ch))
    };
    let ident = |i: usize| i > 0 && (c[i - 1].is_ascii_alphanumeric() || c[i - 1] == '_');
    let mut out = Vec::new();
    let mut line = 1;
    let mut i = 0;
    // A log call: `pending` from `tracing::` to its `(`, then the depth of its parentheses.
    let mut pending = false;
    let mut depth: Option<usize> = None;
    let mut doc: Option<Piece> = None;
    while i < c.len() {
        let ch = c[i];
        if ch == '\n' {
            line += 1;
            i += 1;
            continue;
        }
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        let is_doc = at(i, "///") && !at(i, "////");
        if !is_doc && let Some(piece) = doc.take() {
            out.push(piece);
        }
        if at(i, "//") {
            let start = i;
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            if is_doc && docs {
                let text: String = c[start + 3..i].iter().collect();
                let piece = doc.get_or_insert(Piece {
                    line,
                    text: String::new(),
                });
                if !piece.text.is_empty() {
                    piece.text.push(' ');
                }
                piece.text.push_str(text.trim());
            }
            continue;
        }
        if at(i, "/*") {
            while i < c.len() && !at(i, "*/") {
                if c[i] == '\n' {
                    line += 1;
                }
                i += 1;
            }
            i += 2;
            continue;
        }
        if !ident(i) && at(i, "tracing::") {
            pending = true;
            i += "tracing::".len();
            continue;
        }
        let logged = pending || depth.is_some();
        // A raw string: r"…", r#"…"#, br"…".
        if !ident(i) && (at(i, "r\"") || at(i, "r#") || at(i, "br\"") || at(i, "br#")) {
            let mut j = i + if ch == 'b' { 2 } else { 1 };
            let mut hashes = 0;
            while c.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if c.get(j) == Some(&'"') {
                let first = line;
                let close = format!("\"{}", "#".repeat(hashes));
                j += 1;
                let mut s = String::new();
                while j < c.len() && !at(j, &close) {
                    if c[j] == '\n' {
                        line += 1;
                    }
                    s.push(c[j]);
                    j += 1;
                }
                if !logged {
                    out.push(Piece {
                        line: first,
                        text: s,
                    });
                }
                i = j + close.len();
                continue;
            }
        }
        if ch == '"' {
            let first = line;
            let mut s = String::new();
            let mut j = i + 1;
            while j < c.len() && c[j] != '"' {
                // A `\` at a line's end continues the literal on the next line, as Rust reads
                // it: the line break and the next line's leading whitespace aren't in it.
                if c[j] == '\\' && c.get(j + 1) == Some(&'\n') {
                    j += 1;
                    while j < c.len() && c[j].is_whitespace() {
                        if c[j] == '\n' {
                            line += 1;
                        }
                        j += 1;
                    }
                    continue;
                }
                if c[j] == '\\' && j + 1 < c.len() {
                    j += 1;
                }
                if c[j] == '\n' {
                    line += 1;
                }
                s.push(c[j]);
                j += 1;
            }
            if !logged {
                out.push(Piece {
                    line: first,
                    text: s,
                });
            }
            i = j + 1;
            continue;
        }
        if ch == '\'' {
            // A char literal ('x', '\n', '\''), else a lifetime.
            if c.get(i + 1) == Some(&'\\') {
                let mut j = i + 3;
                while j < c.len() && c[j] != '\'' {
                    j += 1;
                }
                i = j + 1;
            } else if c.get(i + 2) == Some(&'\'') {
                i += 3;
            } else {
                i += 1;
            }
            continue;
        }
        if ch == '(' {
            if pending {
                pending = false;
                depth = Some(1);
            } else if let Some(d) = depth.as_mut() {
                *d += 1;
            }
        } else if ch == ')'
            && let Some(d) = depth.as_mut()
        {
            *d -= 1;
            if *d == 0 {
                depth = None;
            }
        } else if pending && (ch == ';' || ch == '{' || ch == ',') {
            // `use tracing::…;`: a path that opens no call.
            pending = false;
        }
        i += 1;
    }
    out.extend(doc);
    out
}

/// The lines of `text` from the first holding `start` to the first after it holding `end`.
fn part_lines(text: &str, start: &str, end: &str) -> (usize, usize) {
    let from = text
        .find(start)
        .unwrap_or_else(|| panic!("no {start:?} in the file"));
    let to = from
        + text[from..]
            .find(end)
            .unwrap_or_else(|| panic!("no {end:?} after {start:?}"));
    let line = |at: usize| text[..at].matches('\n').count() + 1;
    (line(from), line(to + end.len()))
}

/// The pieces of one source that read as words.
fn pieces(source: &Source) -> Vec<Piece> {
    let path = repo().join(&source.path);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let text = text.replace("\r\n", "\n");
    let all = if source.rust {
        let code = text.split("\n#[cfg(test)]").next().unwrap_or_default();
        rust_pieces(code, source.docs)
    } else {
        script_pieces(&text)
    };
    let range = source
        .part
        .map(|(start, end)| part_lines(&text, start, end));
    all.into_iter()
        .filter(|p| range.is_none_or(|(from, to)| (from..=to).contains(&p.line)))
        .filter(|p| is_words(&plain(&p.text)))
        .collect()
}

/// Every piece of the sources that reads as words and names something internal.
fn offenders() -> Vec<String> {
    let mut out = Vec::new();
    for source in sources() {
        for piece in pieces(&source) {
            if EXCEPTIONS.iter().any(|(text, _)| *text == piece.text) {
                continue;
            }
            let names = names_in(&piece.text);
            if !names.is_empty() {
                out.push(format!(
                    "{}:{}: {:?} names {names:?}",
                    source.path, piece.line, piece.text
                ));
            }
            let runs = space_runs(&piece.text);
            if !runs.is_empty() {
                out.push(format!(
                    "{}:{}: {:?} has a run of spaces in {runs:?}",
                    source.path, piece.line, piece.text
                ));
            }
        }
    }
    out
}

/// The words of the Diagnostics panel, the checks, the detectors and `lil doctor` hold no run of
/// two or more spaces either.
#[test] // spec: OPS-103, QA-108
fn the_diagnostics_words_hold_no_run_of_spaces() {
    let mut read = 0;
    let mut found = Vec::new();
    for source in diagnostics_sources() {
        for piece in pieces(&source) {
            read += 1;
            for run in space_runs(&piece.text) {
                found.push(format!("{}:{}: {run:?}", source.path, piece.line));
            }
        }
    }
    assert!(read > 500, "only {read} pieces read");
    assert!(found.is_empty(), "runs of spaces:\n{}", found.join("\n"));
}

#[test] // spec: OPS-087, OPS-103, OPS-109
fn the_backups_words_name_no_internal_id_field_or_code() {
    let found = offenders();
    assert!(
        found.is_empty(),
        "internal names in owner-facing words:\n{}",
        found.join("\n")
    );
}

/// Each exception is still a literal of a source read, so the list never outlives its words.
#[test] // spec: OPS-103
fn each_exception_is_still_in_the_sources() {
    let all: Vec<String> = sources()
        .iter()
        .flat_map(|s| pieces(s).into_iter().map(|p| p.text))
        .collect();
    for (text, _) in EXCEPTIONS {
        assert!(all.iter().any(|t| t == text), "{text:?} is no longer read");
    }
}

/// The scan itself finds each kind of name in a literal however it starts, and in a line after
/// a one-line log call; and leaves placeholders, commands, file names and SQL alone.
#[test] // spec: OPS-103
fn the_scan_finds_each_kind_of_internal_name() {
    for (words, name) in [
        (
            "volume_guid: that drive holds a backup destination already.",
            "volume_guid: ",
        ),
        (
            "Restic failed with backup.tool, so nothing was saved.",
            "backup.tool",
        ),
        ("The drive's repo_id doesn't match.", "repo_id"),
        ("The findingsCut list is long.", "findingsCut"),
        (
            "destination: no backup destination has this id.",
            "destination: ",
        ),
        ("{x} isn't a restores_to", "restores_to"),
        (
            "LILITH can't read state.db's integrity_cycles",
            "integrity_cycles",
        ),
        ("a backup_id that names no backup", "backup_id"),
        // A literal that is only a label.
        ("destination: ", "destination: "),
    ] {
        assert!(is_words(&plain(words)), "{words}");
        let found = names_in(words);
        assert!(found.iter().any(|n| n == name), "{words}: {found:?}");
    }
    let words = "Run lil backup reconnect, then open <folder>\\LILITH-Backups in suite.toml.";
    assert!(names_in(words).is_empty(), "{:?}", names_in(words));
    // A path under a folder's token is a value given back, whatever its file's extension.
    let words = "Couldn't read <workspace>/notes/held.psd (C:\\w\\a_b.psd).";
    assert!(names_in(words).is_empty(), "{:?}", names_in(words));
    assert_eq!(names_in("<workspace> holds a_b"), vec!["a_b".to_string()]);
    assert!(!is_words("backup.status"));
    assert!(!is_words(
        "SELECT path FROM integrity_findings WHERE scope = ?1"
    ));
    assert!(!is_words(" AND scope = ?1 ORDER BY path"));
    assert!(internal_names(&without("<a_b> c", '<', '>')).is_empty());
    // A run of spaces: refused past a line's indentation, left alone between the columns of a
    // line in columns, and refused anywhere else in it.
    assert_eq!(
        space_runs("LILITH is waiting for the drive you just      added."),
        vec!["LILITH is waiting for the drive you just      added.".to_string()]
    );
    assert!(space_runs("Backups:\n    Blue drive: opens").is_empty());
    assert!(space_runs("{label:<12}  {line}").is_empty());
    assert!(space_runs("{:>w$}  {}").is_empty());
    assert_eq!(space_runs("{a}  {b}"), vec!["{a}  {b}".to_string()]);
    assert!(space_runs("{short:<8}  {name}  {ws}").is_empty());
    for loose in [
        "{label:<12}  {line} was      added.",
        "Lost  words {x:<8}  {y}",
        "{x:<8}  {y}  ",
        "{x:<8}  and  {y}",
    ] {
        assert_eq!(space_runs(loose), vec![loose.to_string()], "{loose}");
    }
    assert!(is_columns("{x:8}") && !is_columns("{x:?}") && !is_columns("{x}"));
    // A line in columns may have gaps between its columns, never a run inside one.
    lil_testkit::owner_words::assert_owner_columns("a row", "{a:<8}  {b}  {c}", "x         y z  w");
    let inside = std::panic::catch_unwind(|| {
        lil_testkit::owner_words::assert_owner_columns("a row", "{a:<8}  {b}", "x  y z    w");
    });
    assert!(inside.is_err(), "a run inside a column is refused");

    let read = |code: &str, docs: bool| -> Vec<String> {
        rust_pieces(code, docs)
            .into_iter()
            .map(|p| p.text)
            .collect()
    };
    // A one-line log arm, then a refusal: the refusal is still read.
    let code = "match x {\n    0 => tracing::info!(\"a (b\"),\n    _ => {}\n}\nlet e = \"destination: no id.\";\n";
    assert_eq!(read(code, false), vec!["destination: no id.".to_string()]);
    // A log call over several lines is skipped whole, and what follows it is read.
    let code = "tracing::warn!(\n    why = \"x_y z\",\n    \"a b_c\"\n);\nlet e = \"c d_e\";\n";
    assert_eq!(read(code, false), vec!["c d_e".to_string()]);
    // A `\` at a line's end continues a literal, not a comment: the literal after the comment
    // is read, and a continued literal is one piece on its first line, the lines after it
    // still counted.
    let code = "// a comment that ends in \\\nlet e = \"destination: no id.\";\n";
    assert_eq!(read(code, false), vec!["destination: no id.".to_string()]);
    let code = "let e = \"a b \\\n    c_d\";\nlet f = \"e f\";\n";
    let found: Vec<(usize, String)> = rust_pieces(code, false)
        .into_iter()
        .map(|p| (p.line, p.text))
        .collect();
    assert_eq!(
        found,
        vec![(1, "a b c_d".to_string()), (3, "e f".to_string())]
    );
    // Doc comments, when read, are one piece per run of lines.
    let code = "/// Print the backup.status answer\n/// as JSON.\n#[arg(long)]\njson: bool,\n";
    assert_eq!(
        read(code, true),
        vec!["Print the backup.status answer as JSON.".to_string()]
    );
}
