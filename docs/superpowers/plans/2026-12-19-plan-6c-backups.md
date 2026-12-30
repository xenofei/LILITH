# Plan 6c — Backups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> Written from the owner's decisions of 2026-12-12 and brought up to date with the spec on 2026-12-19. Paths marked "(read at dispatch)" are fixed by the task's fact gatherer before its implementer starts, as in plan 4c.

> Changed later by plan RF (`2026-12-30-plan-rf-review-fixes.md`): retention also keeps every backup of the last 7 days (`--keep-within 7d`), and the staged copies and the integrity pass check databases in full (`integrity_check`, not `quick_check`). Where this document says otherwise, plan RF and the spec hold.

**Goal:** Encrypted, deduplicated backups, started by the owner in the app, of the workspace, the suite settings and the local data to a second drive, with restore into a side folder, the Backups panel's real state, an idle-time integrity pass, and an optional off-site copy (Backblaze B2 trialled first).

**Architecture:**
- **restic does the storing; the core does the deciding.** A pinned, hash-checked `restic.exe` is run as a child process with `--json`; one module (`crates/lil-core/src/backup/`) owns every call to it, maps its messages and exit codes, and is the only code that knows restic exists. Nothing else in the suite spawns it.
- **Two-phase run (OPS-074).** Phase 1 pauses writes for seconds and stages the small mutable set (SQLite copies made with `VACUUM INTO`, the loose logs) with a `stage-map.json`. Phase 2 backs up the live workspace and the stage, then runs a second pass with `--parent`; the second result is kept and the first forgotten.
- **Destinations are records, found by identity.** A drive destination is found by its volume GUID and a marker file (OPS-051), never by drive letter. The off-site destination is a second restic repository filled by `restic copy` from the drive's (OPS-052 to OPS-054), so the PC uploads what the drive already holds.
- **Part A is the drive, Part B the app, Part C the off-site copy.** Part A and Part B make a complete, shippable backup. Part C needs the owner's own account and keys for its trial (Task 16), so it is last and can ship separately (P6c-R2).
- **Backups are started by the owner (OPS-078).** A run starts from "Back up now" or `lil backup run`, so running, adding, removing and restoring are for the caller kinds `ui:*` and `cli`, and an agent session only reads; nothing runs on a timer, and no scheduled task or launcher is built (P6c-R16). (Owner decision 2026-12-21: adding a destination is for `ui:*` only.)
- **Tests never touch anything real (OPS-090).** Unit tests run against a stand-in `restic` built from `lil-testkit`; one suite runs the real pinned binary against temporary folders; nothing in any test reaches Task Scheduler, Credential Manager, a real destination or a real `suite.toml`.

**Tech Stack:** Rust 1.99.0 (MSVC), edition 2024; Qt 6.12.1 with Qt WebEngine 6.140.1, cxx-qt 0.10.0, KDDockWidgets 2.5.0; restic 0.20.0 (BSD-2-Clause, the `windows_amd64` release, pinned by SHA-256; P6c-R4); the `windows` crate features already in `lil-platform` plus those Task 3 names. No rclone, no VSS (backups run unelevated, OPS-077), no new Qt module.

**Spec:** `docs/superpowers/specs/2026-10-12-lilith-design.md`, §7.4 "Backups" and the rules listed below. Terms are those of `docs/GLOSSARY.md`. The plan follows roadmap row 6c (`docs/superpowers/plans/2026-10-12-roadmap.md`), as the owner's decisions of 2026-12-12 widened it.

**Execution method:** subagent-driven, as plan 4c: a fresh implementer per task, a task review, an independent audit, one integration branch (`plan-6c`) and one PR for the plan (two if Part C ships later, P6c-R2).

**Starts after:** roadmap row DR (the design review 2026-12) has merged. It carries the spec and roadmap text this plan relies on: ARCH-017 withdrawn, OPS-053 to OPS-055, OPS-080 and OPS-084 reworded for backups the owner starts, OPS-058's B2 milestone, OPS-082's reservation and OPS-087's restored-workspace id. In the roadmap's order of work, plan 6c runs now, in parallel with the Diagnostics foundation (DF), row 4f and the canvas plans.

