# Plan DF — Diagnostics Foundation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> Written from the owner's decisions of 2026-12-12 and the spec of 2026-12-19 (§6.12). It waits for the owner's review ("Needs the owner", item 1). Paths and values marked "(read at dispatch)" are fixed by the task's fact gatherer before its implementer starts, as in plan 4c.

**Goal:** Problems the suite notices are kept, explained and followed to their fix: findings in a local database that outlasts restarts, a code and an event for every background failure, an event log that follows every topic, diagnostics checks and six detectors that run by themselves and only report, "what changed" since the last run that worked, a plain page for every error code, working fix buttons, a quiet Diagnostics panel with one status line, notifications only for what needs you, a better bundle with a redaction preview, and seven build checks that keep all of it current.

**Architecture:**
- **Build checks first (QA-122).** Tasks 2 to 7 build the seven build checks before anything else, so every later task of this plan, and every later plan, is held by them. Code written before the checks that fails one is fixed by this plan or listed, with the plan that will fix it, in an allow list that only shrinks (PDF-R3).
- **One store, owned by `diagnostics`.** `crates/lil-core/src/diagnostics/` already holds the in-memory error ring, the bundle and the registration of the `diagnostics.*` tools. It gains `tools.rs` (the tools, moved out of `mod.rs`), `store.rs` (`diagnostics.db`, SQLite, one writer task), `findings.rs`, `checks.rs`, `detectors/`, `envrecord.rs`, `fixes.rs` and `notify.rs`. Every other module reports through one call, `Diagnostics::report`, and never names the store.
- **Contracts live in `lil-protocol`.** The event registry (`events_registry.rs`), each code's diagnostics metadata (`codes_meta.rs`: needs you, causes, fixes), the explanation pages (`explanations.toml`) and the known issues (`known_issues.toml`) are in `lil-protocol`, so the core, the apps (through `lil-qt`) and the build checks read one copy.
- **Apps report; the core decides.** An app sends what only it can see (its Qt and QML warnings, a frozen interface, a core that doesn't answer) with `app/diagnostics.report`; the core turns it into an occurrence of a finding. Grouping, states, notifications and fixes are all the core's.
- **Detectors and checks only report (QA-109, QA-108).** A detector or check opens or verifies a finding and changes nothing; every change is a fix (QA-112), run by a button you press or by `lil doctor`.
- **Nothing leaves the PC (ARCH-122).** Nothing in this plan opens a network connection; a bundle is a file you hand on yourself.

**Tech Stack:** Rust 1.99.0 (MSVC), edition 2024; Qt 6.12.1, cxx-qt 0.10.0, KDDockWidgets 2.5.0; rusqlite 0.41 (bundled SQLite, already a dependency), sha2 0.11, toml 0.8 (added to `lil-protocol`, already in the workspace). No new crate, no OpenTelemetry library (the span fields use OpenTelemetry's words only, PDF-R5), no network code.

**Spec:** `docs/superpowers/specs/2026-10-12-lilith-design.md`, §6.12 "Diagnostics foundation" (QA-105 to QA-125) with QA-098, and the rules listed below. Terms are those of `docs/GLOSSARY.md` ("Diagnostics" section). The plan follows roadmap row DF (`docs/superpowers/plans/2026-10-12-roadmap.md`).

**Execution method:** subagent-driven, as plan 4c: a fresh implementer per task, a task review, an independent audit, one integration branch (`plan-df`) and one PR for the plan.

**Starts after:** roadmap row DR (the design review 2026-12) has merged. It carries §6.12 and the text this plan relies on: QA-098's pointer, APP-134's event log reading the store, §1.6's `diagnostics.db`, ARCH-120 moved to plan 6a, and the design-review sub-bullets of CORE-038, ARCH-083 and APP-034. In the roadmap's order of work, plan DF runs now, beside 6c, 4f, DU and the canvas plans.

The rules this plan implements, fully or in the part named:
- §6.12: QA-105 to QA-122 and QA-125 (QA-123's parts go with the plans it names; QA-124 is Later); QA-098;
- §6.1 and §6.8: QA-003's fix (made a working button by QA-112), QA-084 (the shareable and the full bundle);
- §1.5 and §1.9: ARCH-083's stale-lock part, ARCH-121 (the Diagnostics panel and the bundle), ARCH-122;
- §2.3: CORE-038's put-back and trash part;
- §3.1, §3.2 and §3.6: APP-146 (the "Diagnostics" category), APP-034's "Not answering" part, APP-134 (the event log);
- §5.6: IMG-116 (the PyTorch and CUDA build check);
- §7.1: OPS-006 (the Git and git-lfs floor check; OPS-007's upgrade offer is unchanged).

## What exists today

Read before Task 1; the fact gatherer confirms each line at dispatch.

- **Errors:** `crates/lil-core/src/diagnostics/mod.rs` keeps the newest 1,000 error outcomes in memory (`RECENT_CAPACITY`), grouped by code for `diagnostics.recent` (`recent.rs`), and publishes one `diagnostics` event per error (`DIAGNOSTICS_TOPIC`). They are lost when the core exits. `Dispatcher::report_error` (the `ErrorSink`) is the only way a background failure reaches it, and only the pick log's failed append uses it.
- **Codes:** 78 in `crates/lil-protocol/src/codes.rs` (`ALL`); `code_specs_follow_the_table` checks them against its own copy of the table, not against Appendix D.
- **Events:** `crates/lil-core/src/events.rs` (`EventBus::publish`, `publish_unannounced`): history of 600 s or 1,024 events, a client queue of 1,024, `resync_required` on overflow. No registry: a kind is whatever string the publisher writes. About 160 publish calls in `lil-core`.
- **Event log:** `EventLogModel` (`crates/lil-qt/src/qt/json_list_model.rs`) holds the newest rows of the topics `ShellWindow.qml` lists (`engines`, `diagnostics`, `desktop`, `telemetry`, `jobs`), from the moment the app connected.
- **Doctor:** `lil doctor` (`crates/lil-cli/src/user/doctor.rs`) runs its steps on the client side; `workspace.doctor {fix, offers?}` (`crates/lil-core/src/tools/doctor_tools.rs`) runs the workspace checks in the core. Neither runs by itself; neither checks the Git or git-lfs version, nor ComfyUI's PyTorch build.
- **Environment:** `engines/comfyui/environment.rs` stores ComfyUI's capture (`/system_stats`, the driver, ComfyUI's and each node pack's revision) in the suite `state.db` (`engine_captures`, newest 10) and diffs the newest two (`engines.environment`). The model inventory (`engines/comfyui/inventory.rs`) holds each model file's SHA-256.
- **Bundle:** `diagnostics/bundle.rs` writes one redacted zip (logs: each process's newest day file only, 5 MiB each, 32 MiB in all; recent errors by code; one job's arguments). There is no preview and no shareable or full form. `crates/lil-core/src/redact.rs` returns the redacted text and a count, not what it removed.
- **Panel:** `apps/lil-ui-kit/qml/panels/diagnostics/` (`DiagnosticsPanel.qml`, `RecentErrors.qml`, `EventLog.qml`, `StatusLines.qml` and the cards). `DiagnosticsText.js` offers one working fix (`show_job`); the others are text.
- **Apps:** `apps/lil-qt-shim/src/LogBridge.cpp` installs the Qt message handler and writes `qt_msg` log lines; `StallWatchdog.cpp` logs GUI-thread stalls over 50 ms and dumps return addresses past 250 ms. Neither reaches the core. `ConnectionBanner.qml` says "Reconnecting…" only when the pipe breaks; the core has `core/hello`, `core/prove` and `core/drain` and no cheap read.
- **Background failures:** about 380 `tracing::warn!` and `tracing::error!` sites in `lil-core`. The index closing, the watcher lost, a failed rescan, telemetry in memory only (`telemetry/db.rs`), the inbox unable to watch, `pending` usage rows, a failed thumbnail, a log at its cap (`lil-platform/src/logs.rs`, `log_capped`) and an engine exit are each only a log line today.
- **Fail points:** `crates/lil-core/src/store/failpoints.rs`, a closed list (`NAMES`), armed by `LIL_TEST_FAILPOINTS` on test channels only.

## Global Constraints

- **The spec's values (§6.12):** occurrences, error outcomes and events kept **90 days** and at most **100 MB** in all, oldest first (QA-105); a finding id is `F-` and **6 lowercase hex digits** (QA-113); a known issue's id is `KI-<n>` (QA-119); the claim trailer is exactly `Fixes: F-<id>` (QA-114); a detector or check heartbeat raises a finding at **twice its interval** (QA-117); a stale `index.lock` is one older than **60 s** (ARCH-083); the event log's leave-outs are APP-134's (`telemetry` `sample`, `job:<id>` `progress` and `status`, `preview:<job_id>` frames).
- **This plan's values** (PDF-R8; fixed in the appendix by Task 1 before any code uses them): open findings' evidence cap **50 MB**; grace after verified fixed **14 days**; checks at app start and when idle, each **at most every 6 hours**; idle means **no tool call, job or backup for 5 minutes** while an app is connected; frozen interface **5 s**; disk about to fill: full within **1 hour** at the rate of the last **15 minutes**, or under **1 GiB** free; a job held **10 minutes**; verified fixed after **5** runs without the finding; rate cap **one Diagnostics notification per 10 minutes**; "Not answering" when the oldest call has waited **15 s**, or **2** cheap reads in a row get no answer within **3 s**; a clock jump when wall and monotonic time disagree by more than **2 s**.
- **Never over the network** (ARCH-122, QA-085): no code in this plan opens a socket other than the core's pipe.
- **Detectors and checks change nothing** (QA-109, QA-108); a check never takes a git lock: every git command a check runs has `GIT_OPTIONAL_LOCKS=0` and `--no-optional-locks`.
- **Checks never keep the core running** (ARCH-020): an idle check doesn't count as activity, and the 10-minute idle exit is unchanged.
- **Fixes that delete** (a move to the trash included), **install, touch security, or can't be undone ask first** (QA-112) through the existing confirmation flow (`confirm/`, `ConfirmWindow.qml`).
- **No content rules:** detectors measure times, sizes, counts, codes and versions, never what a picture or a text shows (QA-109).
- **Qt and QML warnings never notify** (QA-118), and QA-015 still fails a test on one.
- **Privacy:** a finding's place, an environment record and an app report carry no user path, project title or prompt; settings are recorded as one hash per setting (QA-110). Bundles redact as `redact.rs` does today, and the shareable bundle leaves out job arguments (QA-120).
- **Module boundaries:** `crates/lil-core/tests/module_deps.rs` keeps passing; a new edge between modules (a detector reading `jobs` or `engines`) is added there with its reason, and `tools` never names `diagnostics`.
- **Commands:** `CARGO_BUILD_JOBS=4`, never `--workspace`, targeted tests only; CMake and CTest through `tools/dev-shell.ps1`; commits with `TZ=UTC`; no `git stash` (use a temporary commit).
- **The app's real window** is started only by the desktop group, never by a task's own checks; QML is tested offscreen with CTest.
- Nothing personal in any file or commit: no names, emails, local user paths, hardware model names, drive letters of this PC, UTC offsets.

## Owner decisions recorded for this plan

All of 2026-12-12 (the additions confirmed the same day):

- **The foundation:** problems are kept as findings in a local database across restarts; detectors only report and measure technical facts; an alert opens a finding, an error stays the answer to its call; the doctor's checks run by themselves; every error code has a plain page; fixes are working buttons (QA-098).
- **Build checks first:** the seven build checks are built before the rest, so everything after is held by them.
- **The additions:** finding ids, finding states, the fix lifecycle with commit trailers, needs-you and causes per code, inhibition, a rate cap, one status line with no score, Diagnostics watching itself, Qt and QML warnings as coded events, known issues with states, a registry version and span fields on every event, slow-operation budgets, the redaction preview.
- **Later parts:** the event viewer, crash dumps (moved from Later), freeze stack dumps, "record the problem", the local symbol store and ComfyUI's detectors with plan 6a; one record per provider call with 6b; the integrity pass with 6c; GPU reset capture with 5a; the public tracker's issue draft later (QA-123).
- **The diagnosing model comes last** (QA-124), and the six things left out stay out (QA-125).
- **Nothing is sent anywhere automatically** (owner decision 2026-10-19, ARCH-122).

## Rulings (plan-writer, 2026-12-19)

Format: what, why, cost if wrong. `lil dev spec-report` reads the ids `PDF-R<n>` like `P6c-R<n>` (the design review 2026-12 widened its pattern to plans named by two capitals).

- **PDF-R1** The spec is completed first (Task 1): a new appendix, "Diagnostics (plan DF clarification)", the next free letter (L, or M if plan 6c took L first), fixes every value, name and shape below; Appendix D gains the new codes; §2.11's tool table gains the new tools. No new rule id. Why: QA-029, spec before code. Cost if wrong: a later docs change.
- **PDF-R2** **Where the build checks run.** Five run as tests in the targeted packages, which CI's every-push run already includes: the event registry (`lil-core`), the error catalogue (`lil-protocol`), the failure-mode table (`lil-core`), the background-warning scan and the feature-plan check (`lil-testkit`, beside `no_stale_names`). The dropped-event check runs at the end of every core test through the test kit (Task 6). The bug-fix check reads commits, so it is a command, `lil dev fix-check --range <base>..<head>` (Task 7, protected files, named in the PR), run on the PR's range in three places: `lil dev merge` and `lil dev merge-flow` before a merge, and CI on every PR (owner decision 2026-12-19). In CI it is one step in `ci-pr-ready.yml`'s Rust job, which already builds the PR's code; its checkout fetches the PR's commits as well as the merge commit. Workflow files are the owner's: this plan writes the step, and the owner pastes it in GitHub's web editor. Why: the owner chose CI as well, and the merge commands keep the check so a merge never skips it. Cost if wrong: the CI step is removed again.
- **PDF-R3** **The allow list that only shrinks** is `dev/diagnostics-allow.toml`: rows of `{ check, file, count, plan, reason }`, one per check and file, where `count` is how many sites in that file the check lets through. A check fails when a file has more sites than its row allows, **and when it has fewer** (the row must be lowered in the same change), and when a row matches nothing. The file joins `dev/protected-paths.txt`, so a new or raised row needs the owner's approval in the PR. Why: per-file counts survive line moves; equality forces the list down as code is fixed. Cost if wrong: a noisy row needs one more approval.
- **PDF-R4** **The event registry** is a Rust table, `crates/lil-protocol/src/events_registry.rs` (`EVENTS: &[EventKind { topic, kind, fields, rule, added, retired }]`, `REGISTRY_VERSION: u32`), with topic patterns for per-id topics (`job:*`, `project:*`, `preview:*`, `asset:*`, read at dispatch). `EventBus` checks every publish against it: in test and dev builds an undeclared topic or kind panics (`debug_assert!`), in a `stable` build it is delivered and counted as unknown (QA-117). A source scan test also checks every `"kind": "<literal>"` in `lil-core/src` against the table, so a kind no test publishes is still caught. The first version declares every kind published today; its `added` is 1. Why: a typed table needs no parser and fails at compile time on a typo in a field list. Cost if wrong: moved to a data file later.
- **PDF-R5** **Spans** use OpenTelemetry's words and none of its code: a span id (16 hex), the parent's id, links, a kind (`internal`, `server`, `client`, `producer`, `consumer`) and a status (`unset`, `ok`, `error`). The core opens a span for each tool call, each job (linked to the call that queued it), each detector and check run and each core start; a task-local holds the current span, and `publish` writes it on the event. Events gain two optional fields, `v` (registry version) and `span`; the protocol's minor version goes from 1.4 to 1.5 so an older app ignores them. A span kind declares its slow-operation budget in the registry; the first overrun of a span publishes one `slow_operation` event. Why: plan 6a's traces then need no new format (QA-107). Cost if wrong: one more minor version.
- **PDF-R6** **The store:** `diagnostics.db` in `Env::local_dir()`, SQLite in WAL mode, written by one task that takes batches (every 250 ms or 500 rows), so `publish` never waits on the disk. Tables: `findings`, `occurrences`, `errors`, `events`, `env_records`, `runs`, `fix_runs`, `heartbeats`, `meta`; `user_version` 1. Before a migration, a copy `diagnostics.db.v<old>` is made with `VACUUM INTO`. Pruning runs at start and hourly: rows older than 90 days, then the oldest rows until the file's pages are under 100 MB; a pinned row (an open finding's, or a finding's within 14 days of being verified fixed) is never pruned by these. Pinned evidence over 50 MB keeps each finding's first 20 and last 20 occurrences and drops the middle of the largest first. If the store can't open or write, `Diagnostics` keeps the same tables in memory for that run (SQLite `:memory:`), counts the failed writes and raises `diagnostics.store_unavailable`. Why: one writer makes the batching and the fallback simple. Cost if wrong: the batch size is tuned.
- **PDF-R7** **Finding id and place.** A place is `<component>:<subject>` (`engine:comfyui`, `volume:<volume GUID>`, `workspace:<workspace id>`, `process:lil-image`, `qml:<file>:<line> (<category>)`, `check:<check id>`), built only by `Place::new` from typed parts, which drops job ids, temp names and numbers in file names, and never holds a path under the user profile or a project title. The id is `F-` and the first 6 hex digits of SHA-256 of `code`, a newline, and `place`. The store's key is the full hash; two findings whose ids collide keep the same short id, and a `Fixes:` trailer claims both. Why: the same problem has the same id on every channel (QA-113). Cost if wrong: one spurious claim in about 16 million.
- **PDF-R8** **Values the spec leaves to this plan** are those in Global Constraints. Why each: 5 s is many times the stalls the stall watchdog records under ComfyUI load (tenths of a second); 1 hour gives time to act on a filling disk; 10 minutes is longer than any normal wait for a paused queue to resume; 5 runs without the failure are enough for a failure that happened once in a few runs; one notification in 10 minutes is quiet but timely; 15 s is longer than any call that doesn't run as a job. Cost if wrong: a value changes in the appendix and one constant.
- **PDF-R9** **Codes.** New codes (Number registry) are added to Appendix D and `codes::ALL`. Each code gains diagnostics metadata in `codes_meta.rs`: `needs_you: bool`, `causes: &[&str]` (codes whose findings it holds back, QA-115), `imminent_loss: bool` (passes the rate cap), `fixes: &[FixId]` (its fixes in order, the first being the default button). Each diagnostics check has its own code, `check.<check id>`. A code without metadata is a build failure (Task 3).
- **PDF-R10** **Checks.** One registry in the core (`diagnostics/checks.rs`): `Check { id, code, severity, runs: Start | Idle | DoctorOnly, needs_engine: bool, interval, run }`. The workspace checks of `workspace.doctor` become named checks with the same ids; `workspace.doctor` keeps its result shape. `lil doctor` runs every check as today; `lil doctor --list` lists them; `lil doctor --check <id>` runs one. A check whose `needs_engine` is set returns `skipped` while the engine is stopped.
- **PDF-R11** **Fixes.** One registry (`diagnostics/fixes.rs`): `Fix { id, label, asks: bool, undo: Option<UndoId>, run }`. `diagnostics.fix {finding, fix}` runs one; a fix with `asks` creates a confirmation first and runs only on its answer; `diagnostics.undo {fix_run}` undoes a recorded run while its finding is kept. The fixes of this plan: "Remove the stale lock" (asks), "Put the orphan back" (safe), "Move the orphan to the trash" (asks), "Restart the core" (asks), "Run the check again" (safe), "Show the job" (safe, today's `show_job`), and each `workspace.doctor` offer (asks or not, as `workspace.doctor` already says).
- **PDF-R12** **Claims from commits.** A new `crates/lil-core/build.rs` reads the `Fixes: F-<id>` trailers of the commits reachable from HEAD (since the commit that adds this script) and records the F-ids as `LIL_FIX_CLAIMS`, in every channel (an F-id is not personal); with no git, the list is empty and claims come only from buttons and "Mark as fixed". At start the core marks each open finding named in the list as claimed by this build.
- **PDF-R13** **Explanation pages** are `crates/lil-protocol/src/explanations.toml`, one table per code with `happened`, `matters` and `todo`. The wording rules (Task 1 writes them; the owner approves them): each part 1 to 3 sentences of at most 25 words; no code names, file paths or internal names; `todo` starts with a verb, or is "Nothing to do: the suite recovers by itself."; the glossary's "Avoid" words are not used; no blame ("you broke"), no "simply" or "just". A test checks every page against the rules.
- **PDF-R14** **Known issues** are `crates/lil-protocol/src/known_issues.toml`: `id` (`KI-<n>`, never reused), `title`, `matches` (codes, and conditions on environment-record fields: equals, below or at least a version), `fix`, `state` (`confirmed`, `mitigated`, `resolved`), and `resolved_in` for a resolved one. Task 22 writes the first entries from what the spec already records (read at dispatch).
- **PDF-R15** **App reports.** `app/diagnostics.report {code, place, message, data}` is accepted from `ui:*` callers only, for the codes an app may raise (`ui.frozen`, `ui.qt_warning`, `core.not_answering`), at most one per place per second (the rest counted). Each app redacts paths in a message before sending. The frozen-interface report is sent from the stall watcher's thread through the Rust core link, never from the frozen GUI thread. "Not answering" is kept by the app while the core doesn't answer and reported once it does, or written to the app's log if the core is restarted first. The frozen-interface detector runs in the app, so its heartbeat (QA-117) is a report with `heartbeat: "frozen_interface"` and no code, sent every 10 minutes while the watchdog runs.
- **PDF-R16** **`core/ping`** is a new core method with an empty result, answered by the connection's own task without the dispatcher, for "Not answering"'s cheap read. A stuck dispatcher is caught by the oldest call's age instead.
- **PDF-R17** **The bundle preview.** `diagnostics.bundle` with `preview: true` builds the bundle into a temporary folder under the local folder and returns its files (name, size, redaction counts per kind; the marked spans are in the preview's `index.json`, as an answer is one line of at most 4 MiB); `diagnostics.bundle_save {preview, form: "shareable" | "full", to?}` writes the zip; `diagnostics.bundle_discard` removes the temporary folder. Nothing is written outside the local folder until "Save". `Redactor` gains a marked pass returning `(text, Vec<Removed { kind, start, len }>)`; the counts and marks come from it.
- **PDF-R18** **Where a bundle is going.** The synced-folder test is OPS-061's: `lil_platform::fs::volume_info(path).cloud_sync_root` and the workspace guard's synced-folder attributes (`workspace.rs`); if plan 6c's `fs::synced_by` has merged first, that. The public-issue warning is one line shown on every save, of either form. (plan DF clarification) A folder that can't be judged is answered as not known, and the save step says so.
- **PDF-R19** **Orphans.** `orphan.put_back {orphan}` matches every file of the orphan by SHA-256 against the outputs the open run recorded (read at dispatch: where a run's staged outputs record their hashes) and moves them back through the store's write path; at recovery, an orphan whose every hash matches is put back without asking, and the put-back is recorded as a fix run you can undo. `orphan.trash {orphan}` moves it to the trash (CORE-037) after you confirm; undo is the trash's restore.
- **PDF-R20** **Existing code that fails a check.** Each of Tasks 2 to 7 lists what fails in its hand-back; rows go into the allow list naming the task of this plan that fixes them, or a later plan. The tasks named here remove their rows. What remains at Task 31 is listed in the PR with its plans.
- **PDF-R21** `lil dev spec-report` already accepts `PDF-R<n>` (widened in roadmap row DR), so a ruling cited in code is checked like `P6c-R<n>`; Task 1 changes nothing there.
- **PDF-R22** **Long calls and the dispatched probe** (Task 30, refining PDF-R16). A long call (`diagnostics.bundle`, `diagnostics.bundle_save`, `diagnostics.clear_thumbs`, `inbox.keep`, `asset.restore_version`, `trash.restore`: inline work that grows with the files it handles; and a diagnostics check, `diagnostics.check_run` and `diagnostics.fix` with `run_check_again`, keyed by the fix id so the other fixes keep the 15 s) is kept out of the oldest call's 15 s, so an honest one never shows "Not answering" or offers a restart. Since `core/ping` is answered without the dispatcher, while only long calls wait past 15 s the app sends one cheap read, one at a time and again every 15 s while only long calls wait, counted as any call: `caps.get`, through the dispatcher, so a stuck dispatcher is caught within about 30 s through the oldest call's rule; on a core without `caps.v1`, pinged or not, `tools/list`, which the connection's request task answers from the registry outside the dispatcher, so it catches a stalled core but not a stuck dispatcher. The core keeps a `caps.get` refused before it ran out of the recent errors, as it does a `diagnostics.*` read's, so the probe can't push real errors out. A hang inside the long call alone, while the core answers everything else, is not caught: that is a stuck call, not a core that doesn't answer (PDF-R23 answers it).
- **PDF-R23** **A stuck long call** (Task 30, refining PDF-R22). A stuck long call is answered on the surface that waits for it, by a line and a way out. `CoreCall.call` takes an optional `slow` handler, run once when the call has had no outcome for `SLOW_WAIT_MS` = 15000 ms, its own constant in `apps/lil-ui-kit/qml/core/CoreCall.js` (QML reads `CoreCall.SLOW_WAIT_MS`; a surface's `slowWaitMs` property, which defaults to it, is the tests' hook); its timer is a child of the call's OwnerWatch and stops at the outcome, at a pending confirmation and at `cancel()`; it doesn't start again after an approval, so a long call that asks for a confirmation and then hangs gets no line (none of them asks today). The surface then shows the shared `SlowWaitLine`: "This is taking longer than usual." and one button, "Stop waiting", which lets go of the wait (its controls come back and it reads again what the call changes), or "Hide", which hides the line where the answer must still be taken. Thumbnail cache: "Stop waiting" cancels the clear and reads the size again. Keep: the dialog shows the line with "Hide", which closes it; the Asset browser's line says the outcome. Restore as new version: the dialog shows the line with "Stop waiting", which closes it; the dialog closed in any way while the restore is out gives the Inspector's and Notes' writes back and reads the asset again, and the restore's late answer is said on the actions line. That is safe because a restore adds a version, approves it and changes nothing else, and no write overwrites another: the core holds the asset's version lock for the whole restore, so the Inspector's and Notes' writes that take the lock (`asset.deprecate`, `asset.trash`, the repairs, the notes) wait for it, and `app/asset.trust` and `app/asset.ai_edit`, which take no lock, are hash-checked and re-applied, as every manifest write is. A late success says the restore made its version the approved one, since a later approval can land first when the restore stalled before it took the lock. A late `core.unreachable` that may have been sent (the connection was lost) isn't said as a failure: the line says the version may or may not be restored and that the asset's versions will show it. The same holds when the connection is lost while the restore dialog still waits: the dialog closes and the line says it. Once the core is ready again in the workspace the restore was sent in, the asset is read (`asset.get`): a version new since the send, signed off by a run restored from that version, is "restored as version <new>"; none is "wasn't restored" when the core's instance (the hello's `instance_id`, `Core.coreInstance`) changed, since the restore ended with that core (a sealed leftover is adopted only by restoring the version again, CORE-177), and "isn't restored yet, and the core may still be working on it" from the same core, which runs a call on after its connection closed. That isn't the last word: the asset's topic is followed from the lost connection, and the asset is read again on its `restored` event for that version, on the topic's snapshot and at each ready, until a read finds the version or a restarted core doesn't; then the topic is let go of. A reconnect to the same core replays the topic's events missed meanwhile; a snapshot comes only for a topic first subscribed while the core was away. A restore that fails says so on the asset's topic: once its asset is found, every failure of `asset.restore_version`, in the tool or in its Record stage, publishes `{kind: "restore_failed", version, error: {code}}` (the version asked for; the code only, no paths or names; event registry version 3), and the read-back settles at once to "Version <v> wasn't restored: <plain words for the code>" and lets the topic go. A restore that never reached the core can't be told by it, so that case settles only when the core restarts. No timer. Recently deleted and the open note's "Restore from trash": the button is off while that entry's restore is out, so one click sends one `trash.restore`, and the line comes with "Hide"; a trash restore never replaces what is there now (`trash.restore_conflict`), except the earlier list of a save, which swaps and leaves the list it replaced in the trash. A lost connection says the asset or list may or may not be back, and where to look. The open note opens its link again, which shows what came of the restore, once the restore ended: the asset's topic (followed from the lost connection) sends `untrashed` with the note's entry or a snapshot that isn't an error, or the core restarted; from the same core its line stays until then. A trash restore that fails, or never reached the core, publishes nothing, so that case settles only at a restart; so does a note whose target is a `.lilref` file, which names no `lil://` asset to follow. Recently deleted reads a deleted list back by its id, which the delete kept (a restore merges the entry back under it): each collections read after the lost connection, one at each ready included, says "is back" when the id is listed, and "wasn't brought back" when a restarted core doesn't list it; from the same core the line stays until a read lists it, and the restore's own `collection` event on `workspace` reads the collections again; a restore the same core refuses, or that never reached it, publishes nothing, so it settles only at a restart. A list a save replaced isn't read back: the swap keeps its id, so `collections.list` holds that id either way, and no tool reads one trash entry's contents; its line names where to look (the row that holds its id now, by its name there, under Collections or Saved searches) and goes once that source is chosen, when it is shown already too, or the line's entry changes. The call goes on in the core either way. The wording is the owner's to review.

## Number registry

Read on `main` at Task 1, which stops if any "Now" value differs from what its fact gatherer finds (6c and row 4f run in parallel and may take the next appendix letter first).

| Item | Now (2026-12-19) | Plan DF allocates | Task |
|---|---|---|---|
| Rule ids | 1144 (`EXPECTED_RULE_COUNT`) | none | 1 |
| Spec appendix | K (plan 4e) | the next free letter (L, or M after 6c), "Diagnostics (plan DF clarification)" | 1 |
| Error codes | 78 | `diagnostics.store_unavailable`, `diagnostics.heartbeat_missed`, `diagnostics.finding_unknown`, `diagnostics.fix_failed`, `index.unavailable`, `watch.lost`, `watch.rescan_failed`, `telemetry.memory_only`, `inbox.watch_failed`, `usage.pending`, `thumbs.failed`, `log.capped`, `engine.exited`, `disk.filling`, `job.held`, `ui.frozen`, `ui.qt_warning`, `core.not_answering`, `git.lock_stale`, `store.orphan`, `cap.alert`, `hardware.alert`; one `check.<id>` per diagnostics check: `check.git_floor`, `check.torch_build` and one per workspace check (read at Task 1 from `doctor_tools.rs`) | 1 |
| Topic | `diagnostics` (kind `error`) | kinds `failure`, `finding_changed`, `check_ran`, `fix_ran`, `slow_operation`, `clock_jump`, `health` | 9, 12, 13, 18, 23 |
| Tools | read at Task 1 | `diagnostics.findings`, `diagnostics.finding`, `diagnostics.seen`, `diagnostics.snooze`, `diagnostics.dismiss`, `diagnostics.mark_fixed`, `diagnostics.events`, `diagnostics.health`, `diagnostics.checks`, `diagnostics.check_run`, `diagnostics.fix`, `diagnostics.undo`, `diagnostics.bundle_save`, `diagnostics.bundle_discard`, `orphan.put_back`, `orphan.trash` | 6, 9, 11, 13, 23, 26, 29 |
| Methods | `core/hello`, `core/prove`, `core/drain` | `core/ping`, `app/diagnostics.report` | 16, 30 |
| Protocol | 1.4 | 1.5 (optional `v` and `span` on events) | 12 |
| Notification categories | 6 (`NOTIFICATION_CATEGORIES`) | `diagnostics`, on by default | 24 |
| Crates | 12 | none | — |

## Names that are contracts (the appendix's source)

These are the names as planned. The spec's Appendix M holds them as built, with what the tasks added (the tool `diagnostics.bundle_destination`, the `finding_keys` table and more fields of the environment record among them), and governs where the two differ.

- **`diagnostics.db`** in the local folder (§1.6); `user_version` 1; the tables of PDF-R6.
- **A finding** (`diagnostics.findings` row): `{ id: "F-xxxxxx", code, place, state: "new" | "ongoing" | "came_back" | "snoozed" | "verifying" | "verified_fixed" | "dismissed", needs_you, first_at, last_at, occurrences, snoozed_until?, claim?: { by: "button" | "you" | "build", fix?, build?, at }, came_back_after?: { fix?, build? }, caused_by?: "F-…", causes: ["F-…"], known_issue?: "KI-<n>", explanation: code }`. "Verifying" and "verified fixed" are the fix lifecycle's (QA-114); the first four are QA-113's.
- **An occurrence:** `{ finding, at, seq, message, data, env_record, span }`.
- **The `failure` event** (`diagnostics` topic): `{ kind: "failure", code, place, finding, message }`, published once per occurrence; `finding_changed` `{ finding, state, was }` once per change of state.
- **The environment record** (QA-110): `{ suite: { version, commit }, apps: [{ name, version, commit }], windows_build, driver, comfyui: { version, nodes: [{ name, version }] }, torch: { version, cuda }, git, git_lfs, models: [{ id, sha256 }], settings: { "<key>": "<keyed hash of value>" } }`, stored once per distinct hash; a run (`runs` row: `{ kind: "core_start" | "job:<kind>", key, started, ended, env_hash, ok, findings }`) points to it.
- **"What changed":** the field-by-field difference between the record of a finding's first occurrence and that of the newest earlier run of the same kind that ended without that finding; a setting appears by its key, never its value.
- **`diagnostics.health`** (QA-117): `{ dropped: { "<reason>": n }, unknown_kinds: n, store_write_failures: n, store_bytes, store_cap: 100000000, pinned_bytes, pinned_cap: 50000000, heartbeats: [{ id, last_run, interval_s, late: bool }], clock_jumps: n, store: "ok" | "memory_only" }`.
- **The status line** (QA-116): "All checks pass", "1 thing needs you" or "<n> things need you", "Diagnostics itself has a problem".
- **Fix run:** `{ id, finding, fix, at, result: "done" | "failed" | "undone", undo?: { … } }`.
- **The allow list** (`dev/diagnostics-allow.toml`): `[[allow]] check = "background-warning" | "event-kind" | "error-catalogue" | "failure-mode"`, `file`, `count`, `plan`, `reason`.
- **Commit trailers:** `Fixes: F-<id>`; for the bug-fix check, `Regression-test: <test name>` and either `Detector: <detector id>` or `No-detector: <reason>`.
- **A feature plan's diagnostics section:** a heading "## Diagnostics this plan adds" listing its events, error codes, detectors and diagnostics checks, or the line "None."

## Review Focus

1. **A store that blocks or grows.** Every published event now becomes a row; a burst (a 1,000-job batch, a rescan of a large workspace) must not slow `publish` or grow the file past its cap; pruning must not drop an open finding's evidence, nor keep a fixed one's forever. Test (Task 8): 200,000 events in a burst, published in turn, event by event, on two buses, one feeding the store and one with the store off: `publish`'s 99th percentile on the store's bus within 10% of the other's (in turn, so both share the PC's load and the writer's work; two bursts one after the other differ by more than 10% on a busy PC with no store at all), the file under 100 MB after pruning, every open finding's first and last 20 occurrences kept; a verified-fixed finding's rows stay pinned for 14 days, then go by the ordinary 90-day and 100 MB pruning (Appendix M).
2. **One problem, many findings.** A place that carries a job id, a temp name, a timestamp or a path splits one problem into thousands; a fault that repeats a thousand times a second floods occurrences. Test (Task 9): `Place::new` property test (no digits from ids, no path under the profile); 10,000 identical reports in a second make one finding whose occurrence count is 10,000, stored as at most one occurrence row per 100 ms, each row counting the repeats it stands for.
3. **Notifications that nag or hide.** An ongoing finding that notifies again; an engine exit and its twenty caused findings each notifying; a disk about to fill held back by the rate cap; a toast while fullscreen or while a suite window is in front. Test (Task 24): each case.
4. **A leak through a new channel.** A user path in a Qt warning's file URL, in an engine's error output, in a place, in a settings value in the environment record, in a known-issue match; the redaction preview's search box echoing what you type into a log. Test (Task 27): a full run with a fixture profile path and project title in every input; a search of the store, the events, every bundle form and every log finds neither, except the full bundle's job arguments.
5. **A check that acts or keeps the core awake.** A check that runs `git status` (which writes `index.lock`) and so raises the stale-lock finding it then reports; an idle check that counts as activity and stops the core's idle exit; a detector that restarts an engine. Test (Task 13, Task 30): with every check scheduled, the core still exits 10 minutes after its last client; every git command a check runs carries `--no-optional-locks`; no detector calls a tool that writes.

## Diagnostics this plan adds

The events, codes, detectors and checks of the Number registry; the six detectors of QA-109 (`frozen_interface`, `disk_filling`, `job_held`, `engine_exited`, `telemetry_memory_only`, `log_capped`) and `git_lock` (raises `git.lock_stale`, ARCH-083); the checks `git_floor` and `torch_build`, and the existing workspace checks as named checks.

Codes the tasks added to the registry's: `diagnostics.bundle_incomplete`, `core.upkeep_failed`, `core.record_failed`, `store.file_unusable`, `store.seal_failed`, `cap.reservations_held`, `desktop.keep_awake_failed`, `app.core_call_failed`, `app.launch_failed`, `app.state_unusable`, `app.upkeep_failed` and `app.worker_failed`; and, for plan 6c's backup checks, `check.backup.restic`, `check.backup.destinations`, `check.backup.drive` and `check.backup.age`.

---

## Part A — the rules and the build checks

### Task 1: The spec, the appendix and the codes

**Files:** Modify: `docs/superpowers/specs/2026-10-12-lilith-design.md` (the new appendix; Appendix D's new rows; §2.11's tool table; §1.6 if the store's file name changes), `docs/GLOSSARY.md` (only if a name in the appendix is new), `crates/lil-protocol/src/codes.rs` (the new codes and `code_specs_follow_the_table`'s table), `crates/lil-spec-tests` (one ignored test per QA-105 to QA-122, named for it, where none exists).

**Interfaces:** Produces: every name in "Names that are contracts" and every value in Global Constraints, as spec text; the codes; the wording rules for explanation pages (PDF-R13); the Number registry's "Now" column verified.

- [ ] Verify the Number registry; stop if a value moved.
- [ ] Write the appendix from the sections above, and the new Appendix D rows with category and retry.
- [ ] Add the codes to `codes::ALL` and the table; `code_specs_follow_the_table` asserts the new count.
- [ ] `cargo run -q -p lil-cli -- dev spec-report`: 0 dangling, 0 private; the rule count is unchanged.
- [ ] Commit: `docs: diagnostics, as plan DF builds them (Appendix <letter>)`.

### Task 2: Build check 1 — the event registry

**Files:** Create: `crates/lil-protocol/src/events_registry.rs`, `crates/lil-core/tests/event_registry.rs`, `dev/diagnostics-allow.toml`. Modify: `crates/lil-protocol/src/lib.rs`, `crates/lil-core/src/events.rs` (`publish_locked` checks the registry; an unknown counter), `dev/protected-paths.txt` (protected; PDF-R3).

**Interfaces:** Produces: `events_registry::EVENTS`, `REGISTRY_VERSION`, `events_registry::lookup(topic, kind) -> Option<&EventKind>`; `EventBus::unknown_count() -> u64`.

- [ ] Tests: `every_published_kind_is_declared` (the source scan of PDF-R4 over `crates/lil-core/src`); `undeclared_kind_panics_in_test_builds`; `undeclared_kind_is_counted_in_stable` (the check run with the stable flag forced); `per_id_topics_match_their_pattern`; `retired_kind_names_are_never_reused`; `allow_list_rows_match_exactly` (PDF-R3: a row allowing more or fewer sites than found fails).
- [ ] Declare every kind published today (the scan lists them); a kind built at run time goes in the allow list with its file.
- [ ] Commit.

### Task 3: Build check 2 — the error catalogue

**Files:** Create: `crates/lil-protocol/src/codes_meta.rs`, `crates/lil-protocol/src/explanations.toml` (empty tables for now), `crates/lil-protocol/tests/error_catalogue.rs`. Modify: `crates/lil-protocol/Cargo.toml` (`toml`), `crates/lil-protocol/src/lib.rs`.

**Interfaces:** Produces: `codes_meta::meta(code) -> Option<&CodeMeta { needs_you, causes, imminent_loss, fixes, background }>`; `explanations::page(code) -> Option<Page { happened, matters, todo }>`.

- [ ] Tests: `every_code_is_in_appendix_d` and `every_appendix_d_row_has_a_code` (the test reads the spec's Appendix D table); `every_code_has_meta`; `every_code_has_an_explanation`; `every_code_is_made_by_a_test` (the code's string or constant appears in at least one test file under `crates/*/tests/` or a `#[cfg(test)]` module, outside this test); each missing page or test is an allow-list row naming Task 21 or the plan that first returns the code.
- [ ] Write the meta of every existing code: `needs_you` only where the suite can't recover by itself (read each code's Appendix D row), `causes` empty unless a later task sets it.
- [ ] Commit.

### Task 4: Build check 3 — the failure-mode table

**Files:** Create: `crates/lil-core/tests/failure_modes.toml`, `crates/lil-core/tests/failure_modes.rs`. Modify: `crates/lil-core/src/store/failpoints.rs` (only if a failure needs a fail point that doesn't exist; the list stays closed).

**Interfaces:** Produces: the table `[[mode]] code, place, fail_point | fixture, detector?`; a harness `force(mode) -> Vec<Finding>` that starts a core with the fail point armed and reads `diagnostics.findings`; `healthy_run() -> Vec<Finding>`.

- [ ] Tests: `each_mode_opens_exactly_one_finding_with_its_code`; `a_healthy_run_opens_none`; `every_detector_has_a_mode` (every detector in the registry of Task 15 has a row; vacuous until then); `every_background_code_has_a_mode` (every code whose meta marks it a background failure has a row, or an allow-list row naming its task).
- [ ] Until Task 9 adds `diagnostics.findings`, the harness's read returns an empty list (no findings exist yet), so the table is empty and `a_healthy_run_opens_none` passes; Task 9 switches the read to the tool, and Task 10 adds the first rows.
- [ ] Commit.

### Task 5: Build check 4 — background warnings are coded

**Files:** Create: `crates/lil-testkit/tests/background_warnings.rs`.

**Interfaces:** Consumes: `dev/diagnostics-allow.toml`. Rule: in `crates/lil-core/src`, `crates/lil-qt/src` and `crates/lil-mcp/src`, every `tracing::warn!` and `tracing::error!` either has a `Diagnostics::report` (or `ErrorSink::report`) call in the same block, or carries the field `answered = true` (it is logged beside an error the call returns), or is counted in the file's allow-list row.

- [ ] Tests: `background_warnings_are_reported` (the scan); `answered_field_is_only_used_beside_an_error_return` (the marked statement's function returns `Err` or an `ErrorBody` within the same block); a fixture file proving each of the three ways passes and a bare warning fails.
- [ ] Mark the call-answer sites `answered = true`; every other site gets an allow-list row naming Task 10 or Task 15 (the background failures of QA-106) or the later plan its module belongs to.
- [ ] Commit.

### Task 6: Build check 5 — no event dropped or unknown in a test

**Files:** Create: `crates/lil-core/src/diagnostics/tools.rs` (the existing `diagnostics.*` registrations moved here from `mod.rs`, and `diagnostics.health`). Modify: `crates/lil-core/src/events.rs` (dropped counts by reason: `client_queue_full`, `payload_too_large`), `crates/lil-testkit/src/core.rs` (`CoreFixture` reads `diagnostics.health` before its drain and fails the test on a dropped or unknown count; `CoreFixture::expect_drops(reason)` for a test that forces one).

**Interfaces:** Produces: `diagnostics.health` with the `dropped` and `unknown_kinds` fields (the rest arrives in Task 18); `CoreFixture::expect_drops`.

- [ ] Tests: `fixture_fails_a_test_that_dropped_an_event` (a fixture-level test that overflows a client queue without `expect_drops` sees the failure); `overflow_test_with_expect_drops_passes`; the check doesn't fire while a test is already panicking.
- [ ] Run the core test binaries that use the fixture (one at a time); each test that drops by design gets `expect_drops`, each that drops by accident is fixed or listed.
- [ ] Commit.

### Task 7: Build checks 6 and 7 — bug fixes and feature plans

**Files:** Create: `crates/lil-testkit/tests/plan_diagnostics.rs`, the `fix-check` command under `crates/lil-cli/src/dev/` (read at dispatch: where `privacy-scan --range` lives). Modify: `crates/lil-cli/src/dev/merge.rs` and `crates/lil-cli/src/dev/merge_flow.rs` (protected; PDF-R2).

**Interfaces:** A commit is a bug fix when its subject begins "Fix" or it carries `Fixes: F-<id>`. Within a PR's range each bug-fix commit needs `Regression-test: <name>` naming a test the range adds or changes, and either `Detector: <id>` (a detector in the registry) or `No-detector: <reason>`. A feature plan is any plan document in `docs/superpowers/plans/` except the roadmap and those written before this check, which the test lists by name (a list that only shrinks); it needs the section "## Diagnostics this plan adds".

- [ ] `lil dev fix-check --range <base>..<head>` runs the check on a range and exits non-zero with each failing commit and what it lacks; `lil dev merge` and `lil dev merge-flow` run the same code on the PR's range before merging. The CI step that runs it (PDF-R2) is written for the owner to paste, not committed.
- [ ] Tests: the merge check refuses a fix with no regression test, refuses one with neither a detector nor a reason, accepts each valid form; `feature_plans_list_their_diagnostics` (this plan's own section passes; a fixture plan without it fails).
- [ ] Commit.

## Part B — the store, codes and events

### Task 8: `diagnostics.db`

**Files:** Create: `crates/lil-core/src/diagnostics/store.rs`, `crates/lil-core/tests/diagnostics_store.rs`. Modify: `crates/lil-core/src/diagnostics/mod.rs` (`record_error` writes through the store; `diagnostics.recent` reads it), `crates/lil-core/src/server/mod.rs` (open at start).

**Interfaces:** Produces: `Store::open(path) -> Store` (never fails: memory on error), `Store::write(batch)`, `Store::prune(now)`, `Store::bytes()`, `Store::is_memory_only()`; PDF-R6's tables and pruning.

- [ ] Tests: `prunes_rows_older_than_90_days`; `keeps_store_under_100_mb_oldest_first`; `open_finding_evidence_outlives_pruning`; `verified_fixed_evidence_goes_after_14_days`; `pinned_evidence_over_50_mb_keeps_first_and_last_20`; `migration_copies_the_file_first`; `store_failure_keeps_core_running_in_memory` (a read-only file: the core answers, `is_memory_only`, one `diagnostics.store_unavailable`); `recent_errors_outlast_a_core_restart`; Review Focus 1's burst.
- [ ] Commit.

### Task 9: Findings, occurrences and states

**Files:** Create: `crates/lil-core/src/diagnostics/findings.rs`, `crates/lil-core/src/diagnostics/place.rs`. Modify: `diagnostics/mod.rs` (`Diagnostics::report(code, place, message, data)`), `diagnostics/tools.rs`, `tools/dispatcher.rs` (`ErrorSink` gains `report`), `crates/lil-core/tests/failure_modes.rs` (the harness reads findings now).

**Interfaces:** Produces: `Place::new(component, subject)`; `finding_id(code, place) -> String`; `diagnostics.findings {state?, needs_you?}` (grouped by code and place, needs-you first), `diagnostics.finding {id}` (with occurrences), `diagnostics.seen {ids}`, `diagnostics.snooze {id, until}`, `diagnostics.dismiss {id}`; events `failure` and `finding_changed`. Consumed later by plan 6c's Task 19, which reports the integrity pass's mismatches through `Diagnostics::report` (QA-123) and lands after this task.

- [ ] Tests: `finding_id_is_f_and_6_hex_of_code_and_place` (a fixed vector); `a_repeat_is_an_occurrence_not_a_finding`; `new_until_seen_then_ongoing`; `occurring_after_close_is_came_back`; `snoozed_until_the_time_picked`; `needs_you_first_in_the_list`; Review Focus 2.
- [ ] Commit.

### Task 10: Every background failure coded (QA-106)

**Files:** Modify, at each site the allow list names Task 10 (read at dispatch): the index (`index/`), the watcher (`watch/`), the inbox (`inbox/watch.rs`), the meter's `pending` rows (`meter/`), thumbnails (`interchange/thumbs/`), the pick log (`tools/pick_log.rs`, moved from `report_error` to `report`); `dev/diagnostics-allow.toml` (rows removed); `crates/lil-core/tests/failure_modes.toml` (a row per code). An engine that exits, telemetry in memory only and a log at its cap are QA-106's too, and are detectors: Task 15 codes them.

- [ ] Tests: one failure mode per code (Task 4's harness): `index.unavailable`, `watch.lost`, `watch.rescan_failed`, `inbox.watch_failed`, `usage.pending`, `thumbs.failed`, `pick_log.append_failed`; each opens exactly one finding and publishes one `failure` event.
- [ ] Alerts (QA-098): a `caps` alert and a Hardware alert (the `alert` events published today, read at dispatch) open a finding, `cap.alert` placed at its cap and `hardware.alert` placed at the alert's id (`gpu_spill` and the others `telemetry/sampler.rs` raises), and the matching `alert_cleared` verifies it. Tests: `cap_alert_opens_a_finding`, `hardware_alert_cleared_verifies_its_finding`.
- [ ] Remove the rows; the background-warning check passes with the lower counts.
- [ ] Commit.

### Task 11: The event log follows every topic

**Files:** Modify: `crates/lil-core/src/events.rs` (every published event, except APP-134's leave-outs, goes to the store's batch), `diagnostics/tools.rs` (`diagnostics.events {before?, topics?, limit}`), `crates/lil-qt/src/qt/json_list_model.rs` (`EventLogModel` loads history from `diagnostics.events`, then follows live events), `apps/lil-ui-kit/qml/shell/ShellWindow.qml` (`eventLogTopics` becomes every topic), `apps/lil-ui-kit/qml/panels/diagnostics/EventLog.qml` (the leave-outs line; older rows load on scroll), `apps/lil-ui-kit/tests/tst_event_log.qml`.

- [ ] Tests: `event_log_skips_app_134_leave_outs`; `event_log_shows_events_from_before_the_app_started`; `per_job_watchdog_and_retrying_events_are_kept`; `event_log_survives_a_core_restart`; QML: the model's first page comes from the history, then live rows arrive in order with no gap or repeat (by seq).
- [ ] Commit.

### Task 12: Registry version, spans and slow-operation budgets

**Files:** Create: `crates/lil-core/src/events/span.rs` (part of `events`, not `diagnostics`: `tools` and `jobs` open spans and may not name `diagnostics`, CORE-014). Modify: `crates/lil-protocol/src/events.rs` (`EventParams` gains optional `v` and `span`), `crates/lil-protocol/src/session.rs` (`PROTOCOL` 1.5), `events_registry.rs` (span kinds and budgets), `events.rs` (stamps each event), `tools/dispatcher.rs` and `jobs/runner.rs` (open spans; a job links to its call's span), `server/mod.rs` (starts the slow-operation watchdog).

- [ ] Tests: `every_event_carries_registry_version_and_span`; `job_span_links_to_the_call_that_queued_it`; `span_past_its_budget_publishes_one_slow_operation`; `a_1_4_client_ignores_the_new_fields` (an old-shape parse of a new event).
- [ ] Commit.

## Part C — detectors and checks

### Task 13: The checks registry and when checks run

**Files:** Create: `crates/lil-core/src/diagnostics/checks.rs`, `crates/lil-core/tests/diagnostics_checks.rs`. Modify: `tools/doctor_tools.rs` (its checks become named checks; result shape unchanged), `crates/lil-core/src/lifecycle.rs` (an idle signal the checks read; checks never count as activity), `crates/lil-cli/src/user/doctor.rs` (`--list`, `--check <id>`), `diagnostics/tools.rs` (`diagnostics.checks`, `diagnostics.check_run {id}`).

- [ ] Tests: `checks_run_at_start_and_when_idle`; `each_check_at_most_every_6_hours`; `checks_never_keep_the_core_running` (the core exits 10 minutes after its last client with checks due); `a_failing_check_opens_its_finding_and_passing_verifies_it`; `engine_check_is_skipped_while_stopped`; `check_git_commands_take_no_optional_locks`; `doctor_list_names_every_check`; `doctor_check_runs_one`.
- [ ] Commit.

### Task 14: Two new checks — the Git floor and the PyTorch build

**Files:** Modify: `diagnostics/checks.rs`; `engines/comfyui/client.rs` (`/system_stats`'s PyTorch and CUDA versions, read at dispatch).

- [ ] Tests: `git_below_2_38_fails_the_floor` and `git_lfs_below_3_8_fails_the_floor` (version strings as Git for Windows and git-lfs print them, read at dispatch); `floor_check_never_installs` (OPS-007's offer is the fix, and it asks); `cuda_12_8_build_fails_the_torch_check` and `cuda_13_build_passes` (fixtures of `/system_stats`).
- [ ] Commit.

### Task 15: Core-side detectors

**Files:** Create: `crates/lil-core/src/diagnostics/detectors/{mod.rs,disk.rs,queue.rs,engine.rs,telemetry.rs,logs.rs}`. Modify: `engines/comfyui/supervisor.rs` (the last lines of an owned engine's error output, paths removed, kept for the finding), `telemetry/db.rs` (says when it runs in memory only), `crates/lil-core/tests/failure_modes.toml`, `dev/diagnostics-allow.toml` (the rows naming Task 15 removed). The log detector reads today's log files of every process for a `log_capped` line (`lil-platform/src/logs.rs` writes it).

**Interfaces:** Produces: `Detector { id, code, interval, run }` registry; each run updates its heartbeat.

- [ ] Tests, each forcing its fault (injected volume free space, a paused queue with a fake clock, a fake engine that exits, a `telemetry.db` that can't open, a `log_capped` line) and a healthy run: `disk_full_within_an_hour_is_a_finding`; `under_1_gib_free_is_a_finding`; `job_held_10_minutes_is_a_finding`; `owned_engine_exit_names_code_and_last_lines_without_paths`; `attached_engine_that_stops_answering_is_a_finding`; `telemetry_memory_only_is_a_finding`; `log_at_cap_is_a_finding`; `detectors_change_nothing` (no write tool called during any detector run).
- [ ] Commit.

### Task 16: App reports — a frozen interface

**Files:** Modify: `crates/lil-core/src/rpc.rs` or the `app/` router (read at dispatch; `app/diagnostics.report`, PDF-R15), `apps/lil-qt-shim/src/StallWatchdog.cpp` and `include/lilshim/StallWatchdog.h` (a stall past 5 s calls a reporter from the watcher thread), `crates/lil-qt/src/qt/core_link.cpp` and its Rust side (the reporter queues the report on the link's runtime).

- [ ] Tests: `report_from_a_non_ui_caller_is_refused`; `reports_are_rate_limited_per_place`; shim test: a GUI thread blocked 6 s produces one `ui.frozen` report sent while it is still blocked; a 4 s block produces none.
- [ ] Commit.

### Task 17: Qt and QML warnings are coded events (QA-118)

**Files:** Modify: `apps/lil-qt-shim/src/LogBridge.cpp` (warning level and above: also reported, place `qml:<file>:<line> (<category>)` or `qt:<category>`; file URLs under the user profile cut to the file name), the QML engine's `warnings` signal where each app creates its engine (read at dispatch).

- [ ] Tests: `qml_warning_becomes_one_finding_per_category_file_and_line`; `qt_warning_never_notifies`; `file_url_under_profile_is_cut`; QA-015's failing-test behaviour unchanged (an existing QML test with a warning still fails).
- [ ] Commit.

### Task 18: Diagnostics watches itself (QA-117)

**Files:** Modify: `diagnostics/mod.rs` and `store.rs` (counts, sizes), `detectors/mod.rs` and `checks.rs` (heartbeats), `events.rs` (clock-jump marker), `diagnostics/tools.rs` (`diagnostics.health` complete), `apps/lil-ui-kit/qml/panels/diagnostics/` (a `HealthCard.qml`).

- [ ] Tests: `a_detector_late_by_twice_its_interval_is_a_finding`; `clock_jump_is_a_marker_not_a_finding` (wall clock moved 1 hour with a fake clock); `health_counts_failed_writes_and_size`; QML: the card shows each count and turns to a warning when `store` is `memory_only`.
- [ ] Commit.

## Part D — what changed, explanations and fixes

### Task 19: The environment record

**Files:** Create: `crates/lil-core/src/diagnostics/envrecord.rs`. Modify: `jobs/runner.rs` and `server/mod.rs` (a record at each core start and each job; `runs` rows), `engines/comfyui/environment.rs` (shares its capture), `engines/comfyui/inventory.rs` (model hashes read from the inventory, never re-hashed).

- [ ] Tests: `equal_records_are_stored_once`; `a_setting_change_names_the_key_not_the_value`; `model_hash_comes_from_the_inventory`; `record_has_no_user_path` (fixture profile path in every input).
- [ ] Commit.

### Task 20: What changed since the last run that worked

**Files:** Modify: `envrecord.rs` (`diff(finding)`), `diagnostics/tools.rs` (`diagnostics.finding` gains `what_changed`).

- [ ] Tests: `diff_compares_with_the_newest_earlier_run_of_the_same_kind_without_the_finding`; `diff_is_empty_when_nothing_changed`; `no_earlier_good_run_says_so`.
- [ ] Commit.

### Task 21: Explanation pages for every code

**Files:** Modify: `crates/lil-protocol/src/explanations.toml` (a page per code), `crates/lil-protocol/tests/error_catalogue.rs` (the wording test), `dev/diagnostics-allow.toml` (Task 3's explanation rows removed).

- [ ] Tests: `every_page_follows_the_wording_rules` (PDF-R13, each rule a named assertion); the catalogue check passes with no explanation row left.
- [ ] Hand back ten sample pages for the owner's wording review ("Needs the owner", item 2).
- [ ] Commit.

### Task 22: Known issues

**Files:** Create: `crates/lil-protocol/src/known_issues.toml`, `crates/lil-core/src/diagnostics/known.rs`. Modify: `diagnostics/tools.rs` (`diagnostics.finding` gains `known_issue`).

- [ ] Tests: `known_issue_matches_by_code_and_environment`; `ki_ids_are_never_reused` (the file keeps retired ids); `resolved_issue_names_its_version`.
- [ ] Commit.

### Task 23: Working fixes and the fix lifecycle

**Files:** Create: `crates/lil-core/src/diagnostics/fixes.rs`, `crates/lil-core/build.rs` (PDF-R12). Modify: `diagnostics/tools.rs` (`diagnostics.fix`, `diagnostics.undo`, `diagnostics.mark_fixed`), `diagnostics/findings.rs` (claimed, verifying, verified fixed, came back after), `confirm/` (a fix's confirmation).

- [ ] Tests: `a_safe_fix_runs_and_can_be_undone`; `a_fix_that_deletes_asks_first`; `a_fix_that_cant_be_undone_asks_first`; `claim_by_button_then_detector_pass_verifies`; `claim_by_trailer_from_build_claims`; `finding_without_a_detector_verifies_after_5_good_runs`; `occurrence_after_claim_is_came_back_after_that_fix`; `nothing_verifies_by_time_alone` (a year of fake clock, no run: still verifying).
- [ ] Commit.

## Part E — the quiet panel and notifications

### Task 24: Notifications only for what needs you

**Files:** Create: `crates/lil-core/src/diagnostics/notify.rs`. Modify: `crates/lil-schema/src/suite.rs` (`NOTIFICATION_CATEGORIES` gains `diagnostics`), `crates/lil-core/src/interchange/notify.rs` (posts a Diagnostics toast).

- [ ] Tests (Review Focus 3): `only_needs_you_new_or_came_back_notifies`; `one_notification_per_state_change`; `caused_findings_are_held_back_and_listed`; `rate_cap_one_per_10_minutes`; `imminent_loss_passes_the_rate_cap`; `no_toast_while_a_suite_window_is_in_front`; `quiet_while_fullscreen`; `category_off_posts_nothing`.
- [ ] Commit.

### Task 25: The quiet panel

**Files:** Modify: `apps/lil-ui-kit/qml/panels/diagnostics/DiagnosticsPanel.qml`, `DiagnosticsText.js` (fixes become `diagnostics.fix` calls); Create: `DiagnosticsStatus.qml`, `FindingsList.qml`, `FindingDetail.qml` (explanation, what changed, known issue, fixes, occurrences); `apps/lil-ui-kit/tests/tst_diagnostics.qml`, `grab_diagnostics.qml`.

- [ ] Tests: the status line's three forms (QA-116, the exact words of the contract); findings grouped by code and place, needs-you first; a fix button calls `diagnostics.fix` and shows what it did, with Undo; a finding links to its code's page; no score anywhere; keyboard and screen-reader names.
- [ ] Grabs for the owner's look review ("Needs the owner", item 3).
- [ ] Commit.

## Part F — the bundle and the redaction preview

### Task 26: A better bundle, shareable and full

**Files:** Modify: `crates/lil-core/src/diagnostics/bundle.rs`, `diagnostics/tools.rs` (`diagnostics.bundle {finding?, preview}`, `diagnostics.bundle_save`, `diagnostics.bundle_discard`).

- [ ] Tests: `bundle_from_a_finding_holds_logs_of_its_time_across_day_files`; `bundle_holds_each_occurrence_with_env_record_diff_and_known_issue`; `health_is_first_in_the_bundle`; `shareable_bundle_has_no_job_arguments` (kind, status, code and times only); `full_bundle_has_them`; `nothing_written_outside_the_local_folder_before_save`; `discard_removes_the_preview`.
- [ ] Commit.

### Task 27: The redaction preview

**Files:** Modify: `crates/lil-core/src/redact.rs` (the marked pass, PDF-R17), `bundle.rs`; Create: `apps/lil-ui-kit/qml/panels/diagnostics/BundlePreview.qml`.

- [ ] Tests: `marked_pass_matches_the_plain_pass` (same output text; counts per kind add up to the old count); `removed_spans_are_marked_in_place`; `search_finds_text_in_every_file` and `search_text_is_never_logged`; `synced_destination_warns` (PDF-R18, with a fixture sync root); `public_issue_warning_on_every_save`; Review Focus 4's full run.
- [ ] Commit.

## Part G — the design-review fixes

### Task 28: The stale git lock (ARCH-083)

**Files:** Create: `crates/lil-core/src/diagnostics/detectors/git_lock.rs`. Modify: `store/git_gate.rs` (the lock's age and whether a handle is open, read at dispatch), `diagnostics/fixes.rs` ("Remove the stale lock").

- [ ] Tests: `lock_older_than_60s_unheld_with_no_git_is_a_finding`; `held_lock_is_not`; `lock_with_git_running_is_not`; `fix_asks_rechecks_and_removes_only_the_lock`; `fix_refuses_when_git_started_meanwhile`.
- [ ] Commit.

### Task 29: Orphans put back or trashed (CORE-038)

**Files:** Create: `crates/lil-core/src/tools/orphan_tools.rs`. Modify: `store/write.rs` (recovery's put-back, PDF-R19), `tools/doctor_tools.rs` (orphans as findings with two fixes).

- [ ] Tests: `put_back_matches_every_hash_of_the_open_run`; `recovery_puts_back_when_every_hash_matches_and_records_an_undo`; `partial_match_stays_listed`; `trash_asks_first_and_restores`; `nothing_removed_for_good`.
- [ ] Commit.

### Task 30: A core that doesn't answer (APP-034)

**Files:** Modify: the core's transport (`core/ping`, PDF-R16), `crates/lil-qt/src/qt/core_link.cpp` and Rust side (oldest call's age, ping every 5 s while a call waits), `apps/lil-ui-kit/qml/shell/ConnectionBanner.qml` and `TopBar.qml` ("Not answering"), `diagnostics/fixes.rs` ("Restart the core": names what it interrupts, asks).

- [ ] Tests: `oldest_call_past_15s_is_not_answering`; `two_pings_unanswered_in_3s_is_not_answering`; `not_answering_acts_as_connection_loss`; `report_is_sent_once_the_core_answers`; `restart_names_its_cost_and_asks`; QML: the top bar's words.
- [ ] Commit.

## Part H — the end

### Task 31: The side-by-side comparison, then whole-branch checks

- [ ] The side-by-side comparison (QA-104): first research the register's Diagnostics row (`docs/reference/reference-products.md`: two or three of the best problem-reporting and diagnostics tools for a desktop app on one PC, and how they keep, group, explain and fix problems), fill the row, then compare them with this plan's result step by step (a failure happening, the finding and its page, what changed, a fix and its undo, the notification, a bundle and its preview), noting what each side offers that the other lacks. The owner judges it; gaps come back as questions or backlog rows.
- [ ] The desktop group in the Sandbox runner (after the owner's go-ahead): a frozen interface, a Qt warning, an engine that exits, the panel, a Diagnostics toast and a bundle preview, in the real app.
- [ ] `lil dev spec-report`, `privacy-scan`, `cargo deny`; every build check green; the allow list's remaining rows listed in the PR with their plans (PDF-R20).
- [ ] The merge summary states the protected files (`dev/protected-paths.txt`, `dev/diagnostics-allow.toml`, `crates/lil-cli/src/dev/merge.rs`, `merge_flow.rs`).

## Needs the owner (collected)

1. **Review this plan.**
2. **Taste:** the explanation pages' wording rules (Task 1) and ten sample pages (Task 21).
3. **Taste:** the Diagnostics panel's look (Task 25's grabs).
