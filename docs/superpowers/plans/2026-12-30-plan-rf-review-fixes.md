# Plan RF — Review Fixes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The faults that the whole-plan review of December 2026 found in finished parts, and those found since, are repaired, the private work labels leave the public files, and the largest files are split, before new features are built on them.

**Architecture:** No new feature and no new module boundary. Each repair is the smallest change that makes its new test pass. Each split moves code and tests without changing them, in a commit of its own. Within one file a repair comes before the move, so that the repair is read in the old file and the move can be proven line by line.

**Tech Stack:** Rust 1.99.0 (MSVC), edition 2024; Qt 6.12.1, cxx-qt 0.10.0; restic 0.20.0 (pinned); rusqlite 0.41. Moves two pins: age to 0.13 and rmcp to 3.17.0 (Task 20).

**Spec:** `docs/superpowers/specs/2026-10-12-lilith-design.md`. Rules changed, each in the task that needs it: ARCH-019, ARCH-022, ARCH-039, ARCH-074's Appendix E part, ARCH-079, APP-088, IMG-147, QA-021, QA-086, QA-095, OPS-006, OPS-007, OPS-050, OPS-071, OPS-080, OPS-085, OPS-109, Appendices B.3, E, F, G, H, L and M.

**Execution method:** subagent-driven: a fresh implementer per task, a task review, one integration branch (`plan-rf`), one PR for the plan.

## Global Constraints

- **Nothing beyond this plan's tasks.** A fault found on the way is reported, not repaired.
- **A move is only a move.** A split's commit changes no behaviour, no name of a test and no text. Allowed differences: `use`, `mod`, `#[path]`, `pub(super)`, `pub use`, module docs, a relative path that must follow, and what rustfmt re-wraps.
- **Proof of every split:** (1) the sorted test names (last `::` part) before and after are equal, from `cargo nextest list`, or from `function test_…` and ctest's count for QML; (2) the sorted lines of the old file and of the new files differ only as allowed above; (3) `lil dev spec-report` cites the same rules the same number of times; (4) the counts of `#[ignore]`, `#[allow]` and `#[expect]` lines are equal.
- **A repair starts with a test that fails** for the reason the task names. Its commit carries the trailers of QA-122's bug-fix check, and `Regression-test:` names a test that this very commit adds or changes.
- **Spec before code** (QA-029): a task that changes a rule changes the spec in its first commit.
- **Protected paths** (`dev/protected-paths.txt`) are changed only where a task names them; the PR lists them. `crates/lil-spec-tests` isn't changed by an implementer.
- **Commands:** `CARGO_BUILD_JOBS=4`, never `--workspace`; only the tests of the files touched, with `cargo nextest run -p <crate> -E 'binary(<file>)'`; CMake and CTest through `tools/dev-shell.ps1`; commits with `TZ=UTC`; no `git stash`.
- **The app's real window** is never started by a task. No test touches the owner's own core, settings, drives or folders.
- **Nothing personal and no private label** in any file or commit: no names, emails, local user paths, hardware, UTC offsets, review or ledger ids.
- **File standard:** each report confirms a review of every created and changed file for size, mixed purposes, repetition and place, and justifies any exception.

## Owner decisions recorded for this plan

- (2026-12-24) One short plan after the Diagnostics foundation, one PR: the review's fourteen repairs and the clean-up of private labels.
- (2026-12-25) The rule for old backups stays 7 daily, 4 weekly and 12 monthly.
- (2026-12-26 and 2026-12-30) The files to split in this plan: those of Tasks 1, 4 to 9 and 21 to 26.
- (2026-12-30) The faults found since the review join this plan (Part E). A window that an agent opened stays open when the agent's session ends. The two library updates come with this plan's PR; QA-102's rule stays for later updates. The new sentences about backups are approved as they stand in Tasks 10 to 12.

## Rulings