The rules this plan implements, fully or in the part named:
- §7.4: OPS-049 to OPS-051 (the tool, the password and recovery sheet, the primary drive), OPS-061 to OPS-063 (never in a synced folder), OPS-071, OPS-072, OPS-074 to OPS-077 (what is backed up, the two-phase run, restore inside the side folder, partial backups, VSS only when elevated), OPS-078 (backups started by the owner, and the status line's age and 7-day warning; **not** its automatic option, and **not** OPS-079), OPS-080 and OPS-081 (retention, locks), OPS-084 and OPS-085 (the Backups panel and its warnings), OPS-087 (restore), OPS-090 (test isolation); with Part C: OPS-001, OPS-002, OPS-052 to OPS-057, OPS-059, and OPS-058's B2 preset;
- §3.6: OPS-084 is also what APP-133 points to; APP-134 (the backup status line), APP-091;
- §7.5: OPS-103's backups part (`lil doctor`: the drive, reconnecting from the recovery sheet);
- §2.3: CORE-034's "Damaged is not an edit" reservation, whose `damaged` files the integrity pass reports.

## Global Constraints

- **OPS-090:** no test reaches a real destination, Task Scheduler, Credential Manager, a real restic repository outside a temporary folder, or a real `suite.toml`.
- **Secrets:** the repository password and every access key are entered by the owner in the app or their own terminal and live in Windows Credential Manager. No agent, test, log line, event, diagnostics bundle or commit ever holds one. Agents never create an account or a key.
- **OPS-061:** a repository is never created inside a synced folder; the check runs before `init` and at every run.
- **OPS-051:** a drive is identified by volume GUID and marker file, never by letter.
- **OPS-081:** exit code 11 gets `restic unlock` and one retry; never `unlock --remove-all`.
- **OPS-059:** no cold or archive storage class.
- **No paid software is required** (OPS-001): the off-site copy is optional; everything else costs nothing.
- **No content rules:** nothing in this plan looks at, labels or filters what a file shows. File names and paths appear only in the Backups panel on this PC (a partial backup's file list, a restore's list); never in a log line, an event sent to an agent, or the diagnostics bundle.
- **The word "snapshot" is not used in the UI** for a backup (the glossary reserves it for autosaves). The UI says "backup"; code may say `snapshot_id` only where it maps restic's JSON (P6c-R9).
- **Fail points** this plan adds to the closed lists (`NAMES` in `crates/lil-core/src/store/failpoints.rs` and in `crates/lil-testkit/src/failpoints.rs`): `tools.before_finished` (in the dispatcher, after a call's idempotency row is finished and before its tool's `finished` hook), `tools.result_too_large` (an error at the line cap makes a mutating tool's `ok` count as too large to send), `tools.before_unsettled_release` (in the dispatcher, when a call ended before its tool's `finished` hook, before its stored idempotency row is released: the release waits while it errs, a minute at most), `tools.before_replay_hook` (in the dispatcher, when a retry's key finds a stored `ok` whose tool has a `replay` hook, after the row was read and before the hook is asked: the replay waits while it errs, a minute at most), `tools.row_release` (an error makes the release of an undone call's idempotency row fail, in the dispatcher and in a tool's later release), `backup.before_delivery_wait` (in an add that made the password, after its answer was stored and before it waits to know the answer reached the app: it waits while it errs, a minute at most), `backup.run_submitted` (in `backup.run`, after its job was submitted and before the call announces it), `backup.run_claimed` (in a `backup.run` job, after it claimed the run and before its first destination: the job waits while it errs, a minute at most), `backup.run_ended` (in a `backup.run` job, after it released the run and before its end change is queued: the job waits while it errs, a minute at most), `backup.run_never_ran` (in the completion of a `backup.run` job that never ran, after it released the run and before its end change is queued: it waits while it errs, a minute at most), `failpoints.hold_ran_out` (hit when a hold at one of these fail points, the core waiting while it errs, a minute at most, ran out instead of being released by the test; its result is ignored), `backup.before_unseen_undo` (when a new drive's recovery sheet wasn't acknowledged by the app that asked, before the core undoes the add: an error skips that undo, as if the core had stopped there), `backup.before_unseen_clear` (after the app that asked acknowledged a new drive's recovery sheet with `backup/sheet_shown`, before the add drops its entry and is announced: the add waits while it errs, a minute at most), `backup.sheet_late` (an error makes `backup/sheet_shown` count as late, as if the add's wait for it had ended: it is refused and the add undone), `backup.sheet_answer_lost` (an error makes the core close the connection of a `backup/sheet_shown` it took instead of answering it, so the app can't tell whether it was heard), `backup.sheet_request_lost` (an error makes the core close the connection of a `backup/sheet_shown` before it weighs it, so the add's wait ends as for a caller that left), `backup.before_sheet_decision` (in `backup/sheet_shown`, before the acknowledgement is weighed against the end of the add's wait: it waits while it errs, a minute at most), `backup.before_add_state_records` (in `backup/add_state`, after it read which drives are hidden and before it reads the records: a test runs code there, and an error changes nothing), `backup.before_gone_check` (in a replay of a stored `backup.destination_add`, after it read that the drive is hidden and before it checks it by name: a test runs code there, and an error changes nothing), `backup.before_left_retry` (in a retry of the new drives a start left, with the destinations' lock held and before anything is decided: a test runs code there, and an error changes nothing), `backup.left_look` (at each look of that retry, before it reads whether one is due: a test counts the looks there, and an error changes nothing), `backup.before_remove_lock` (in `backup.destination_remove`, before it waits for the destinations' lock: a test runs code there, and an error changes nothing), `backup.mark_cleared` (in `backup/sheet_shown`, once the add's mark is cleared and before the add is decided: a test runs code there, a fault included, and erring the clear reports an error though it committed), `backup.mark_read` (as the core reads whether an open add's mark is on disk to decide it: erring, the mark can't be read), `workspace.pending_keys_released` (in the workspace hub's open of a workspace, after the keys still pending there of new drives' adds undone while it wasn't open read-write were released, and before the rest of the open: a test runs code there, and an error changes nothing), `backup.unseen_clear` (an error makes a new drive's mark fail to clear), `backup.unseen_flag` (an error makes `backup.destination_remove`'s flag on a new drive's mark fail: nothing is removed), `backup.key_release` (an error makes the release of an unseen add's idempotency key fail: at the start or in a retry, where the core releases it at once (its key in the suite `state.db`, or in a workspace open read-write here), the drive is left as it is, held; as a workspace opens, or in its retry every minute, the key is refused till it is released), `backup.key_unheld` (once an unseen add's released key is no longer held, in a retry of the new drives a start left, or as a workspace's pending keys are released, as it opens or in its retry every minute: a test runs code there, and an error changes nothing), `backup.unseen_read` (an error makes the new drives' marks unreadable, at the core's start, at `backup.destination_remove`'s read, and as a workspace opens or in its retry every minute, where every replay of a stored `backup.destination_add` there is then refused), `backup.before_unseen_pass` (at the core's start, before its pass over the new drives a stopped core left marked: the pass waits while it errs, a minute at most), `backup.learned_read` (an error makes what a drive's runs learned unreadable for `lil doctor`'s backup checks; Task 13), `restore.before_fill_rename` (after a restored workspace's local data was copied into its temporary folder, before that folder is renamed into place; Task 10) `integrity.mid_hash` (in an integrity step, after a file's first block is read: the step waits while it errs, a minute at most; Task 14) `integrity.mid_check` (in an integrity step, as a database's `quick_check` starts: the step waits while it errs, a minute at most; Task 14), `integrity.idle_look` (in the integrity pass's idle look, once it found nothing holding the pass off: a test runs code there, and an error changes nothing), `integrity.look` (at each look of the integrity pass's idle steps, whatever holds the pass off: a test counts the looks there, and an error changes nothing) and `integrity.cycle_done` (in an integrity step, once the end of its cycle was saved: a test runs code there, and an error changes nothing).
- **Commands:** `CARGO_BUILD_JOBS=4`, never `--workspace`, targeted tests only; CMake and CTest through `tools/dev-shell.ps1`; commits with `TZ=UTC`.
- Nothing personal in any file or commit: no names, emails, local user paths, hardware model names, drive letters of this PC, UTC offsets.

## Owner decisions recorded for this plan

All of 2026-12-12 unless dated otherwise:

- **Backups now:** the plan starts in parallel with the other plans, to a second drive first.
- **Model files:** backups include model files that have no download source.
- **Off-site store:** Backblaze B2, replacing the earlier Hugging Face choice. Any store the backup tool can reach is accepted; B2 is trialled first. Everything is encrypted on the PC before it leaves. The owner creates the account and both keys and enters them.
- **Integrity pass:** an idle-time integrity pass over sealed files and databases ships with this plan.
- **No git host for workspaces:** nothing here pushes a workspace anywhere but a backup destination.
- **Local first:** local backups ship on their own if the off-site trial has not been run; the off-site copy follows as a second pull request.
- **Model files off-site:** off until the owner switches "Include model files" on for a destination, with the size and monthly cost shown first.
- **The owner's own backup tests wait:** the off-site trial waits on the owner; the trial (Task 16) and with it Part C are a pending to-do, delayed until the owner says otherwise. The owner's hands-on checks of local backups (the first real backup and restore) also wait until the app is fleshed out or the owner is ready. Parts A and B are still built and checked by automated tests.
- **The restic download:** approved. Task 2 states the file name, the source and the size when it runs.
- **Manual only:** a backup runs only when the owner starts it in the app. No scheduled task is created on the PC and no launcher is built. Automatic backup is an option for later.
- **One PC per workspace** (owner decision 2026-12-18): there is no sync between machines, so nothing here plans for a second machine writing to the same repository.

## Rulings (plan-writer, 2026-12-12; updated 2026-12-19)

Format: what, why, cost if wrong.

- **P6c-R1** The spec is completed first (Task 1): a new appendix, "Backups (plan 6c clarification)", fixes every name and shape below; OPS-049 (the pin) and Appendix B.3's restic line are amended; the integrity pass gets one new rule id in §7.4 (the next free OPS id, read at Task 1; OPS-109 on 2026-12-19). OPS-058 (B2 as an M1 preset) and OPS-072 (model files with no download source) were already amended by the design review 2026-12 and are not touched again. Why: QA-029, spec before code. Cost if wrong: a later docs change renumbers one rule.
- **P6c-R2** One plan, and Part C may ship as a second PR. If the B2 trial (Task 16) has not been run by the owner when Parts A and B have passed their audits, the plan's PR carries Parts A and B, and Part C moves to a follow-up branch with the same task numbers. Why: local backups must not wait on an account only the owner can make. Cost if wrong: one extra merge. Confirmed by the owner on 2026-12-12 ("Local first").
- **P6c-R3** The off-site repository is filled by `restic copy` from the drive's repository, as OPS-052 to OPS-055 say: the pending-copy list is retried at every backup the owner starts, and a run backs up to the off-site destination directly only when the drive is absent and was last seen more than 3 days ago. Why: one upload of data the drive already has; identical backups in both places. Cost if wrong: a drive that is often absent uploads directly, which the fallback already covers.
- **P6c-R4** restic 0.20.0, not the spec's 0.19.1. Checked on 2026-12-18 on the official GitHub releases page: 0.20.0 (released 2026-11-19) is the latest release, with no newer patch release or pre-release; the repository's licence is BSD-2-Clause. The asset list did not load in that check, so Task 2 reads the `windows_amd64` asset's name, size and SHA-256 from the release itself. Why: no repository exists yet, and 0.20.0 adds `prune --json`. Task 2 re-reads the latest release; a newer patch release of 0.20 is taken, anything else stops and asks. Cost if wrong: a pin change through the dependency lanes.
- **P6c-R5** SQLite copies use `VACUUM INTO` into the stage folder while writes are paused, then `PRAGMA quick_check` on the copy; rusqlite's `backup` feature stays off. Why: a consistent copy with no new feature, and the pause removes the only weakness (a power loss mid-copy leaves a file the check rejects and the run fails cleanly). Cost if wrong: switch to the backup API in one function. OPS-071's "made with SQLite online backup" is reworded to this in Task 1.
- **P6c-R6** `.trash/` is backed up with the rest of the workspace (OPS-071 as written). The 30-day and 90-day purges do not interact with retention: a file purged from the trash stays in older backups until retention drops them.
- **P6c-R7** Restore always goes into a side folder (OPS-087) and is verified there against the manifests' SHA-256 values. Bringing work back: a restored whole workspace can be opened as a workspace from the side folder, and its id then follows OPS-087's clarification (a copy beside the original gets an id of its own; in place of a lost original it is that workspace again); a restored file or asset is brought back by the owner through the existing import paths (the Inbox, "Save to project"). This plan adds no in-place merge of a restored asset into a live workspace. Local data on a whole-workspace restore (OPS-087, which protects live data): a restored workspace opened beside the original gets a new local data folder of its own (CORE-005), which has never been live, and the restore fills it from the backup's staged copy, so the backed-up state is kept (its `index.db` is rebuilt, since OPS-072 leaves it out); one put in place of the original keeps the original's live local data folder, unchanged, on the original's volume, and on another volume gets a new one filled from the staged copy too. The staged copy also stays in the side folder. Nothing is written into a live local data folder or over any original path, and no step replaces or trashes one. Task 10 tests both. Why: sealed versions are immutable and ids must not collide; the import paths already make new assets safely. Cost if wrong: a later task adds "restore this asset in place".
- **P6c-R8** Pre-migration and pre-risky backups are not in this plan. The `state.db` copy before every schema migration (OPS-082, OPS-083) is fixed in roadmap row DR, before this plan starts; the copy to the primary drive, workspace-format metadata and `pre-risky` go to the first plan that ships a workspace-format migration, a cascade or a bulk delete (OPS-082's reservation, a roadmap carry row). The retention command already carries their tags (OPS-080). Cost if wrong: that later plan builds them first.
- **P6c-R9** UI word for one restic snapshot: **"backup"** ("Backup of 12 December, 14:03"). The glossary gains "Backup", "Restore", "Repository" and "Recovery sheet" in Task 1.
- **P6c-R10** The status line with no destination reads "No backups yet: your work exists only on this disk" (the roadmap's wording); the placeholder "backups arrive in a later version" goes with Task 12. With a destination on the same physical disk as the workspace the plan refuses to create it and says why (a repository on the same disk is no backup).
- **P6c-R11** Model files with no download source are those of the model registry whose entry records no source (OPS-072); they go to the drive destination as their own backup set (tag `models`), and off-site only when the owner turns "Include model files" on for that destination, with the size and the monthly cost shown first (off by default). Why: B2 is paid by size, and model files are large. Cost if wrong: one default flips. Confirmed by the owner on 2026-12-12 ("Model files off-site"). Task 15 needs the model registry's reader; if plan 6a has not built it when Task 15 is reached, Task 15 waits for it and does not hold the PR (it joins Part C's branch).
- **P6c-R12** The off-site job key has no delete right; `forget` and `prune` on the off-site repository run only in an owner-started action that asks for the owner-held full key and does not store it. A lifecycle rule (hidden files deleted after 30 days) is set by the owner on the bucket; the app shows the exact rule to set and checks it where the job key can read it. Why: a stolen PC key or a faulty job cannot destroy the off-site copy. Cost if wrong: hidden data is billed for 30 days.
- **P6c-R13** Whether B2 is reached through restic's S3 backend or its native `b2:` backend is decided by the trial (Task 16): S3 if a key without `deleteFiles` completes a backup and a `copy` there, else native. Why: restic recommends S3 for B2, but the no-delete behaviour through S3 is undocumented.
- **P6c-R14** The idle-time integrity pass re-hashes sealed files against their manifests and runs `PRAGMA quick_check` on the databases, in small resumable steps, only while the app is idle and no job, backup or Sync runs. It reports and never repairs; a file CORE-034 marks `damaged` is one of its findings, with "Restore from backup" as the action. Why: the owner's decision ("Integrity pass"); a repair needs a backup the owner chooses. Cost if wrong: none to data.
- **P6c-R15** The real pinned restic is fetched by a developer command (`lil dev fetch-tools`, Task 2) that downloads the official release asset and refuses any file whose SHA-256 is not the pinned one. The download on this PC is approved (owner decision 2026-12-12, "The restic download"); adding its step to the CI workflow needs the owner, since only the owner commits workflow files. Until CI has the step, the real-restic suite runs locally and in the Sandbox runner only.
- **P6c-R16** No schedule in this plan (owner decision 2026-12-12, "Manual only"): no Task Scheduler entry, no launcher, no `backup.schedule` tool, no `--scheduled` flag, no "next run". The design review 2026-12 withdrew ARCH-017, reworded OPS-078 and moved the launcher's roadmap carry rows to later; OPS-079 stays an M0 result. What replaces the schedule: the status line says how old the last backup is, and turns to a warning after 7 days without one; nothing notifies or nags. Retention runs after every backup; the monthly `check` runs with the first backup after it is due (OPS-080). Cost if wrong: the automatic option is designed again later from OPS-078's kept design.

## Number registry

Read on `main` at Task 1, which stops if any "Now" value differs from what its fact gatherer finds (DF and row 4f run in parallel and may take the next appendix letter or spike number first).

| Item | Now (2026-12-19) | Plan 6c allocates | Task |
|---|---|---|---|
| Rule ids | read at Task 1 (1144 today, `EXPECTED_RULE_COUNT`) | +1 (the integrity pass) | 1 |
| Spec appendix | K (plan 4e) | the next free letter (L), "Backups (plan 6c clarification)" | 1 |
| Spike document | 14 | the next free number (15), "Off-site trial" | 16 |
| Tools | read at Task 1 | `backup.status`, `backup.destinations`, `backup.destination_add`, `backup.destination_remove`, `backup.run`, `backup.list`, `backup.restore`, `integrity.status`, `integrity.run` | 7, 10, 14 |
| Topic | — | `backups` (event `backup_changed`) | 7 |
| Error codes | read at Task 1 | `backup.no_destination`, `backup.destination_missing`, `backup.synced_folder`, `backup.same_disk`, `backup.busy`, `backup.partial`, `backup.wrong_password`, `backup.password_differs`, `backup.tool`, `integrity.mismatch` | 1, 7 |
| Crates | 12 | none (P6c-R16) | — |
| Bundled tools | none | restic 0.20.0 (pin file `tools/pins/restic.toml`) | 2 |

## Names that are contracts (the appendix's source)

Task 1 fixed these names in the spec's Appendix L; where this list and Appendix L differ, Appendix L governs.

- **Destination record** (suite settings, table `backup.destinations`, keyed by id `dst_<8 hex>`): `kind` (`drive` | `b2`), `label`, `created`, `repo_id` (restic's); for `drive`: `volume_guid`, `marker` (the marker file's id), `path` (repository folder relative to the volume root, default `LILITH-Backups\<repo_id>`); for `b2`: `endpoint`, `bucket`, `prefix`, `backend` (`s3` | `b2`), `include_models` (bool, default false). No secret is ever in the record: secrets are Credential Manager entries named by the destination id.
- **Marker file:** `<repository folder>\.lilith-destination.json` `{ "id": "dst_…", "repo_id": "…", "created": "…" }`.
- **Backup sets and tags:** `manual` (the workspace, the settings, the staged local data; every run of this plan), `models` (P6c-R11); `scheduled` is reserved for the later automatic option and kept by the same rule (OPS-080). Every run carries `--host <machine id>`.
- **Stage folder:** `%LOCALAPPDATA%\LILITH[-<channel>]\backup-stage\` with `stage-map.json`: `{ "version": 1, "made": "…", "roots": { "<token>": "<the folder's path as backed up>" }, "items": [ { "staged"?: "<relative path in the stage>", "live"?: "<token path>", "restores_to": "<token path>", "kind": "sqlite" | "file" | "folder", "sha256": "…" | null } ] }`. Each item has exactly one of `staged` (the small mutable set, copied during the write pause) and `live` (an append-only or content-addressed folder backed up where it lives, `sha256` null). `restores_to` uses tokens (`<workspace>`, `<data>`, `<local>`, `<workspace-local>`), never an absolute path; `roots` is the map's only absolute path.
- **The password:** restic gets it through `--password-command "<lil.exe>" backup password-command <destination id>`, which asks the core with `backup/password` (capability `backups.v1`); the core answers only to a restic it started for an open operation, matched by the pipe client's parent process, and refuses anything else with `caller.not_allowed`. `lil backup reconnect` hands a recovery sheet's password to the core with `backup/reconnect`; one password covers every destination (`backup.password_differs` otherwise).
- **What is backed up, and what never is:** OPS-071 and OPS-072 with P6c-R11; the exclude list is one function with a test row per line of both rules.
- **`backup.status` answer:** `{ "state": "none" | "ok" | "running" | "warning" | "failed", "line": "<the status line>", "destinations": [ { "id", "kind", "label", "seen": bool, "last_ok": "…"|null, "last_run": { "at", "outcome": "ok"|"partial"|"failed", "code": "<error code>"|null, "message": "…"|null, "failed_step": "retention"|"prune"|"check"|null, "partial_count": n }|null, "size_bytes": n|null, "pending_copies": n, "monthly_cost": { "amount", "currency" }|null, "protection": "this PC" | "off-site, no delete key" } ], "running": { "destination", "phase": "staging"|"backup"|"second pass"|"retention"|"copy"|"check", "percent": n|null }|null }`.
- **Starting a run (P6c-R16):** a run starts from "Back up now" in the Backups panel or `lil backup run`; when an off-site destination exists its copy follows the drive backup in the same run.
- **Retention (OPS-080):** `forget --group-by host,tags --tag manual --keep-daily 7 --keep-weekly 4 --keep-monthly 12`, the same for `models`; `--tag pre-migration --tag pre-risky --keep-within 90d` (one `--tag` each: restic reads `--tag a,b` as both tags); then `prune` on the drive; a monthly `check --read-data-subset` (the sample size fixed in Task 6), run with the first backup after it is due.
- **Exit codes:** 0 ok; 3 partial (shown with the file list, OPS-076); 10 `backup.destination_missing`; 11 unlock and one retry (OPS-081); 12 `backup.wrong_password`; anything else `backup.tool` with restic's last JSON error message, paths removed.
- **Words:** "No backups yet: your work exists only on this disk"; "Backup drive not seen for 7 days"; "No off-site copy: your backups are all in this room"; "Backed up <when>"; "Partial backup: N files could not be read"; "A backup can't live on the disk it protects"; "This folder is synced by <provider>: a backup can't live there". Every other sentence is fixed in the appendix by Task 1.

## Review Focus

1. **A backup that can't be restored.** Staged SQLite copies that are consistent alone but not with each other or with the files (a write between the pause and the copy); `stage-map.json` missing an item. Test (Task 5, Task 10): back up while a writer runs, restore, open the restored workspace with the core, run the integrity pass on it: clean.
2. **The wrong drive.** A second volume on the same physical disk; a drive whose letter changed; a different drive that got the old letter; a marker file copied to another drive (the GUID disagrees). Test (Task 3): each is refused or found by identity.
3. **A run that never ends or runs twice.** A run started in the app while one started from the command line is out; the PC sleeping mid-run; restic killed; a stale lock (exit 11); the app closed mid-run. Test (Task 6): one run at a time, a killed run leaves a state the next run recovers, a stale lock is unlocked once.
4. **A secret that leaks.** The password or a key in a process command line, an environment block that outlives the child, a log line, an event, a crash dump of restic's JSON, the diagnostics bundle. Test (Task 4, Task 17): the stand-in records what it was given; a grep of every log, event and bundle after a full run finds neither.
5. **A restore that overwrites.** A side folder that already exists, lies inside the workspace, inside a synced folder, or on a volume without room. Test (Task 10): each is refused before restic runs; nothing outside the side folder is written.

## Diagnostics this plan adds

- **Findings:** each mismatch the integrity pass finds (a changed, missing or `damaged` sealed file, or a database failing `quick_check`) is a finding (QA-106, QA-123), code `integrity.mismatch`, placed by DF's `Place::new` (no path under the user profile, PDF-R7). This plan keeps `integrity.status` for its own panel and also reports each mismatch through DF's `Diagnostics::report` once DF's findings store has landed (Task 19, after DF's Task 9).
- **Events:** `backup_changed` on the `backups` topic (Task 7); the integrity pass's `integrity.mismatch` event (Task 14).
- **Error codes:** those of the Number registry.
- **Detectors and diagnostics checks:** none beyond the integrity pass and `lil doctor`'s backup checks (Task 13).

---

## Part A — the drive

### Task 1: The spec, the appendix and the test plan

**Files:** Modify: `docs/superpowers/specs/2026-10-12-lilith-design.md` (OPS-049, OPS-071's SQLite copy wording, Appendix B.3's restic line, the new integrity rule, §2.11's tool table, the new appendix), `docs/GLOSSARY.md`, `docs/superpowers/plans/2026-10-12-roadmap.md` (row 6c, if a value it names moved), `crates/lil-cli/src/dev/spec_report.rs` (`EXPECTED_RULE_COUNT`), `crates/lil-protocol` error codes (read at dispatch), `crates/lil-spec-tests` (one ignored test per rule, named for it).

**Interfaces:** Produces: every name in "Names that are contracts", as spec text; the error codes; the number registry's "Now" column verified.

- [ ] Verify the number registry; stop if a value moved.
- [ ] Write the amendments and the appendix from the section above; add the glossary terms (P6c-R9).
- [ ] Add the error codes and their `codes::ALL` test row.
- [ ] `cargo run -q -p lil-cli -- dev spec-report`: 0 dangling, 0 private; the rule count is the new one.
- [ ] Commit: `docs: backups, as plan 6c builds them (Appendix <letter>)`.

### Task 2: The pinned tool

**Files:** Create: `tools/pins/restic.toml` (version, asset name, SHA-256, the release's signing-key fingerprint), `crates/lil-cli/src/dev/fetch_tools.rs`, `crates/lil-testkit/src/bin/lil-test-restic.rs` (the stand-in). Modify: `crates/lil-cli/src/dev/mod.rs`, `crates/lil-platform/src/env.rs` (`Env::tool_path("restic")`: the install folder's `tools\restic.exe`, or the developer cache).

**Interfaces:** Produces: `fetch_tools::verify(path, pin) -> Result<(), PinError>` (SHA-256 only; the download is the command's, the check is this function's); `Env::tool_path(name) -> Option<PathBuf>`; the stand-in: reads `LIL_TEST_RESTIC_SCRIPT` (a JSON file of `{ "args_contain": [...], "stdout": [...], "exit": n }` rows), appends each call's arguments and the names of the environment variables it saw (never their values) to `LIL_TEST_RESTIC_LOG`.

- [ ] Tests: a file with the pinned hash passes; one byte changed fails; a pin file without a hash fails; the stand-in replays a script and logs a call.
- [ ] Implement. The download uses the release URL built from the pin; it writes to a temporary name and renames only after `verify`.
- [ ] The first real download is approved (P6c-R15): say the file name, source and size in the hand-back.
- [ ] Commit.

### Task 3: Volumes, the marker and the synced-folder check

**Files:** Modify: `crates/lil-platform/src/volume.rs`, `crates/lil-platform/src/fs.rs` (the synced-folder check of OPS-062, completing `cloud_sync_root`). Create: `crates/lil-core/src/backup/mod.rs`, `crates/lil-core/src/backup/drive.rs`.

**Interfaces:** Produces: `volume::volumes() -> Vec<Volume { guid: String, root: PathBuf, disk: Option<u32>, fixed: bool, free_bytes: u64 }>`; `volume::disk_of(path) -> Option<u32>`; `fs::synced_by(path) -> Option<SyncProvider>` (Cloud Files sync root, the OneDrive and Dropbox configuration, Google Drive, online-only attributes on the folder); `drive::find(record, &[Volume]) -> Found { Here(PathBuf) | Absent | Imposter }`; `drive::candidates(workspace, &[Volume]) -> Vec<Candidate { volume, why_not: Option<WhyNot> }>` (`SameDisk`, `Synced(provider)`, `NoRoom`, `NotFixedOrRemovable`).

- [ ] Tests (Review Focus 2), with volumes injected: same disk number refused; a record's GUID on another letter is `Here`; the marker under another GUID is `Imposter`; no marker is `Absent`; each `synced_by` source from a fixture folder; a path under a synced root at any depth.
- [ ] Implement; the Windows calls sit behind the injected list so no test needs a second drive.
- [ ] Commit.

### Task 4: The restic runner and the password

**Files:** Create: `crates/lil-core/src/backup/restic.rs`, `crates/lil-core/src/backup/secret.rs`. Modify: `crates/lil-cli/src/user/mod.rs` and a new `crates/lil-cli/src/user/backup.rs` (only `lil backup password-command <destination>` in this task).

**Interfaces:** Consumes: `Env::tool_path`. Produces: `Restic::new(exe, repo: RepoAddr, password_command: Vec<String>, extra_env: SecretEnv)`; `Restic::run(args, on_message: impl FnMut(Message)) -> Outcome { Ok | Partial(Vec<PathBuf>) | NoRepo | Locked | WrongPassword | Failed { message } }`; `Message` for restic's `status`, `summary`, `error`; `secret::Store` trait (`get(name)`, `set(name, value)`, `remove(name)`) with the Credential Manager implementation and an in-memory one for tests; `secret::new_password() -> Secret` (32 random bytes, base32, grouped in fours for the recovery sheet).

- [ ] Tests with the stand-in: each exit code maps to its `Outcome`; an unknown code is `Failed`; a `status` stream is parsed across split lines; the child gets the password only through `--password-command`; the access key reaches the child only as environment variables of that child; **neither appears in the logged arguments**; `Failed.message` has no path in it; `password-command` prints nothing when its output is a console.
- [ ] Implement. The child is started with no console window and a job object that ends it with the core.
- [ ] Commit.

### Task 5: Staging (phase 1)

**Files:** Create: `crates/lil-core/src/backup/stage.rs`. Modify: the core's write gate (read at dispatch: where the dispatcher serialises writes), `crates/lil-core/src/state/mod.rs` (a `vacuum_into(path)` on the state connection).

**Interfaces:** Produces: `stage::make(ctx) -> Result<Staged { folder, map: StageMap, paused_ms: u64 }>`; `StageMap` as in the contracts; `stage::overlay(map, staged_folder, targets: &Tokens) -> Result<()>` for restore, every target inside the restore's side folder or a restored workspace's new local data folder (OPS-075, OPS-087).

- [ ] Tests: every OPS-071 part-3 item is in the map; nothing of OPS-072 is; a writer blocked during the pause resumes after; the staged databases pass `quick_check` and agree with each other (a row written before the pause is in both, one written after is in neither); a failed copy removes the stage and fails the run; the pause is logged in milliseconds; `overlay` restores each kind to its token path and refuses a path that leaves the target, or a target outside the side folder and the new local data folder.
- [ ] Implement (P6c-R5).
- [ ] Commit.

### Task 6: A run, retention and the monthly check (phase 2)

**Files:** Create: `crates/lil-core/src/backup/run.rs`, `crates/lil-core/src/backup/exclude.rs`, `crates/lil-core/src/backup/retention.rs`, `crates/lil-core/src/backup/records.rs` (destination records in the suite settings, through `crates/lil-core/src/settings`).

**Interfaces:** Consumes: Tasks 3, 4, 5. Produces: `run::backup(ctx, destination, tag) -> RunResult { outcome, backup_id, bytes_added, files_unread: Vec<PathBuf>, ms }` (stage, first pass, second pass with `--parent`, forget the first, record `last_ok`); `exclude::list(workspace, env) -> Vec<String>`; `retention::run(ctx, destination)`; `retention::check_due(record, now) -> bool`; `records::{load, save, add, remove}`; a core-wide `BackupLock` so one run exists at a time and Sync (OPS-037) never overlaps it; both pause writes (ARCH-084).

- [ ] Tests with the stand-in (Review Focus 3): the exact argument lists of both passes, the forget and the retention commands; a second run while one is out answers `backup.busy`; exit 11 unlocks once and retries once; exit 3 gives `Partial` with the files; a killed first pass leaves no half-recorded state and the next run succeeds; the synced-folder and drive checks run before restic and stop the run with their codes; `check_due` at 29, 31 and 400 days.
- [ ] One suite with the real restic in temporary folders (`#[ignore = "restic"]`): init, run twice, change a file, list, retention, check; the repository opens with the generated password only.
- [ ] Implement.
- [ ] Commit.

### Task 7: The tools, the topic and the status line's source

**Files:** Create: `crates/lil-core/src/tools/backup_tools.rs`. Modify: `crates/lil-core/src/tools/registry.rs`, `crates/lil-core/src/tools/topics.rs`, `crates/lil-core/src/confirm` (the two confirmations below), `apps/lil-ui-kit/tests/CoreShapes.js` (the answers, read from the code).

**Interfaces:** Produces these tools of the number registry (`backup.restore` is Task 10's): `backup.status` and `backup.destinations` and `backup.list {destination}` are reads; `backup.run {destination?, tag?}` is a job (progress on `job:<id>`, phases as in the status answer); `backup.destination_add {kind: "drive", volume_guid, label}` makes the password on first use, the repository and the marker, and needs a confirmation; `backup.destination_remove {id}` forgets the record and never deletes the repository, with a confirmation that says so; the `backups` topic sends `backup_changed` after every state change. Backups are owner-started (OPS-078): an agent session (MCP or the assistant) may call the reads only; `backup.run`, `backup.destination_add`, `backup.destination_remove` and `backup.restore` are for the caller kinds `ui:*` and `cli`. (Owner decision 2026-12-21: adding a destination is for `ui:*` only.)

- [ ] Tests: each tool's answer against the appendix; who may call what; `backup_changed` after add, run start, run end, removal; the status states (`none`, `ok` with the backup's age in the line, `warning` after 7 days without a backup or with the drive unseen, `failed`).
- [ ] Implement.
- [ ] Commit.

### Task 8: `lil backup`

**Files:** Modify: `crates/lil-cli/src/user/backup.rs`.

**Interfaces:** `lil backup status | run [--destination <id>] | list <id>`. `run` needs a running core (it starts none), runs every destination in order unless one is named, shows progress, and exits 0, 3 (partial) or 1.

- [ ] Tests through the CLI's test harness against a test core: each subcommand's output and exit code; `run` with no destination says so and exits 1.
- [ ] Implement.
- [ ] Commit.

## Part B — the app

### No Task 9: automatic backup is not built

Backups are started by the owner (owner decision 2026-12-12, P6c-R16), so this plan builds no scheduled task, no launcher, no `backup.schedule` tool, no `lil backup --scheduled` and no switch in the panel. Should the owner ask for automatic backup later, its starting points are OPS-078's kept design, `docs/spikes/09-scheduled-task.md` and the roadmap's two "later" carry rows (the console flash, and the re-test on a standard account). The number 9 is left unused so the task numbers stay as the owner reviewed them.

### Task 10: Restore

**Files:** Create: `crates/lil-core/src/backup/restore.rs`. Modify: `backup_tools.rs`, `crates/lil-cli/src/user/backup.rs` (`lil backup restore <destination> <backup id> [--path <workspace-relative>] --to <folder>`).

**Interfaces:** Produces: `backup.restore {destination, backup_id, what: {"kind": "workspace" | "project" | "asset" | "file", "ref"?: …, "path"?: …}, to}` as a job answering `{ folder, files, bytes, verified: n, mismatched: [paths], overlay: bool }`; `restore::plan(what, map) -> Vec<Include>`; verification of every restored sealed file against its manifest; for a whole-workspace restore, `overlay` puts the staged workspace items into the restored workspace inside the side folder, so it opens as a workspace whose id then follows OPS-087, and keeps the staged local data and settings in their own folders in the side folder; when the restored workspace is opened beside the original, or in place of it on another volume, its new local data folder is filled from that staged local data. Nothing is written outside the side folder and the new local data folder, and no live local data folder is written, replaced or trashed (P6c-R7).

- [ ] Tests (Review Focus 1 and 5): `to` existing and not empty, inside the workspace, inside a synced folder, or without room is refused before restic runs; the includes for each `what`; a mismatched hash is listed and the job ends `partial`; with the real restic: back up under a running writer, restore the workspace, open it with a test core, integrity clean; opening the restored workspace beside the original registers it as a copy with an id of its own (OPS-087, CORE-005) whose new local data folder holds the staged `state.db`; opening it in place of a lost original on the original's volume leaves the original's local data folder unchanged byte for byte; in both, the staged local data is still in the side folder and nothing outside the side folder and the new local data folder changed.
- [ ] Implement (P6c-R7).
- [ ] Commit.

### Task 11: The Backups panel

**Files:** Modify: `apps/lil-ui-kit/qml/panels/backups/BackupsPanel.qml`. Create: `apps/lil-ui-kit/qml/panels/backups/DestinationCard.qml`, `AddDrive.qml`, `RecoverySheet.qml`, `RestoreView.qml`, `apps/lil-ui-kit/tests/tst_backups.qml`, a grab file.

**Interfaces:** Consumes: Task 7's tools and topic, Task 10's restore. The panel shows, per destination, OPS-084's fields (APP-133 points to it) from `backup.status`; the warnings of OPS-084 and OPS-085; "Back up now"; "Add a backup drive" (the candidates of Task 3 with each refusal's reason in words; a confirmation; then the recovery sheet, shown once, with "Print" and "Save as a file", and a check box "I have stored this" before it closes); a partial backup's file list; "Restore…" (pick a destination, a backup by date, what, and the side folder; progress; the result with "Open folder").

- [ ] Tests offscreen with `FakeCore`: each state's sentence; the candidates' reasons; the sheet can't be closed unconfirmed and its text never reaches a log or an event; a running backup's phases; a restore's refusals in words; keyboard reach and accessible names of every control (APP-156); hostile labels shown as plain text.
- [ ] Implement. The recovery sheet's layout goes on the owner's taste list.
- [ ] Commit.

### Task 12: The status line

**Files:** Modify: `apps/lil-ui-kit/qml/panels/diagnostics/DiagnosticsText.js` (the placeholder goes, P6c-R10), the Diagnostics panel's status line, `apps/lil-ui-kit/tests/tst_diagnostics.qml` and `tools/sandbox/diagnostics-check.ps1` where they assert the old sentence.

- [ ] Tests: the line for each `backup.status` state, with the backup's age ("Backed up 3 days ago"), and the warning after 7 days (OPS-078, APP-134).
- [ ] Implement; commit.

### Task 13: First run and doctor

**Files:** Modify: `crates/lil-core/src/tools/doctor_tools.rs`, `crates/lil-cli/src/user/doctor.rs`.

**Interfaces:** `lil doctor` gains checks: the pinned tool is present and matches its pin; each destination is seen and its repository opens; the last successful backup's age. Reconnecting an existing repository from the recovery sheet (OPS-103): `lil backup reconnect` asks for the sheet's words on the console (never as an argument) and adds the record.

- [ ] Tests with the stand-in and the fakes: each check's pass and fail line; reconnect with a wrong password leaves nothing behind.
- [ ] Implement; commit.

### Task 14: The idle-time integrity pass

**Files:** Create: `crates/lil-core/src/integrity/mod.rs`, `crates/lil-core/src/tools/integrity_tools.rs`. Modify: the registry, the Diagnostics panel (one line and a list of findings).

**Interfaces:** Produces: `integrity.status -> { last_full: "…"|null, cursor_percent, findings: [ { ref, path, kind: "missing" | "changed" | "damaged" | "database", found_at } ] }`; `integrity.run {full?: bool}` as a job; the idle rule: a step runs only when no job, backup, Sync or counted tool call has run for 5 minutes (OPS-109: a `read` from a `ui:*` session doesn't count), hashes at most 256 MiB, saves its cursor, and yields at once to any call; a full cycle restarts 30 days after the last one ended; a finding raises one event with `integrity.mismatch` (and, from Task 19, a Diagnostics finding) and is never repaired; a file CORE-034 marks `damaged` is a finding whose action is "Restore from backup" (Task 10) (P6c-R14).

- [ ] Tests: a changed sealed file, a missing one, a `damaged` one and a database failing `quick_check` are each found once; the cursor survives a restart; a step yields to a tool call; nothing runs during a backup; an unreadable cloud-only file is skipped and counted, never downloaded.
- [ ] Implement; commit.

### Task 19: Integrity mismatches as Diagnostics findings

Numbered 19 so the task numbers the owner reviewed stay; it belongs to Part B. **Lands after** plan DF's Task 9 (findings, occurrences and `Diagnostics::report`), which itself follows DF's Task 8 (the store, `diagnostics.db`). If DF's Task 9 has not merged when Parts A and B have passed their audits, this task waits for it and does not hold the PR (it joins Part C's branch, or a follow-up branch if Part C has shipped).

**Files:** Modify: `crates/lil-core/src/integrity/mod.rs`, DF's `crates/lil-protocol/src/codes_meta.rs` and `explanations.toml` (the `integrity.mismatch` metadata and page), `crates/lil-core/tests/failure_modes.toml` (its row).

**Interfaces:** Consumes: DF's `Diagnostics::report(code, place, message, data)` and `Place::new`. Each mismatch of Task 14 stays in `integrity.status` for the panel and is also reported once as an occurrence of an `integrity.mismatch` finding (QA-106, QA-123); the integrity pass still repairs nothing (P6c-R14).

- [ ] Tests: each Task 14 fault (changed, missing, `damaged`, database) opens exactly one finding with `integrity.mismatch` and a place with no path under the profile; the same file found again on a later cycle adds an occurrence, not a finding; `integrity.status` lists the same mismatches as before.
- [ ] Implement; commit.

## Part C — the off-site copy (may ship separately, P6c-R2)

### Task 15: Model files with no download source

**Files:** Modify: `exclude.rs`, `run.rs`, the panel (a "Model files" line with size). Consumes the model registry's reader (P6c-R11).

- [ ] Tests: an entry with a source is never included; one without is, under the `models` tag; a file that is missing or cloud-only is reported, not read; the drive run and the `models` run share one lock.
- [ ] Implement; commit.

### Task 16: The off-site trial (a spike the owner runs)

**Files:** Create: `tools/spikes/offsite-trial.ps1`, `docs/spikes/<next number>-offsite-trial.md` (15 if no other plan took it first).

**What it measures**, against a scratch bucket with generated files only (none of the owner's work): init, backup and `copy` of 1 GB through the S3 backend with a key that has no `deleteFiles`, then the same through the native backend; whether lock files and `forget` behave with that key; restore of everything and a hash compare; `check --read-data-subset`; a delete attempt with the job key (must not destroy data); what the lifecycle rule does to hidden files; throughput up and down; the bytes billed against the bytes stored. **Pass:** backup, copy, restore and check all succeed with the no-delete key on at least one backend, the delete attempt leaves every backup restorable, and billed size is within 10% of the repository's size.

- [ ] The script asks for the key id and key with a hidden prompt, keeps them in memory for the child processes only, writes neither anywhere, and prints a result table with no account, bucket or key name in it.
- [ ] **The owner creates the account, the bucket and both keys, and runs the script.** Agents never see the keys.
- [ ] Record the table and the chosen backend (P6c-R13) in the spike document; commit.

### Task 17: The off-site destination

**Files:** Create: `crates/lil-core/src/backup/offsite.rs`, `apps/lil-ui-kit/qml/panels/backups/AddOffsite.qml`. Modify: `records.rs`, `run.rs`, `retention.rs`, `backup_tools.rs`, the panel, `lil backup`.

**Interfaces:** `backup.destination_add {kind: "b2", endpoint, bucket, prefix, label}` (the keys are typed into the app's own dialog and go straight to Credential Manager; the tool never carries them); the repository is made with `init --from-repo --copy-chunker-params` (OPS-052); `offsite::pending(record)` and `offsite::copy_next(ctx, record)` keep the per-destination list of backups not yet copied and retry it at every backup, one backup at a time, never "everything missing" (OPS-053, OPS-054); direct backup when a run starts with the drive absent and last seen more than 3 days ago (OPS-055); the estimate of the first upload and the monthly cost before creation (OPS-002, OPS-057); a bandwidth limit, pause and resume (OPS-057); "Tidy the off-site copy" asks for the owner-held full key, runs `forget` and `prune`, and forgets the key (P6c-R12); the panel's "No off-site copy" warning ends when one exists.

- [ ] Tests with the stand-in (Review Focus 4): the exact `init` and `copy` argument lists; the pending list across a failed copy and a restart; the 3-day fallback; the estimate's arithmetic from a price table in the appendix (with its date); a paused copy resumes at the same backup; the full key is in no record, log, event or environment after "Tidy"; after a full run with the stand-in, a search of every log, event and the diagnostics bundle finds no key and no password.
- [ ] Implement; commit.

### Task 18: Whole-branch checks

- [ ] The desktop group in the Sandbox runner (after the owner's go-ahead): add a drive destination on a second virtual disk, back up, change files, back up, restore to a side folder, open it.
- [ ] `lil dev spec-report`, `privacy-scan`, `cargo deny`, the license list gains restic's notice.
- [ ] The merge summary states the protected files (the CI workflow's fetch step, P6c-R15) and the owner's own check (the first real backup to the second drive and one restore).
- [ ] The side-by-side comparison (QA-104): first research the register's Backups row (`docs/reference/reference-products.md`, two or three of the best backup tools for one PC), then compare them with this plan's result step by step (setting up a drive, a backup, a restore, what the status shows), noting what each side offers that the other lacks; the owner judges it, and gaps come back as questions or backlog rows.

## Needs the owner (collected)

(P6c-R2 and P6c-R11 are confirmed by the owner's decisions of 2026-12-12.)

1. **The one-line CI step** that fetches restic (a workflow file only the owner commits). The download itself is approved.
2. **Pending, delayed until the owner says:** the off-site trial (Task 16): create the account, the bucket and the two keys; run the script. Part C waits for it.
3. **Taste:** the recovery sheet, the panel's wording.
4. **Pending, when the owner is ready:** the first real backup to the second drive and one restore.
