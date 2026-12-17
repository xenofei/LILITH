# Plan 4e — Point and Note Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> APPROVED by the owner on 2026-12-13.

**Goal:** In every LILITH app window, the owner can point at any part of the running app, write what should change, and send it. Small notes run Claude Code straight away on a branch and come back as a before/after to approve. Big notes go to the orchestrating session's queue.

**Architecture:**
- **Spec first** (QA-029). Task 1 writes a new §6.10, "Point and note", with rules QA-091 to QA-097, and **Appendix K, "Point and note formats"** (note folder, `note.json` v1, states, the runner's limits). `EXPECTED_RULE_COUNT` goes from 1082 to 1089.
- **Picking lives in the C++ shim, not in each window.** The `NotePicker` singleton in `Lilith.Shim` installs one application-wide event filter while picking. It works in every `QQuickWindow`: the shell, floating KDDockWidgets windows, the confirmation window and any later app. It swallows input, finds the item under the cursor, draws the outline in an overlay item it adds to that window, and describes items through `NoteSource`, which reads the QML file, line and column the engine recorded.
- **Everything else is Qt-free Rust in a new crate, `crates/lil-notes`:**
  - the note model and states;
  - the store in local data;
  - the size rule;
  - the small-run limits;
  - repo-relative source paths;
  - the runner: queue, worktree, `claude` run, checks;
  - landing helpers.

  `lil_qt` wraps the store for QML (`NotesBridge`). `lil-cli` adds a thin `lil dev notes` command (protected file) and an unprotected `lil note`.
- **One runner worktree.** Small runs happen one at a time in one long-lived worktree with its own incremental `build/dev`, reset to each note's base commit. This avoids a fresh build per note.
- **The app never pushes and holds no GitHub access.** The orchestrator lands approved changes with `lil dev notes land`, pushes them itself, and marks them landed.

**Tech Stack:** Rust (2024 edition, the workspace's crates), Qt 6.12 QML, the C++ shim (adds `Qt6::QmlPrivate` for `QQmlData`), cxx-qt, KDDockWidgets, the unmodified `claude` CLI, git worktrees.

**Spec:** `docs/superpowers/specs/2026-10-12-lilith-design.md` (after Task 1: §6.10, QA-091–QA-097, Appendix K). Design: the approved design of 2026-12-13, carried into §6.10 by Task 1.

**Execution method:** subagent-driven, with the integration branch `plan-4e`, one pull request, and the owner merging through merge-flow.

**Starts after:** pull request 134 (plan 4c) merges. It comes before every other post-#134 item (owner decision, 2026-12-13).

## Owner decisions recorded for this plan

- **OD-1** (2026-12-13) The feature: click or select any section, part or module of any LILITH app, attach a note, and have the frontier model (Claude Code) start on it.
- **OD-2** (2026-12-13) Split by size: small notes start straight away on their own branch and are approved by before/after in the app. Big notes go to the orchestrator for planning, build and review.
- **OD-3** (2026-12-13) Screenshots are sent as they are. Workspace pictures, adult work included, are not blurred or masked.
- **OD-4** (2026-12-13) This plan comes first after pull request 134.
- **OD-5** (2026-12-13) The design, with the orchestrator's calls on its open questions, is approved.

## Rulings (plan-writer, 2026-12-13)

Format: what, why, cost if wrong.

- **P4e-R1** New rules QA-091–QA-097 in a new §6.10. The feature is developer tooling, which §6.2 already governs (the guard, merge-flow). Why: a new feature needs rules of its own, not clarifications of others. Cost if wrong: renumbering seven ids.
- **P4e-R2** Picking is C++ in the shim, with an application-wide event filter. Why: it is the only place that sees every `QQuickWindow`, floating dock windows and later apps included, so no window needs a hook. Cost if wrong: QML overlays per window, which a new window could forget.
- **P4e-R3** Source lines come from `QQmlData` (`QtQml/private/qqmldata_p.h`), behind one shim function. Task 2's spike confirms the fields on Qt 6.12. Why: it is what Qt's own inspector uses, and it is the only way to a line number. Cost if wrong: file-only locations, which still beat module names.
- **P4e-R4** Source paths are repo-relative. A table maps QML module URIs to repo folders: `Lilith.UiKit` → `apps/lil-ui-kit/`, `Lilith.Web` → `apps/lil-web/`, `Lilith.Shim` → `apps/lil-qt-shim/`. A `qrc:` path outside the table is kept as it is and marked `unmapped`. Why: no local path reaches the model or the repo. Cost if wrong: a wrong folder, found by the universal test (Task 12).
- **P4e-R4a** (after spike 14) A `file:` URL inside the checkout becomes repo-relative, matched on the module folder in its path. Any other `file:` URL keeps only its file name, marked `unmapped`. Why: a `file:` URL holds a local path, which must never reach a note or the model. Cost if wrong: one function in `lil-notes`.
- **P4e-R5** Notes live in `Env::dev_notes_dir()` = `<local dir>\dev-notes\<id>\`, never in the repo. Ids are `dn_` plus 12 lowercase hex characters, so they never clash with region notes (`n_`). Why: the design keeps notes local, and the ids must not mix with region notes. Cost if wrong: a moved folder.
- **P4e-R6** One runner worktree, `<checkout parent>\lilith-notes-runner\`, reset per note with `git checkout -B note/<id> <base>` and kept between notes, with its own `build/dev`. It counts as one of the live worktrees. Why: an incremental build takes minutes, and a fresh build per note would take most of an hour. Cost if wrong: slower small runs.
- **P4e-R7** The small-run limits are fixed constants:
  - `SMALL_MAX_FILES = 3` and `SMALL_MAX_CHANGED_LINES = 80`, both counted over non-test files;
  - allowed paths: `apps/**/*.qml` and `apps/**/*.js`;
  - test files under `apps/**/tests/` are allowed and not counted;
  - anything else escalates;
  - run time limit 30 minutes;
  - one run at a time.

  Why: a small note is a quick change to the QML surface that the owner can judge from a before/after alone; a larger change, or one outside `apps/`, needs planning and review, so it goes to the orchestrator. Cost if wrong: one constant.
- **P4e-R8** States are polled, not pushed. While the Point and note panel or any note marker is visible, `NotesBridge` rereads the changed `state.json` files every 2 s, comparing modification times. Why: the worker is another process, and polling a dozen small files costs nothing. Cost if wrong: a file watcher later.
- **P4e-R9** The app starts the worker as `lil.exe dev notes work --exit-when-idle 60` from its own folder (`deploy.cmake` already ships `lil.exe`), detached with no console. A named lock keeps one worker per channel. Why: a run survives the window that sent it (design §6). Cost if wrong: two workers wait on the lock, nothing more.
- **P4e-R10** "Try this build" starts the runner's build of the note's proposed commit, which changes only QML and JS under `apps/` (only while `build_holds` says the build is the note's), beside the running app, on a test channel of its own, `test-try-<the note id without dn_>`, with an empty test root made at each start in the user's temporary folder. Nothing is stopped: the owner's app stays open and its core is never drained. Through the suite's own paths the tried build doesn't open the owner's workspaces, `suite.toml` or caps; it runs with the owner's rights, so the change is read before it is tried, as before Approve, and the panel says so beside the button. Why: the core trusts clients only from its own folder, so the runner's build can't use the owner's core, and a model-built build must not be pointed at the owner's real workspace; the owner's choice, 2026-12-15. Cost if wrong: the tried build shows empty panels; and as it runs with the owner's rights, a change tried unread can do what any program the owner starts can do, as an approved one could.
- **P4e-R11** The orchestrator's queue is read with `lil dev notes list --size big` and updated with `lil dev notes mark`, and AGENTS.md says so. No hook is added. Why: hooks change Claude Code settings, which needs the owner's yes (design §6). Cost if wrong: a later one-line hook, if the owner wants one.
- **P4e-R12** The exact `claude` arguments are pinned in one constant, `CLAUDE_ARGS_V1` in `lil-notes`. Task 2 confirms them against the installed CLI's `--help` and records them in the spike document. A version whose help lacks one of them stops the runner with `notes.claude_unsupported`. Why: the CLI's flags change. Cost if wrong: one constant.
- **P4e-R13** Read first, then test: no code the model wrote runs before the owner has read the change. The worker builds the change (compiling only) and proposes it with its diff; its suites and its before and after pictures run only when the owner presses "Run checks" in the Point and note panel or runs `lil dev notes check <id>`, still in the test runner's untrusted mode and followed by `land`'s re-checks before any git. Why: the owner's decision, 2026-12-15; the in-process fence of `LIL_UNTRUSTED_QML` can't contain everything the app's own types and Qt's reach, so it is a second line, not the first. Cost if wrong: one extra click per note, and the pictures come later; an OS sandbox (roadmap backlog) would let the checks run before reading again.

## Number registry

| Item | Now | Plan allocates | Task |
|---|---|---|---|
| Rules | QA-090 | QA-091–QA-097 | 1 |
| `EXPECTED_RULE_COUNT` | 1082 | 1089 | 1 |
| Appendix | J | K | 1 |
| Spike document | 13 | `docs/spikes/14-point-and-note.md` | 2 |
| Panels | 12 ids | `notes` appended (13th) | 9 |
| Shortcut | — | `notes.pick` = Ctrl+Shift+N (global) | 7 |
| Crate | — | `crates/lil-notes` | 3 |
| Error codes | — | `notes.claude_unsupported`, `notes.no_source`, `notes.locked`, `notes.lock_timeout` (task 3), `notes.busy` | 3, 10 |

## Names that are contracts

- **Note folder:** `note.json`, `note.md`, `state.json`, `window-<n>.png`, `pick-<n>.png`, `replies.jsonl`, and `run/` holding `report.json`, `diff.patch`, `before-<n>.png`, `after-<n>.png` and `log.jsonl`.
- **Kinds:** `change`, `broken`, `idea`. **Sizes:** `small`, `big`.
- **States:**
  - Small notes: `draft → queued → running → proposed → approved → landed`.
  - Side states: `rejected`, `escalated` (now big), `waiting_quota`, `interrupted`, `failed`, `refused`.
  - Big notes: `draft → queued → taken → waiting_owner → building → in_review → landed`, plus `rejected`.
  - A reply puts a small note from `proposed` back to `queued`.
- **Labels:** the label path joins with ` › ` (U+203A between spaces). Each step is a part's `noteName`, else its `objectName`, else its QML type without the version.
- **UI words:** "note marker", never "pin". "Pointed part" for what a note points at, never "pick" in UI text (the contract names keep `picks`, `label_path` and `picked`). "The Point and note button" in the top bar, never "flag". The panel's title is "Point and note" (id `notes`), never "Notes", which the Inspector's tab and Review's notes use for region notes. The words "Point and note", "Send", "Save for later", "Approve", "Reject", "Reply", "Make it big", "Try this build". Error messages follow the kit's existing style.

## Global Constraints

Plans 4a, 4b and 4c's Global Constraints bind this plan unchanged. In particular:
- **Protected files:** this plan changes `crates/lil-cli/src/dev/mod.rs` (one `DevCommand` variant and its arm), `crates/lil-cli/src/dev/spec_report.rs` (the rule count) and `/Cargo.toml` (the new crate in the workspace). The pull request names all three.
- **Tests:** targeted runs only. A QML suite runs one per `ctest` call. `lil_qt` filters add `and not binary(e2e)`. Spec tests run with `--profile spec --ignore-default-filter`. Every test carries `// spec: QA-09x`.
- **Bridge code:** logic lives in Qt-free modules; `src/qt/` holds wrappers only.
- **Never in a test:**
  - the real `claude`. Tests use the `fake-claude` test double from Task 10;
  - a real window outside the hands-off pop-up;
  - the system clipboard;
  - a real `suite.toml`, workspace or channel;
  - network access.
- **Never in the runner:**
  - `git push`, `git merge` into `main`, or `gh`;
  - edits under `.github/`, `.claude/` or the paths in `dev/protected-paths.txt`;
  - reading or copying the Claude Code sign-in (ARCH-062).
- **Untrusted text** (ARCH-060): the note text and everything captured go to the model inside a `<note-data>` block, marked as data. Visible text read from the app is untrusted too.
- **Privacy:** no local path, user name or screen size in the repo, a commit message or a pull request. `note.md` names repo-relative paths only (P4e-R4).
- **Copy and terms:** the words in "Names that are contracts" are used verbatim.

## Review Focus

1. **Windows other than the main shell.** A floating dock window or the confirmation window: picking works there, the outline appears in that window, and the crop comes from that window. Test: Task 6, `picks_in_a_floating_dock_window`.
2. **Items with no recorded line.** Spike 14 found that every item made from QML has a line, `Loader`, `Repeater` and delegate items included; only items created in C++ have none. Such an item takes the source of its nearest ancestor that has a line. When no ancestor has one (a window's root item, KDDockWidgets' C++ floating window and title bar), `source` is `null` and the label still reads well. Tests: Task 5's `describes_loader_repeater_and_delegate_items` (expects lines) and `a_cpp_item_takes_its_nearest_ancestors_line`.
3. **Scaled displays.** At a device pixel ratio of 1.25, 1.5 or 2, crops match the outlined part: the rect is stored in device pixels. Test: Task 6, `crop_matches_the_outline_at_fractional_scale`.
4. **A worker that dies.** If the PC sleeps or the worker is killed mid-run, the note becomes `interrupted`, never stays `running`. A plan-limit wait survives a restart. Test: Task 10, `a_killed_run_is_interrupted_on_next_start`.
5. **A failed capture.** The note text is never lost. The note is saved with `capture_failed: true` and can still be sent. Test: Task 8, `a_failed_capture_keeps_the_text`.

---

## Tasks

### Part A — spec, spike, core

### Task 1: Spec — §6.10 and Appendix K

**Files:** Modify `docs/superpowers/specs/2026-10-12-lilith-design.md` and `crates/lil-cli/src/dev/spec_report.rs` (protected: the count only). Test: `crates/lil-spec-tests/tests/point_and_note_4e.rs` (create; expected-fail entries in `crates/lil-spec-tests/expected-fail.toml`, one per rule, removed by the task that makes each pass).

**Scope.** Write §6.10 with seven rules, each one sentence or a short list, from the approved design:
- **QA-091**, picking: any visible part of any app window, the move out and in, several picks, a rectangle, selected text, Esc, no click reaching the app, and Ctrl+Shift+N plus the top-bar flag.
- **QA-092**, the note: the three kinds, the suggested size the owner can flip, save for later, send, and locked once sent, with replies only.
- **QA-093**, what is captured: the Appendix K fields; screenshots sent as they are (OD-3); and the one-note masked resend, offered only after `refused`.
- **QA-094**, where notes are kept: P4e-R5, and never in the repo.
- **QA-095**, small runs: P4e-R6, R7, R9 and R12; the refused actions; untrusted data; waiting at the plan limit and never buying extra usage; and turning into a big note on any limit.
- **QA-096**, after a run: the before/after, approve, reject, reply and make it big; landing by the orchestrator only; the build's plan branch, else `notes`; never `main`; and the app never pushing.
- **QA-097**, scope:
  - every app window through the shim;
  - `lil note`;
  - small runs offered only in builds with a source stamp, and everything big in `stable`;
  - the orchestrator's queue commands (P4e-R11).

Appendix K holds the "Names that are contracts" above, the `note.json` v1 field list from Task 3, and the state table. Add `QA-091`–`QA-097` to ARCH-016's list of `lil` subcommands where `lil note` and `lil dev notes` belong.

- [ ] **Step 1:** Write the spec tests, one per rule. Each asserts a public fact the rule fixes. For example, QA-097: `lil dev notes --help` lists `work`, `list`, `mark` and `land`. Add each to `expected-fail.toml`.
- [ ] **Step 2:** Write §6.10 and Appendix K, and set `EXPECTED_RULE_COUNT = 1089`.
- [ ] **Step 3:** Run `cargo run -q -p lil-cli -- dev spec-report`. Expected: 1089 rules, 0 dangling, 0 private citations.
- [ ] **Step 4:** Commit `docs: point and note — §6.10, QA-091–QA-097 and Appendix K (plan 4e)` on its own (QA-029), then run the privacy scan.

### Task 2: Spike — QML source lines and headless Claude Code

**Files:** Create `docs/spikes/14-point-and-note.md` (from `docs/spikes/TEMPLATE.md`) and a throwaway probe under `spikes/14/` that is not committed.

**Questions, each answered with what was run and what came out:**
1. On Qt 6.12, does `QQmlData::get(obj)` give a line and column for items created from a QML file?
   - Check each of these: plain items, `Loader` content, `Repeater` and `ListView` delegates, `Component.createObject`, KDDockWidgets' frame items, and items made in C++.
   - Which field names are used, and which header holds them?
   - What does `qmlContext(obj)->baseUrl()` give for each of these?
2. Can `QQuickWindow::grabWindow()` take a picture of a floating KDDW window and of the confirmation window? How long does it take for a window at 2400 by 1350 logical pixels at a scale of 1.5 (a test size)? The 1 s budget is QA-093's.
3. For the installed `claude` CLI:
   - Its version.
   - The exact flags for a non-interactive run: print mode, a JSON or stream-JSON result, a fixed allowed-tools list, a deny list, a permission mode that never prompts, and a structured final report.
   - What a run that hits the plan limit prints, and its exit code. Read this from the docs or the help; don't provoke it.
   - Record the argument list that becomes `CLAUDE_ARGS_V1`.
4. Where do recent Qt warnings and errors go today? Confirm that the logs folder's newest `lil-image.<date>.log` can be tailed safely while the app writes to it.

- [ ] **Step 1:** Build the probe, outside the committed tree. It runs offscreen. Real windows only under the hands-off pop-up, and only if offscreen can't answer question 2.
- [ ] **Step 2:** Write the spike document with numbers and the pinned argument list. Commit `docs: spike 14 — QML source lines, window grabs and headless Claude Code (plan 4e)`.

**Gate:** if question 1's answer is "no line for plain items", stop and report. P4e-R3 then falls back to file-only, and the orchestrator re-rules before Task 5.

### Task 3: `lil-notes` — the note model and store

**Files:**
- Create `crates/lil-notes/{Cargo.toml, src/lib.rs, src/note.rs, src/store.rs, src/paths.rs}`.
- Modify `/Cargo.toml` (protected: add the member).
- Modify `crates/lil-platform/src/env.rs` (add `dev_notes_dir`).

**Interfaces (produces):**
- `pub struct NoteId(String)`, with `NoteId::new() -> NoteId` (`dn_` plus 12 hex characters) and `parse(&str) -> Result<NoteId, NoteError>`.
- `pub enum Kind { Change, Broken, Idea }` and `pub enum Size { Small, Big }`.
- `pub enum State { Draft, Queued, Running, WaitingQuota, Proposed, Approved, Landed, Rejected, Escalated, Interrupted, Failed, Refused, Taken, WaitingOwner, Building, InReview }`. serde names are snake_case.
- `pub struct Pick { label_path: Vec<String>, qml_type: String, object_name: Option<String>, note_name: Option<String>, source: Option<SourceLoc>, chain: Vec<SourceLoc>, rect: RectPx, window: u32, visible_text: Option<String>, selected_text: Option<String>, props: serde_json::Map<String, Value>, crop: Option<String> }`
- `pub struct SourceLoc { file: String, line: Option<u32>, column: Option<u32>, qml_type: String, unmapped: bool }`
- `pub struct Note { schema: u32 /*1*/, id, created_utc, sent_utc: Option<_>, app: String, kind, size, size_reason: String, text, picks: Vec<Pick>, windows: Vec<WindowShot>, context: Value, recent: Recent, build: BuildStamp, capture_failed: bool }`
- `pub struct BuildStamp { commit: Option<String>, dirty: bool, channel: String, plan_branch: Option<String> }`
- `pub struct Store`, with these methods:
  - `Store::open(dir: PathBuf) -> Store`
  - `save_draft(&Note) -> Result<()>`
  - `send(&NoteId) -> Result<()>`, which locks the note: `note.json` becomes read-only and later saves return `notes.locked`
  - `reply(&NoteId, text) -> Result<()>`
  - `set_state(&NoteId, State, by: &str, detail: Option<&str>) -> Result<()>`
  - `list() -> Vec<Summary>`
  - `get(&NoteId) -> Result<(Note, StateRecord)>`
- `pub fn repo_path(url: &str) -> SourceLoc`, per P4e-R4.
- `Env::dev_notes_dir(&self) -> PathBuf`: `local_dir().join("dev-notes")`, through `guard::check_path` like `logs_dir`.

**Tests** (`#[test] // spec: QA-092` / `QA-094`):
- `ids_are_dn_and_twelve_hex`
- `a_sent_note_is_locked_and_a_save_is_refused_with_notes_locked`
- `a_reply_appends_and_never_edits_note_json`
- `states_move_only_along_the_table`: every pair outside Appendix K's table is refused.
- `writes_are_atomic`: a reader during `set_state` sees the old or the new `state.json`, never a partial one. It uses `lil_platform`'s atomic write.
- `repo_path_maps_the_three_modules_and_marks_others_unmapped`
- `the_store_lives_in_local_data_not_the_repo`
- `note_json_round_trips_v1`

- [ ] Steps: write the failing tests, then run them. Expected: FAIL, not compiled. Then implement, run them again (expected: PASS), clippy with `-D warnings`, and commit `feat: lil-notes — the note model and store (plan 4e)`.

### Task 4: Build stamp — commit, dirty, plan branch

**Files:** Modify `crates/lil-qt/build.rs`. It emits `cargo:rustc-env` for `LIL_SOURCE_COMMIT`, `LIL_SOURCE_DIRTY`, `LIL_PLAN_BRANCH` and `LIL_SOURCE_ROOT`, with `cargo:rerun-if-changed` on `.git/HEAD` and the current branch's ref. Create `crates/lil-qt/src/build_stamp.rs` (Qt-free). Expose the stamp through `Core` (`core_object.rs`) as `sourceCommit`, `sourceDirty`, `planBranch` and `sourceStamped`.

**Scope:**
- At build time, record `git rev-parse HEAD`, whether `git status --porcelain` is empty, and the current branch when it matches `plan-*`, plus the checkout root in an environment variable used by the runner only.
- The root is never shown in QML or written to a note.
- No git, or an installed `stable` build, gives `sourceStamped = false`.

**Tests:**
- `lil_qt` `stamp_reads_commit_and_dirty_from_the_build_env` (Qt-free module).
- `stable_builds_are_unstamped`.
- `// spec: QA-097`.

- [ ] Steps as in Task 3. Commit `feat: the app knows the commit and plan branch it was built from (plan 4e)`.

### Part B — picking and capture

### Task 5: Shim — `NoteSource`

**Files:** Create `apps/lil-qt-shim/src/NoteSource.{h,cpp}`. Modify `apps/lil-qt-shim/CMakeLists.txt` (`Qt6::QmlPrivate`). Test: `apps/lil-ui-kit/tests/tst_note_source.qml` plus `Fixture*.qml` files beside it.

**Interfaces:** `LilShim.describeItem(item) -> object`, which returns `{labelPath: [string], qmlType, objectName, noteName, source: {url, line, column} | null, chain: [{url, line, column, qmlType}], rect: {x, y, width, height} /*device px, window-relative*/, windowId, visibleText, props: {enabled, visible, checked?, currentIndex?, text?}}`.
- `noteName` is read from a plain `property string noteName` on any item. This is a convention, not a new type.
- `props` gains `selectedText` when the item is a text item with a non-empty selection (QA-091's selected-text pick).
- URLs stay raw here. `repo_path` maps them in Rust (P4e-R4, P4e-R4a).
- The file comes from the compilation unit (`compilationUnit->fileName()`), never `context->url()`, which names a type's own file at the root of an instance (spike 14).

**Tests** (`// spec: QA-091, QA-093`):
- `describes_a_plain_item_with_file_and_line`
- `describes_loader_repeater_and_delegate_items` (Review Focus 2): each has its own line
- `a_cpp_item_takes_its_nearest_ancestors_line`, and `null` when no ancestor has one
- `the_chain_walks_to_the_window`
- `note_name_wins_over_object_name_wins_over_type`
- `rect_is_in_device_pixels`

- [ ] Steps as in Task 3. Commit `feat: the shim describes any QML item with its source line (plan 4e)`.

### Task 6: Shim — `NotePicker`

**Files:** Create `apps/lil-qt-shim/src/NotePicker.{h,cpp}`. Test: `apps/lil-ui-kit/tests/tst_note_picker.qml`.

**Interfaces:**
- Properties:
  - `LilShim.picker.active: bool`
  - `hovered: object`, from `describeItem`
  - `picks: list<object>`
  - `rectMode: bool`
- Methods: `start()`, `stop()`, `outward()`, `inward()`, `clear()`.
- Signals: `picked(object)`, `finished(list<object> picks)`, `cancelled()`.

**Behaviour:**
- While active, one application-wide event filter takes all mouse, wheel and key input of every `QQuickWindow`, and no event reaches the app.
- Hover finds the deepest visible, enabled-or-not item under the cursor with a non-zero size, skipping the picker's own overlay.
- Wheel, or Alt+Up and Alt+Down, moves `hovered` to the parent and back.
- A click adds a pick.
- A drag of more than 6 logical pixels adds a rectangle pick (`qmlType: "Region"`, the window's label path).
- Shift+click adds a pick and stays active. A plain click finishes.
- Esc cancels.
- The overlay is a `QQuickItem` added to the hovered window's `contentItem` on top: an accent outline plus a label with the label path. It is removed on stop.
- Picking costs nothing when inactive: no filter is installed.
- Hidden windows are never picked (KDDockWidgets keeps hidden 1 × 1 indicator windows among the top-level windows).
- A crop is the item's logical rectangle times `window->devicePixelRatio()`; the grabbed picture reports a ratio of 1 (spike 14).

**Tests** (`// spec: QA-091`):
- `no_click_reaches_the_app_while_picking`
- `outward_and_inward_walk_the_parents`
- `shift_click_keeps_picking_plain_click_finishes`
- `a_drag_makes_a_region_pick`
- `esc_cancels_and_removes_the_overlay`
- `picks_in_a_floating_dock_window` (Review Focus 1)
- `crop_matches_the_outline_at_fractional_scale` (Review Focus 3; run with `QT_SCALE_FACTOR=1.5`, not the offscreen config's `dpr`, which leaves windows at 1)
- `no_event_filter_when_inactive`

- [ ] Steps as in Task 3. Commit `feat: the shim's picker works in every app window (plan 4e)`.

### Task 7: Shortcut and the Point and note button

**Files:** Modify `crates/lil-qt/src/shortcuts.rs` (`PLAN_4E` with `notes.pick` = `Ctrl+Shift+N`, global), `apps/lil-ui-kit/qml/shell/TopBar.qml` (the Point and note button, an `IconButton`), `ShellWindow.qml` (the shortcut starts the picker), and Settings (a "Show Point and note" switch, default on).

**Tests:**
- `shortcuts::plan_4e_has_no_conflicts` (Rust).
- `tst_top_bar.qml`: `the_button_starts_the_picker`, and `hidden_when_the_setting_is_off`.
- `// spec: QA-091`.

- [ ] Steps as in Task 3. Commit `feat: Ctrl+Shift+N and the Point and note button start pointing (plan 4e)`.

### Task 8: Capture — `NotesBridge`

**Files:**
- Create `crates/lil-qt/src/notes_capture.rs` (Qt-free) and `crates/lil-qt/src/qt/notes_bridge.rs`.
- Modify `build.rs` and `qt/mod.rs`.
- Shim: `LilShim.grabWindow(windowId) -> image path` (writes a PNG).

**Interfaces:**
- `NotesBridge.capture(picksJson, contextJson, kind) -> draftId`. It converts `describeItem`'s camelCase to `note.json`'s snake_case, and it:
  - grabs each window that holds a pick, plus crops (P4e-R4 maps sources);
  - collects `recent`: the last 50 `eventLog` rows, or 200 for `broken`; `diagnostics.recent` (20); and for `broken` only, the last 200 lines of today's app log;
  - fills `build` from Task 4;
  - stores `picture_rects` (the rects of image items in each window) for the masked resend.
- `save(draftId, text, kind, size)`, `send(id)`, `reply(id, text)`, `approve(id)`, `reject(id)`, `makeBig(id)`, `resendMasked(id)`.
- A `notes` list model and polling (P4e-R8).
- `ShellWindow.noteContext()` returns `{visiblePanels, workspaceId, selection: {assetId, version}?, reviewView?, filter?, theme, window: {w, h, scale}}`.

**Tests** (`// spec: QA-093`):
- Qt-free:
  - `recent_takes_more_for_broken`
  - `a_failed_capture_keeps_the_text` (Review Focus 5)
  - `masked_resend_blacks_only_picture_rects`
  - `no_local_path_in_note_md`
- QML (`tst_notes_capture.qml` with `FakeCore`): `capture_saves_a_draft_with_crops_and_context`.
- Timing: `capture_of_a_large_window_is_under_one_second`, offscreen, at 2400 by 1350 logical pixels and a scale of 1.5 (a test size). Skip with a reason if the machine is under load, as in plan 4c's timing tests.

- [ ] Steps as in Task 3. Commit `feat: a note captures picks, windows and context (plan 4e)`.

### Task 9: Note box, Point and note panel, note markers

**Files:**
- Create `apps/lil-ui-kit/qml/notes/{NoteBox.qml, NotesPanel.qml, NoteMarkers.qml, BeforeAfter.qml}`.
- Modify `qml/shell/Panels.js`: append `{id: "notes", title: "Point and note", ...}` at the end.
- Tests: `tst_note_box.qml`, `tst_notes_panel.qml`, `grab_notes.qml`.

**Scope.**
- The note box opens beside the first pointed part with the text, kind, size and reason, "Save for later" and "Send".
- After sending it is locked, and "Reply" stays available.
- The Point and note panel lists every note from every app, with a filter by app and by state. It shows live state, the before/after for `proposed`, Approve, Reject, Reply, "Make it big" and "Try this build" (P4e-R10). For a `running` note it shows live progress: the last lines of `run/log.jsonl` in words (the tool used, the file touched, the test run).
- For big notes it shows the orchestrator's state and link.
- Note markers, at the pointed part's rect, show for notes made in the current panel layout, coloured by state. Hovering one shows the text and state.
- `refused` shows the plain reason and "Resend with pictures masked".
- The size chip is hidden when `sourceStamped` is false: every note is big then (QA-097).

**Tests** (`// spec: QA-092, QA-096`):
- `a_sent_note_cannot_be_edited_only_replied`
- `size_flips_with_one_click`
- `proposed_shows_before_after_and_the_four_actions`
- `refused_offers_the_masked_resend`
- `unstamped_builds_have_no_small_size`
- `markers_follow_state_colours`

Run the grab with `ctest --preset grabs -R "^grab_notes$"`.

- [ ] Steps as in Task 3. Commit `feat: the note box, the Point and note panel and note markers (plan 4e)`.

### Part C — runner, CLI, landing

### Task 10: The runner — `lil dev notes work`

**Files:**
- Create `crates/lil-notes/src/{size.rs, limits.rs, runner.rs, claude.rs}` and `crates/lil-notes/tests/runner.rs`.
- Create a test double, `crates/lil-notes/tests/fake-claude/` (a tiny bin target, `fake-claude`, whose behaviour is chosen by an environment variable).
- Modify `crates/lil-cli/src/dev/mod.rs` (protected: `DevCommand::Notes(NotesCommand)` with `work`, `list`, `mark` and `land`; the arm calls `lil_notes::cli::run`).

**Interfaces:**
- `pub fn suggest_size(picks: usize, kind: Kind) -> (Size, &'static str)`: small for one or two picks of kind `change`, big otherwise, with the reason in words.
- `pub fn check_small(diff: &DiffStat) -> Result<(), Escalate>` (P4e-R7).
- `pub struct Runner { store, checkout: PathBuf, worktree: PathBuf, claude: PathBuf }`, with `run_next(&mut self) -> Result<Option<NoteId>>`.

**Each run:**
1. Take the lock.
2. Reset the worktree with `git checkout -B note/<id> <commit>`.
3. Copy the note's PNGs into `test-results/notes/<id>/`. That path is in `.gitignore`; add it if missing.
4. Write `note.md` as the prompt, with `<note-data>` wrapping.
5. Start `claude` with `CLAUDE_ARGS_V1` and stdin as the prompt, under a 30-minute limit. Its JSON events stream into `run/log.jsonl` as they arrive, for the Point and note panel's live progress. This needs a streaming spawn beside `lil_platform::process::run_hidden_with_input`, which only returns at the end.
6. Parse the report.
7. Run `check_small` on `git diff --numstat`.
8. Run `cargo fmt --check` if any Rust changed (which escalates anyway), plus the covering QML suites the report names, one `ctest` call each.
9. Write `diff.patch` and `run/report.json`, then set `proposed`, `escalated`, `failed`, `refused` or `waiting_quota`.

On start, any `running` note becomes `interrupted`. A `waiting_quota` note retries after the reset time the CLI printed, or after 15 minutes when none was printed. The runner never passes an option that spends extra usage.

**Tests** (`// spec: QA-095`, `fake-claude` only, temporary git repos):
- `a_small_change_ends_proposed_with_diff_and_report`
- `a_change_outside_apps_escalates`
- `more_than_three_files_escalates`
- `a_refusal_ends_refused`
- `the_plan_limit_waits_and_retries`
- `a_killed_run_is_interrupted_on_next_start` (Review Focus 4)
- `one_worker_per_channel`
- `the_runner_never_pushes`: the fake's `git` shim records commands, and none is `push`.
- `protected_paths_in_the_diff_escalate`
- `note_data_is_wrapped_as_untrusted`
- `cli_lists_work_list_mark_land`
- `an_unsupported_claude_stops_with_notes_claude_unsupported`

- [ ] Steps as in Task 3. Commit `feat: lil dev notes work runs small notes in one worktree (plan 4e)`.

### Task 11: Big-note queue, landing and `lil note`

**Files:**
- Create `crates/lil-notes/src/land.rs` and `crates/lil-cli/src/user/note.rs` (unprotected: a variant in `src/user/mod.rs`).
- Modify `AGENTS.md` (the queue section, P4e-R11). It also says that notes and their queue are kept per channel: the orchestrator reads and marks the stable queue with the installed `lil.exe` and the dev queue with the dev build, and `work` and `land` run only on dev channels (Appendix K, "Channels").

**Interfaces:**
- `lil dev notes list [--size big|small] [--state S]` prints one JSON line per note.
- `lil dev notes mark <id> <state> [--link <text>] [--detail <text>]`.
- `lil dev notes land <id> --onto <branch>` does the following, in order, and never pushes:
  1. In the runner worktree, rebase `note/<id>` onto `<branch>` with `TZ=UTC --reset-author-date`.
  2. Rerun the covering suites from the report.
  3. Fast-forward the local `<branch>` (`git fetch . note/<id>:<branch>`).
  4. Print the push command for the orchestrator.
  5. Leave the note `approved`: `land` takes only an `approved` small note. The orchestrator marks it `landed` after pushing.
- `--onto` defaults to the note's `plan_branch`, else `notes`. A `notes` branch that doesn't exist is created from `origin/main`.
- `lil note "<text>" [--kind change|broken|idea] [--attach <file>]...` makes a big note with no picture, with the core's last 50 events (200 for `broken`) and the attached files copied in.

**Tests** (`// spec: QA-096, QA-097`):
- `land_rebases_tests_and_fast_forwards_without_pushing`
- `land_defaults_to_the_plan_branch_then_notes`
- `land_never_targets_main`
- `lil_note_makes_a_big_note_with_events`
- `list_filters_by_size_and_state`
- `mark_follows_the_state_table`

- [ ] Steps as in Task 3. Commit `feat: the big-note queue, landing and lil note (plan 4e)`.

### Part D — universal and close-out

### Task 12: Universal check

**Files:** `apps/lil-ui-kit/tests/tst_note_universal.qml`.

**Scope.** For every entry of `Panels.all`, make its dock, find three items inside it, and assert that:
- `describeItem` gives a non-empty label path;
- the source maps to a repo path under `apps/` that exists, or is marked `unmapped` with a reason;
- the picker works in it when floated.

The confirmation window is checked too.

**Tests:** `every_panel_is_pickable_with_a_mapped_source`, `the_confirmation_window_is_pickable`, `// spec: QA-097`.

- [ ] Steps as in Task 3. Commit `test: every panel and window can be picked (plan 4e)`.

### Task 13: Close-out

**Files:** `README.md` (a short "Point and note" section), the roadmap row 4e, and `tools/sandbox/notes-check.ps1` (a hands-off real-window check, beside plan 4c's `tools/sandbox/browser-check.ps1`).

**Steps:**
- [ ] Write `notes-check.ps1`. Under the hands-off pop-up, it starts the look build, starts picking with the shortcut, picks the top bar, writes a note "check: rename nothing", saves it for later, checks the draft folder exists, and closes. Include a `-DryRun` mode.
- [ ] Run `-DryRun`, then the real run, only with the owner's go-ahead and an announcement.
- [ ] Run the spec report, `lil dev spec-tests` for QA-091–QA-097 (announced), and the privacy scan.
- [ ] Commit `docs: Point and note in the README and roadmap; notes-check.ps1 (plan 4e)`.

## Not in this plan

- Notes on pictures themselves (Review's region notes, APP-165).
- Notes on other programs.
- Moving the runner onto M1b director tasks (later, with no visible change).
- A Claude Code hook for the queue (P4e-R11).
- Automatic after-pictures for panels with no grab test: those offer "Try this build" (P4e-R10).

## Execution notes

- Parts A and B can run in parallel worktrees after Task 1: Tasks 3 and 4 beside Tasks 5 and 6. Task 8 needs Tasks 3 to 6. Task 10 needs Task 3. Task 11 needs Task 10.
- Every task follows the plan 4c process:
  1. implementer;
  2. task review;
  3. fix rounds;
  4. independent audit;
  5. the orchestrator's covering run;
  6. landing on `plan-4e`.
- The protected changes (`dev/mod.rs`, `spec_report.rs`, `/Cargo.toml`) are named in the pull request body.