- **PRF-R1** The seven days in which every backup is kept are added to 7/4/12 and replace nothing: restic keeps a backup when any one option asks for it.
- **PRF-R2** Any failed check of a backup drive stops the removal of old backups, not only one that names damage. A drive whose check never finishes fills up; that is the safe side.
- **PRF-R3** The README is written after a drive's first saved backup, not when the drive is added: an add that is undone removes its folder only while it is empty.
- **PRF-R4** A drive that isn't connected is left out before the backup job starts. No new outcome is added to a run.
- **PRF-R5** With the full database check, a state database whose index is damaged makes a backup fail (OPS-071), work files included. It is loud, and the integrity pass names the database.
- **PRF-R6** The two-step start gives the client a handle to the real core, opened while the launching process still holds one. Waiting only until the core owns the pipe would lose exit codes 5, 6 and 7, because the core claims the pipe before it opens its database.
- **PRF-R7** Recovery compares a left temporary file with the recorded hash before it deletes it. No previous-hash column and no second flush of the target: the conflict copy already saves the content.
- **PRF-R8** The six large test files stay one program each, with modules. About 45 programs more would add some 15 GB to every work folder (estimated from existing build files).
- **PRF-R9** Child modules are used for every split: a child sees its parent's private items, so only what a child defines and others call becomes `pub(super)`.
- **PRF-R10** `/OPT:ICF` is not used: Microsoft advises against it in debug builds, because stacks then show wrong names.
- **PRF-R11** No `debugging` build profile: it would inherit the override it is meant to lift. A debugger session passes the two settings with `--config` and its own target folder.
- **PRF-R12** A label without a hyphen is recognised only right after a review word on the same line, with nothing but spaces, a comma, a colon, a semicolon or an opening bracket between, and in the list that starts there. In any other place the check would report thousands of milestones and spike numbers.
- **PRF-R13** Damaged, changed and missing sealed files give one finding per workspace, each file an occurrence of it, and are reported again in every cycle. One finding per file would open hundreds for one bad disk, and a dismissed one would never come back.
- **PRF-R14** The list of all event kinds ever declared isn't a protected file. Taking a row off it gives a warning in the approval report; adding one costs nothing.
- **PRF-R15** Repeated code is joined only where the copies do the same. The `hex` that wipes its text, the two measures of idle time and the test helpers written apart on purpose stay.

## Order of work

1. Task 27, so that later moves can be read in the approval report.
2. Tasks 1 to 3; Task 3 touches some 200 files, so nothing else runs on them meanwhile. Task 14 may run beside them if it is rebased after Task 3.
3. Repairs whose tests stand in a file that is split later: 13, 15, 17 (after 5), 28, 29, 33, 34, 35.
4. Splits: 4, 5, 6, 7, 8; then 9 (after 6 and 34); then 21 to 26 (22 after 29, 25 after 33).
5. After Task 4: 10, 11, 12. After Task 6 and 9: 31. After Task 14: 32. After 4 and 6: 36.
6. 16, 18, 30 at any time; 20 after 18; 19 at a pause.
7. Task 37.

## Review Focus

- A backup drive whose check failed, then passes: removal must resume by itself in the same run (Task 10).
- A README that somebody edited: a later backup must not replace it (Task 11).
- Two drives, neither connected: the backup must still fail and say so (Task 12).
- Two apps started at the same moment: exactly one core, and both connect (Task 14).
- A reviewer key made with the old library: it must still open, or no merge can be approved (Task 20).

## Diagnostics this plan adds

- **Findings:** `integrity.mismatch`, from plan 6c, also opens a finding that needs the user: every full cycle of the integrity pass reports each file or database that still doesn't match, and a clean cycle verifies the finding (Task 28). `core.upkeep_failed` has a new source, the README on a backup drive (Task 11).
- **Events, error codes and detectors:** none.
- **Diagnostics checks:** no new one. `git_floor` has higher floors (Task 17), and the check of a state database is SQLite's full one in the integrity pass and in a backup (Task 13).

---

## Part A — private labels

### Task 1: Split the private-label check out of `privacy.rs`

**Files:** Create `crates/lil-cli/src/dev/privacy/private_ids.rs` (protected). Modify `crates/lil-cli/src/dev/privacy.rs` (protected).

- [ ] Move the section "Private ids" (lines 1507-2353) and its tests (5370-5975, 6002-6101) into the child module. The parent's test fixture (`Repo` and its helpers) becomes `pub(super)`.
- [ ] `pub(super)` in the child: `ids_in`, `private_ids`, `range_id_findings`, `push_id_findings`, `message_id_findings`, `is_ancestor`, `origin_main`.
- [ ] Prove the split; run `cargo test -p lil-cli dev::privacy`.

### Task 2: Recognise the missing forms, and only read text

**Files:** `crates/lil-cli/src/dev/privacy/private_ids.rs`, `privacy.rs`.

- [ ] Tests first, each red today: a ruling label with a single letter after its number; a label that starts with a capital; a finding label without a hyphen right after a review word (review, re-review, finding, audit, re-check, each also with a number; round and a number; `QA<n>`; `T<n>`). Not reported: `T5-XXL`, `M1a`, a public ruling such as `PDF-R1`, a Windows security id, a model name that ends in a quantisation mark.
- [ ] Test, red today: a file with zero bytes whose random bytes spell a label gives no finding, in the range check and in the tree check. Text means: no zero byte, or a UTF-16 mark at the start. One function decides it for both.
- [ ] Build label texts for these tests at run time, as the module's tests do.

### Task 3: Take the labels out, and check the whole tree

**Files:** about 200 text files with about 1,170 labels, among them `crates/lil-platform/src/hello.rs` and `crates/lil-cli/src/dev/**` (protected). None in `lil-spec-tests`.

- [ ] Reword by shape: a label in brackets goes, and if it was the only reason given, the reason is written; a label in front of a sentence goes; a label inside a sentence becomes the behaviour it stood for; after `// spec:` the requirement ids stay. A question number that plan 2b records publicly becomes a free `P2b-R<n>` in all places. In plan 4a an owner answer becomes "owner decision 2026-10-22". In spike 14 the headings become "Question 1" and so on.
- [ ] Only comments, documents and test texts change. The one text a person can see, in `crates/lil-core/src/workspace.rs:368`, loses its bracket.
- [ ] Extend `scan_tree` to labels in file names and in every line of a text file. Add an ordinary test, `no_tracked_file_holds_a_private_label`, that reads the repository's tracked text files; it needs no list of private words, so it runs in every CI run. Empty the list of old labels in the documents test, and remove "new commits only, for now" from the module docs.
- [ ] Four commits by area (core, other crates, apps, documents and scripts), then the check.

---

## Part B — splits of source files

### Task 4: `backup_tools.rs` and its tests

**Files:** Create `crates/lil-core/src/tools/backup_tools/{restore,add,sheet,left,reconnect,run}.rs` and `crates/lil-core/tests/backup_tools/{add,runs,sheet,left,keys_and_marks,replay,reconnect,agents,owner_words}.rs`. Modify both parents, `dev/diagnostics-allow.toml` (protected).

- [ ] `no_repo_id`, `restic_error` and `io_error` stay in the parent. The functions about left drives go to `left.rs`, the ones about an undone add to `add.rs`; what decides whether an add stands goes to `sheet.rs`. `RUN_KIND` moves with `RunJob` to `run.rs` and is re-exported, as are `RestoreJob` and `SheetAnswer`.
- [ ] The tests' fixture stays in the parent test file.
- [ ] Divide the allow-list row for `backup_tools.rs` (17) into the new files' exact counts; the total stays 17.
- [ ] `published_kinds()` reads the folder too, through `six_c_sources()`. Without this a moved event would go unseen.
- [ ] Follow the comments that name the old places: `crates/lil-cli/tests/owner_words.rs`, `apps/lil-ui-kit/tests/CoreShapes.js`.
- [ ] Prove both splits; run `backup_tools`, `backup_restore`, `owner_words`, `job_words`, `background_warnings`.

### Task 5: `doctor_tools.rs`

**Files:** Create `crates/lil-core/src/tools/doctor_tools/{legacy,claude_rules,instructions,git}.rs`.

- [ ] Move lines 2073-2629, 2631-2883, 2885-3027, and 909-1092 with 1156-1588. Public names keep their paths by `pub use`.
- [ ] `no_stale_names.rs:229`: keep the glob and add `doctor_tools/claude_rules.rs`. `report_texts.rs:139`: the row follows to `doctor_tools/legacy.rs`. `owner_words.rs:283`: add the folder, or the new files' words go unchecked.

### Task 6: `bundle.rs`

**Files:** Create `crates/lil-core/src/diagnostics/bundle/names.rs` (from 1668-2987) and `crates/lil-core/src/diagnostics/log_files.rs` (from 2989-3125, with `INCIDENT_MARGIN`).

- [ ] The log files stand beside the bundle, not below it: that ends the two-way import with `kept_logs.rs`. `zip_time` stays. The path of `suite_qml.txt` gains one `../`.
- [ ] The functions that gather a bundle show no changed line in the diff.
- [ ] By hand, then undone: take out the call that numbers names, and the call to `without_paths`; each must make a bundle test fail.
- [ ] `tests/diagnostics_bundle.rs` isn't edited in this task.

### Task 7: `runtime.rs` in `lil-qt`

**Files:** Create `crates/lil-qt/src/qt/runtime/{reports,answers,tests}.rs` (from 764-1112, 1325-1526, 2059-3584).

- [ ] `push_state` and `connection_ended` stay. Prove it with the `qt` build and its unit tests in ctest; a plain `cargo test` doesn't compile this file.

### Task 8: `tst_diagnostics.qml`

**Files:** Create `apps/lil-ui-kit/tests/DiagnosticsCase.qml` and `tst_diagnostics_{status,bundle,findings,links}.qml`.

- [ ] The base component has a `TestCase` as its root and exposes the seven ids that tests use as `readonly property alias`. Build the first of the four files, and run it, before the other three: no test here inherits a base yet. If the runner refuses it, use a helper component as `FakeCore.qml` is, and record that.
- [ ] No CMake entry: the folder's closing block registers each file by its name and leaves out a name that stands above it. 144 tests before and after.

### Task 9: The diagnostics tests

**Files:** Create `crates/lil-core/tests/common/diagnostics.rs` and `tests/diagnostics_bundle/{contents,hiding,names,forms,full_run,folder}.rs`.

- [ ] Share only the helpers that are the same today: `store_path`, `tree`, `path_of`, `wait_done`, `open_run`, `set_readonly`, `session_without_workspace`, `written_ago`, `created_ago`, and the async `wait_for`. The nine `diagnostics()` fixtures differ and stay.
- [ ] Eight bundle tests move from `diagnostics.rs` to `diagnostics_bundle/folder.rs`. `nothing_is_sent_anywhere`, `the_diagnostics_module_names_no_network_api`, the refused and failed reads and the recent-error tests stay.
- [ ] After Task 6.

---

## Part C — the fourteen repairs

### Task 10: Old backups after a failed check, and the last seven days

**Files:** `crates/lil-core/src/backup/retention.rs`, `run.rs` (docs), `apps/lil-ui-kit/qml/panels/backups/BackupWords.js`; tests `crates/lil-core/tests/backup_run.rs`, `tst_backups.qml`, `crates/lil-cli/tests/backup_cli.rs`.

- [ ] Spec: OPS-080, Appendix L "Retention and the monthly check" and the panel's line.
- [ ] Test `a_failed_check_removes_no_backup_until_one_passes`: a failing check, then neither forget nor prune was called; the next run checks first; once it passes, both forgets and the prune run.
- [ ] `retention::run` reads what the last check learned, checks when due, returns on a failed or cancelled check, and only then removes. No signature changes.
- [ ] `FORGET_MANUAL` gains `--keep-within 7d`. The real-restic test expects all three backups of one day.
- [ ] The panel's sentence: "The backups on this drive may be damaged. LILITH won't remove old backups from it until a check passes. Add another backup drive and back up to it."

### Task 11: A recovery sheet that works without LILITH

**Files:** Create `crates/lil-core/src/backup/readme.rs`. Modify `tools/backup_tools/sheet.rs`, `backup/run.rs`.

**Interfaces:** `pub const README_FILE: &str = "README.txt";` and `pub fn write_if_absent(root: &Path, fp: &FailPoints) -> std::io::Result<()>`.

- [ ] Spec: OPS-050, Appendix L "The recovery sheet", with the README's text.
- [ ] Two lines join the sheet; the six old lines stay. The README holds the pinned restic version from `Pin::compiled()`, no password, no drive letter of a real drive, and no name.
  - Line 7: "Without LILITH: these are restic backups (restic.net, free). Type the password in capitals without spaces."
  - Line 8: "README.txt in LILITH-Backups on the drive explains the rest."
  - The README, word for word (the version comes from the pin):

    ```text
    LILITH backups

    The folders here are restic backups. LILITH makes and restores them, but you don't need LILITH
    to get your work back. restic is free: https://restic.net. These were made with restic 0.20.0.

    You need the password on your recovery sheet. Type it in capitals, without the spaces.

    1. List the backups. <folder> is the folder beside this file, and E: stands for this drive.
         restic -r "E:\LILITH-Backups\<folder>" snapshots
    2. Restore one into an empty folder. <id> is the backup's ID from the list.
         restic -r "E:\LILITH-Backups\<folder>" restore <id> --target "C:\restored"
    3. The files are now under C:\restored, in the folders they had on the old PC, starting with the
       drive's letter as a folder.

    Some files are not in their usual place yet: project records, settings, logs and databases.
    They are in the folder named backup-stage. The file stage-map.json in it says where each belongs:
      - "roots" gives the folder that each name in < > stands for.
      - In "items", copy each "staged" file from backup-stage to its "restores_to" place.
      - An item with "live" is already in its place.
    ```

- [ ] Written in `backup/run.rs` after a run saved a backup and before removal, with `fsops::write_new_file`; a file that is already there counts as done. A failure doesn't fail the backup: `core.upkeep_failed` with `Op::new("backup.write_readme", destination)`, and the same `Op` passes on success. Its message: "The README on a backup drive couldn't be written, so the drive doesn't yet explain how to restore without LILITH."
- [ ] Tests: the sheet has eight lines; a run leaves the README and a second run doesn't replace one changed by hand; an undone add leaves no folder; one real-restic test follows the README's steps and gets back a manifest and `state.db` with the hashes in the map.

### Task 12: Two backup drives used in turn

**Files:** `tools/backup_tools/run.rs`, `backup/status.rs`, `crates/lil-cli/src/user/backup.rs`, `BackupWords.js`, `DestinationCard.qml`.

- [ ] Spec: Appendix L (`backup.status` rules 2 and 4, `backup.run`, `lil backup run`, the status line, the panel), OPS-085.
- [ ] A run without a named drive leaves out the drives that are absent when at least one is here. If none is here, it fails as today. A named drive is never left out, and a drive whose marker is another's still fails.
- [ ] `lil backup run` starts one named job per drive, so it leaves out absent drives itself, prints "<label>: not connected, so it was skipped." for each, and exits 0 when the others were saved.
- [ ] A missing-drive failure doesn't make the whole status failed when another drive's newest backup is later. A drive counts as unseen after 30 days when another's last good backup is under 7 days old, otherwise after 7 as today (`ROTATED_WARN_AFTER_SECS`). The line then reads "Backup drive not seen for 30 days".
- [ ] Tests: two drives with one unplugged, for the tool and for `lil`; the absent one named; both absent; 8 and 30 days unseen.

### Task 13: The full check of a state database

**Files:** `crates/lil-core/src/backup/integrity.rs`, `state/mod.rs` (`vacuum_checked`).

- [ ] Spec: OPS-071, OPS-109, Appendix L. `PRAGMA integrity_check` in these two places; `quick_check` in `integrity.rs` is renamed `check_database`. The checks at start, of the index and of the telemetry stay quick.
- [ ] Test with a database where `quick_check` says "ok" and `integrity_check` doesn't (the test asserts both): the pass reports it. The same database through `Parked::vacuum_into`: find out whether the copy carries the damaged index over, and let the test say what really happens.

### Task 14: The core outlives the program that started it

**Files:** Create `crates/lil-platform/src/launch.rs`. Modify `crates/lil-core/src/main.rs`, `crates/lil-client/src/connect.rs`, `crates/lil-mcp/src/main.rs`.

**Interfaces:** `pub fn spawn_orphan(req: &SpawnRequest, within: Duration) -> io::Result<ProcessHandle>`; `lil-core --launch`.

- [ ] First the reproduction, in `crates/lil-mcp/tests/stdio.rs`: `a_tree_kill_of_the_client_leaves_the_core_running`. Start the core through `lil-mcp` on a test channel, run `taskkill /T /F` on the test's own fake `claude`, and expect the same core to answer. If it does not fail on today's code, stop and report.
- [ ] Spec: ARCH-019 (the two-step start and why), ARCH-022 (`lil-mcp` ends within 300 ms of its input closing, also with a call in flight).
- [ ] The launcher starts the core with today's `spawn_detached`, prints `pid <n>` or `error <windows code>`, and keeps its own handle until the client has opened the core and closed its input, 5 s at most. The client's `spawned` stays a handle to the real core, so every exit code and the pid comparisons stay as they are. The launch counts inside `start_timeout` and never blocks `lil-mcp`'s one runtime thread.
- [ ] Unchanged and green: `racing_starts_yield_one_core`, `damaged_state_db_is_a_plain_start_failure`, `a_core_that_cannot_be_launched_is_cannot_start`, `lil_status_with_captured_output_returns_while_core_runs`. Two assertions on the core's parent change to "not this process, and not a running one".
- [ ] New besides: the same tree kill for a program that connects through `lil-client`, and `lil_mcp_exits_at_once_when_its_input_closes_during_a_call`.

### Task 15: Recovery keeps the only copy

**Files:** `crates/lil-core/src/store/write.rs`; tests `store_write.rs`.

**Interfaces:** `RecoveryReport.temps_restored: Vec<WsPath>`; `async fn rescue_temp(&self, temp: &Leftover, report: &mut RecoveryReport) -> Result<bool, StoreError>`.

- [ ] Spec: Appendix E "Durability" and the line on stale temporary files.
- [ ] Before a dead process's temporary file is deleted, its hash equal to the recorded one: a missing target gets it back (`move_new`, with a store event), or with a pending row the content becomes a visible conflict copy; a target with another hash stays, and the content becomes a visible conflict copy. Everything else as today, with the same checks on links, legacy folders and writability as `resolve_loose_backup`.
- [ ] Tests: `a_lost_rename_of_a_new_file_is_finished_by_recovery`, `a_lost_replace_keeps_the_new_content_as_a_conflict_copy`.

### Task 16: The usage line is on the disk before its row goes

**Files:** `crates/lil-core/src/store/fsops.rs` (`append_locked`).

- [ ] Spec: Appendix E "Append logs". `lil_platform::fs::flush` after the write and before the lock is released. If Windows refuses the flush for the append handle, open it for writing and seek to the end under the lock. No new test: only a power cut shows the difference.

### Task 17: Safe Git and git-lfs versions

**Files:** `crates/lil-core/src/store/git_config.rs`, `diagnostics/checks.rs`, `tools/doctor_tools.rs`, `crates/lil-testkit/src/env.rs`.

- [ ] Spec: OPS-006 (now a security floor, moved when a fix matters), OPS-007, Appendix M, and the roadmap's pins.
- [ ] `GIT_FLOOR = (2, 56, 1)` and `GIT_LFS_FLOOR = (3, 8, 1)`, compared with three numbers; use `known::version` if it fits. `PASSING_GIT_VERSIONS` rises in the same commit.
- [ ] Rows: Git 2.56.0.windows.3 fails, 2.56.1.windows.1 passes; git-lfs 3.8.0 fails, 3.8.1 passes. After Task 5.

### Task 18: What Claude sees, and one wrong sentence

**Files:** `crates/lil-mcp/src/server.rs:165`, `crates/lil-protocol/src/lowering.rs`; the spec.

- [ ] An MCP answer no longer carries `structuredContent`; the same JSON stays as text. `McpResult.structured` goes. Spec: ARCH-039, IMG-147, B.3, Appendix F. Test over stdio: no result has the key, red today. The two tests that read the field read the first text block that is JSON.
- [ ] APP-088 no longer says that documents are missing in a workspace restored from a backup; `work/` is in the backups (APP-091, OPS-071).

### Task 19: Smaller programs and less debug information

**Files:** `CMakePresets.json`, the root `Cargo.toml` (protected).

- [ ] The three `CMAKE_…_LINKER_FLAGS_RELWITHDEBINFO` values: `/debug /INCREMENTAL:NO /OPT:REF /OPT:NOICF`. Configure from a clean cache. Record the app folder's size before and after; the limit in `test-params.toml` stays.
- [ ] `[profile.dev] debug = "line-tables-only"` and `[profile.dev.package."*"] debug = false`. A panic in a test must still name file and line. Record the size of a clean build folder.
- [ ] At a pause between tasks, because every work folder rebuilds once.

### Task 20: Two libraries, and three exceptions fewer

**Files:** root `Cargo.toml`, `Cargo.lock`, `deny.toml`, `.cargo/audit.toml`, `crates/lil-cli/src/dev/reviewer_key.rs` (protected but for the lock and `deny.toml`).

- [ ] First, with today's age 0.12.1: commit a small passphrase file made from a test key and a test passphrase, and the test `a_key_file_of_the_old_library_opens`.
- [ ] age 0.13 and rmcp 3.17.0. Remove RUSTSEC-2026-0543, -0387 and -0620, whose recorded conditions are met; RUSTSEC-2026-0374 stays. rustix to 1.1.7. If the test fails with the new library, stop: the update waits and the exceptions stay.
- [ ] `cargo deny check`; the stdio, MCP and version-skew tests. After Task 18.

---

## Part D — the six test files

### Tasks 21 to 26: `assets`, `index`, `trash`, `jobs`, `comfy_client`, `lil-notes`' `runner`

**Files:** `crates/lil-core/tests/<name>/*.rs` and `crates/lil-notes/tests/runner/*.rs`, each declared in its root file with `#[path = "<name>/<part>.rs"] mod <part>;`.

| Task | File | Tests | Parts |
|---|---|---|---|
| 21 | `assets.rs` | 136 | import, status_log, tile_fields, marks, trust, restore, failures, instruction_names, events, open_runs |
| 22 | `index.rs` | 87 | rebuild, reconcile, stale, read_tools, filters, notes, orphans |
| 23 | `trash.rs` | 93 | restore, rejected_runs, hard_deletes, tools, whole_asset, restore_to, pipe |
| 24 | `jobs.rs` | 100 | records, lanes, retries, tools, filters, reruns, queue_controls, estimates |
| 25 | `comfy_client.rs` | 64 | submit, outputs, cancel, progress, errors, side_effects, withdraw, waited_out |
| 26 | `runner.rs` | 101 | run, git_files, build_record, landing, checks, after_landing |

- [ ] The fixture and every helper used by two parts stay in the root file.
- [ ] `no_stale_names.rs:70` and `:153` follow to `assets/instruction_names.rs` and `trash/restore.rs`; the comment at `store/versions.rs:65` follows too. `include_str!` in `runner/run.rs` gains one `../`.
- [ ] Repairs that touch one of these files come first. 21 and 23 share a file with Task 5: one after the other.

---

## Part E — faults found since the review

### Task 27: The approval report compares tests, not lines

**Files:** Create `crates/lil-cli/src/dev/test_compare.rs`. Modify `guard.rs`, `fix_check.rs`, `privacy.rs`, and the places that write a `Verdict` by hand (`merge.rs`, `hooks.rs`). All protected.

**Interfaces:**
```rust
pub(super) struct TestFn { pub name: String, pub path: String, pub attrs: String, pub body: String }
pub(super) struct Tests { pub found: Vec<TestFn>, pub unread: Vec<String> }
pub(super) struct Compared {
    pub removed: Vec<TestFn>, pub moved: Vec<(TestFn, TestFn)>,
    pub moved_changed: Vec<(TestFn, TestFn)>, pub switched_off: Vec<TestFn>, pub unread: Vec<String>,
}
pub(super) fn tests_in(path: &str, text: &str) -> Tests
pub(super) fn changed_tests(repo: &Path, base: &str, head: &str) -> Result<(Tests, Tests)>
pub(super) fn compare(old: &Tests, new: &Tests) -> Compared
```

- [ ] Spec: QA-021's line on warnings: "in Rust and QML; a test or line that only moved to another file is counted, not listed".
- [ ] `changed_tests` lists the changed files since the merge base without rename detection and reads `.rs` files and `tst_*.qml`. A Rust test runs from its attributes to its closing brace, read with `fix_check`'s `lex`; comments and layout don't count, all attributes do. A QML test is `function test_<name>(` to the closing brace at the same indentation; its `_data` function belongs to it.
- [ ] Pairs, one to one: the same file and name (not reported); another file with the same attributes and body (moved); another file, something differs (moved and changed); left over (removed). Switched off: `ignore` at the head that its partner didn't have. A file with more test markers than tests found is reported as unread.
- [ ] A line with a sleep, a retry or a lint suppression counts as moved when the same line left another file of this change, one for one.
- [ ] The report's lines:
  - "Warning: a test was removed in `<file>`: <name>"
  - "Warning: a test moved and changed: `<name>`, from `<file>` to `<file>`"
  - "Warning: a test was switched off in `<file>`: <name>"
  - "Warning: not every test in `<file>` could be read, so a removed one might not show here"
  - "Moved to another file without a change: <n> tests, and <n> lines with a sleep, a retry or a lint suppression."
  - "Warning: an event kind was taken off the list of all kinds ever declared: <row>" (`crates/lil-core/tests/event_registry.rs`)
- [ ] `names_a_changed_test`: a Rust or QML test counts only when no old test of that name has the same body.
- [ ] `-l0` after `-M` in `guard.rs`, `fix_check.rs` and `privacy.rs`: the limit is otherwise a setting of the PC.
- [ ] Tests, each red today: a removed QML test; a Rust test rewritten under a kept `#[test]` line; a file split in two with a sleep and an `#[ignore]` (no warning, one summary line); the same with one assertion changed, and with an added `#[ignore]` or `#[cfg]`; a `#[test]` inside a macro; `fix-check` refuses a test that only moved and accepts one that moved and changed; a removed event kind.
- [ ] By hand: the comparison over the last merged PR's range finds its 14 removed tests.

### Task 28: Damaged files are problems in Diagnostics

**Files:** `crates/lil-core/src/backup/integrity.rs`, `tools/integrity_tools.rs`, `diagnostics/mod.rs` (`VERIFIED_AT_ONCE`), `diagnostics/findings.rs` (`AT_A_WORKSPACE`), `crates/lil-protocol/src/codes_meta.rs`, `crates/lil-core/tests/failure_modes.toml`.

**Interfaces:** `pub struct Mismatch { pub kind: Kind, pub r#ref: Option<String>, pub path: String }`; `Report` gains `mismatched: Vec<Mismatch>` and `clean: bool`.

- [ ] Spec: Appendix L (the integrity pass), Appendix M (the background list, what raises each code, the codes a clean pass verifies at once).
- [ ] Reported through `EventBus::diagnostics_sink().at(…)` with `integrity.mismatch` and `Op::new("integrity.compare", &path)`: at the workspace for its files and database, at the core's process for the suite's. A clean cycle reports the pass. Project and asset ids go in the data, a path never does. The existing words are used; `found` and its events keep their meaning.
- [ ] Tests: three faults give one finding with three occurrences and no path; a dismissed finding comes back when the file is still damaged in the next full cycle; files put back verify it, one still wrong keeps it open; a failure-mode row. After Task 13.

### Task 29: A missing folder, a replaced record and the right word

**Files:** `crates/lil-core/src/index/reconcile.rs`, `store/write.rs`, `watch/mod.rs`; tests `index.rs`, `watch/tests.rs`, `watch.rs`.

- [ ] Spec: ARCH-079 ("a scan of a workspace whose folder is missing fails and changes nothing"), Appendix E (never `missing` while a replace is in progress).
- [ ] `reconcile::run` checks after its last look, before its last database call, that the root is still a folder; `walk_dir` returns the root's `NotFound`. Tests: warm, whole and scoped scans fail and change no row; a first build without the folder stays failed and heals.
- [ ] A recorded file that is gone while a live swap stands beside it is parked, not missing: `store::write::swap_in_progress(dir: &Path, name: &str) -> bool`. `Action::Missing` reads the row again and does nothing when it is no longer `missing`. Test `a_record_being_replaced_is_never_missing`, and the same for the watcher's event.
- [ ] The word "created" stays with a parked instruction file until it is announced, and a file found through its new folder takes the folder's word (`fn change_word(&self, path: &WsPath) -> Option<&'static str>`). Tests `a_file_found_through_its_new_folder_is_created` and `a_parked_instruction_file_keeps_its_word`; `the_watcher_reports_an_outside_change_to_one` waits for its events after the fence.

### Task 30: A note being saved is never missing

**Files:** `crates/lil-platform/src/fs.rs`, `crates/lil-notes/src/store.rs`.

**Interfaces:** `pub fn rename_over(from: &Path, to: &Path) -> io::Result<()>`.

- [ ] Test first: `a_state_file_missing_for_a_moment_is_read_again`.
- [ ] The rename with POSIX semantics first, `std::fs::rename` where a volume can't do it. Reads made without the note's lock try again for about 100 ms on "not found" or "access denied" while `note.json` exists; `save_draft` doesn't.
- [ ] `writes_are_atomic` in a loop of some hundred rounds, with and without the new rename. If the name still goes missing, its reader uses the store's own read. The comment promises only what holds.

### Task 31: A saved diagnostics bundle leaves nothing behind

**Files:** `crates/lil-core/src/diagnostics/bundle.rs`, `diagnostics/mod.rs`, `store/fsops.rs`.

- [ ] Spec: one sentence at `diagnostics.bundle_save` on the temporary file and the sweep.
- [ ] `DiagnosticsSources` gains `failpoints: Option<Arc<FailPoints>>`. The temporary name is `.<name>.lil-tmp-<pid>-<n>`, so two saves at once no longer say that a file is already there.
- [ ] Before a save, `fsops::sweep_dead_temps(dir: &Path)` removes from the chosen folder only plain files of exactly that form whose process is gone and that are over a day old. It never touches another form.
- [ ] Tests: `a_bundle_save_that_fails_leaves_nothing`, `a_save_sweeps_only_its_own_old_leftovers`.

### Task 32: A window that an agent opened stays open

**Files:** `crates/lil-mcp/src/launch.rs`; spec Appendix G (launches).

- [ ] Suite apps start through Task 14's `spawn_orphan`, still without taking the focus. Test: a stand-in app started by `open_in` lives on after a tree kill of the client.

### Task 33: Seventeen tests that leave their folder

**Files:** `crates/lil-core/tests/{desktop,engines,comfy_client}.rs` (9, 2 and 6 tests).

- [ ] Each fixture closes the databases it opened: `shutdown(self)`, as sixteen others do, with the telemetry shut down first. It ends with `TestEnv::close()` and expects `Ok`, so a leak fails the test. Afterwards the three files leave no new folder.

### Task 34: Twelve waits that can miss a fault

**Files:** `crates/lil-core/tests/{diagnostics_checks,diagnostics_envrecord,workspace_tools}.rs`; `telemetry/mod.rs`, `tools/workspace_tools.rs`, both lists of fail points.

- [ ] In `diagnostics_checks.rs` the quiet signal counts its reads; `async fn passes_behind(reads: &AtomicUsize)` waits for 20 more in place of every `PAUSE`. By hand: make a check run too early and see it fail.
- [ ] `Telemetry::waiting_for_samples(&self) -> usize` (the receiver count, as `WriteGate::waiting` has it) in place of 200 ms. The new fail point `workspace.before_switch` in place of 500 ms, with the spec's closed list.

### Task 35: Two more tests and a comment

- [ ] The thumbnail test's claim moves to a unit test of `Pool::acquire` with a paused clock; the whole-path test gets a limit no healthy machine reaches; the healthy item in the hung-item test gets 2 s.
- [ ] `a_rename_alone_leaves_the_flag_as_it_was` first awaits `verify_pending(usize::MAX)`: LILITH's own check held the file. `outside_rename` tries again for up to 5 s for scanners.
- [ ] The comment above `proof_sddl` (`crates/lil-platform/src/pipe.rs:226`) says what is tested: CI runs elevated and makes the labelled event; a server at Medium that sets an elevated client's event isn't tested.

### Task 36: Code that exists several times

**Files:** `crates/lil-schema/src/{time,content_hash}.rs`, the callers in `lil-core`, `lil-platform` and `lil-qt`; create `apps/lil-ui-kit/qml/core/Paths.js`.

- [ ] `hex`: `lil-schema`'s becomes public, `lil-core`'s eight copies go. `is_date`: one in `lil_schema::time` for the three. `localPath`: one in `Paths.js` for the four; an empty address reads as "".
- [ ] `days_from_civil`, `civil_from_days` and one strict date parser in `lil_schema::time` (Z or an offset, a real calendar, milliseconds). Second 60 is accepted and read as 59; 31 February is refused. Callers keep thin wrappers for their unit. `lil-cli`'s copy stays: it doesn't depend on `lil-schema`.
- [ ] One table test for the parser. A crate boundary that `module_deps.rs` or `dependency_boundaries.rs` refuses is a reason to leave that copy, not to widen the rule.

---

## Part F — the end

### Task 37: The roadmap, the old plan and the whole branch

- [ ] The roadmap's row for this plan, the pins, and what later plans take over: deploying restic with its unchanged licence, "you can unplug the drive now" with the eject button, repairing a damaged backup drive, sizes in new seals.
- [ ] Plan 6c's document no longer says that it waits for the owner's review (its line 5 and the first point of "Needs the owner").
- [ ] A review of the whole branch, the targeted tests of every changed file, `lil dev spec-report`, the private-label check over the tree, then one PR.
