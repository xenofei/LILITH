# Plan 4c — Browse and Review Panels Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Put the browse-and-review panels on plan 4b's tools: the Asset browser with its Inbox source, the Inspector, Review with Loupe, Compare and Survey, region notes, Libraries, copy and drag-out, and the Jobs, Hardware and Home carries; plus the three core changes the owner decided on 2026-12-02 and the region-notes core.

**Architecture:**
- **Spec first** (QA-029): Task 1 writes spec **Appendix J, "Browse and review panels (plan 4c clarification)"**, from "Names that are contracts" below. No new rule ids (P4c-R1). The region-notes rules (CORE-180, APP-165) and the changed CORE-155 and CORE-177 text are already on `main` (PR #126).
- **Core before panels.** Part A is Qt-free: the spec and its tests, the `asset_changed` event, the three behaviour changes and the region-notes core (manifest, tools, index 5, `assets.query`). Part B is the Qt ground every panel stands on: the spike, the kit, the shell and the three bridge types. Part C is the panels. Tasks 1 to 8 are Part A, Tasks 0 and 9 to 13 Part B, and the rest Part C. Part A and Part B share no file, so they run side by side.
- **Three bridge types carry all asset data to QML** (`crates/lil-qt`), each a thin cxx-qt wrapper over a Qt-free module with plain Rust tests:
  - `AssetListModel`: one source (a project, a collection, a saved search, every project, or the Inbox) with filters, sort, paging, facets and removal; rows stay in the server's order.
  - `AssetDetail`: one asset's `asset.get`, kept current from its `asset:` topic: versions, rounds and takes (through `lil_schema::takes_of`), notes, status log, uses and used-by.
  - `ThumbClient`: the only caller of `app/thumbs.request`. It batches requests per frame, holds the one `thumbs` subscription, and matches answers by sha256 and size.
- **Every pixel of a workspace or inbox file comes from the thumbnail service** (P4c-R14). No panel decodes such a file itself; QML shows the cached PNG the core names, through a `file:` URL.
- **Keys go through the focus chain** (P4c-R16): global keys stay application shortcuts; the browser and Review scope is dispatched from the focused panel's key handler, so a letter typed in a text field never fires a culling key.
- **No protocol change** (P4c-R2): the note tools are ordinary tools; the panels use only tools and `app/*` methods that exist, plus `note.*`.

**Tech Stack:** as plans 4a and 4b: Rust 1.99.0 (MSVC), edition 2024, Qt 6.12.0, cxx-qt 0.10.0, KDDockWidgets 2.5.0, Qt Quick Test through CTest, `cargo-nextest`, `cargo-deny`. No new crate and no new Qt module beyond Qt Quick's own (`QtQuick.Templates`, `QtQuick.Layouts`, `QtQml.Models`).

**Spec:** `docs/superpowers/specs/2026-10-12-lilith-design.md` (1082 rules; this plan adds none, so `EXPECTED_RULE_COUNT` in `crates/lil-cli/src/dev/spec_report.rs` stays 1082 and that file isn't touched). Terms are those of `docs/GLOSSARY.md`. The plan follows roadmap row 4c (`docs/superpowers/plans/2026-10-12-roadmap.md`).

**Execution method:** subagent-driven: a fresh implementer per task, a fresh reviewer per task (adversarial where marked), an independent audit of each PR, then a whole-branch review at the end. Part A is testable with no GUI; Parts B and C are tested offscreen with `FakeCore` and, where marked, in the desktop group's Windows Sandbox runner.

**Starts after:** plan 4b is closed (it is, 2026-12-04; `main` at `0d0df503`). Every task branches from `main`.

The rules this plan implements, fully or in the part named:
- §1: ARCH-010 (the shared panels in `lil-image`), ARCH-043 (refs on the clipboard), ARCH-060 (`left_out`'s tag; the tag on notes);
- §2.3: CORE-155 (the replaced entry's trash copy and the swap), CORE-177 (a restore leaves open runs open), CORE-180 (region notes); §2.4: CORE-052 (the display of the pick's reasons, and the override);
- §3.1: APP-008 (the panels listed above), APP-010 ("Open from LILITH" and "Save to project"; P4c-R20), APP-143 (the browser and Review scope);
- §3.2: APP-019, APP-020 and APP-021 (open routing, SP-08's display, LT-06), APP-068–070 (copy and drag-out), with APP-032's rule applied to outgoing bytes (the shim handles bytes; every payload is built in Rust);
- §3.5: APP-078 (the Libraries panel; P4c-R21);
- §3.6: APP-111 (the `planned` bucket), APP-112, APP-113, APP-114 (filters, "Clear inactive", batch grouping), APP-127 and APP-132 (the display), APP-131 (HW-03c), APP-141, APP-142, APP-145, APP-147, APP-148, APP-157, APP-165;
- §3.7: APP-138 (the end-to-end measure; P4c-R23);
- copy: APP-163, APP-164.

## Owner decisions recorded for this plan

Answered in chat on 2026-12-02, after the mockup review (OD-11) and the audit of PR #126.

- **OD-16 Taste check** (OD-11, done): the tile has its badges on the picture (status top left, version bottom left, counters top right, the name underneath); the Inspector has tabs (Info, Versions, Notes, Links) with a small header above them and the actions below; regular density (each label above its value); Compare has both layouts with a switch, side by side by default and stacked for wide pictures; note pins are numbered circles.
- **OD-17 Region notes:** open notes on a version carry forward to later versions until resolved; agents can write notes, resolve any note, and edit or delete only their own; `A` adds a note and `Shift+A` hides and shows the note pins.
- **OD-18 Restore:** "Restore as new version" leaves the asset's other open takes open.
- **OD-19 Replaced list:** a `collection.save` that replaces a list puts the old list in the trash first; restoring it swaps it back, and the list it pushes out goes to the trash in turn.
- **OD-20 Notes on takes you didn't pick:** they stop counting once the run is closed, can be read while the take's files exist, and go when maintenance trashes those files.
- **OD-21 Copy open notes as instructions:** agents' notes are included, each marked with its author.

The owner decisions and rulings of plans 2a to 4b bind this plan.

## Rulings (plan-writer, 2026-12-04)

Each is cited where it applies. Format: what, why, cost if wrong.

- **P4c-R1** No new rule ids. Every name and shape this plan fixes goes into Appendix J, under the rule it clarifies. Why: the rules exist; only their details are open. Cost if wrong: a later change gives one of them its own id. The letter I is taken: `docs/reference/workspace-format.md` is "Appendix I", cited as I1 to I10.
- **P4c-R2** The protocol stays 1.4 and gains no capability and no `app/*` method. Why: `note.*` are registry tools; the app and the core ship as one build. Cost if wrong: an older core answers `tool.unknown` to a newer app, which the build-id check already prevents.
- **P4c-R3** A note is an agent's **own** when the note's `by.kind` equals the caller's actor kind; `session` isn't compared. A `ui:*` caller (you) may edit, remove, resolve and reopen any note. A refused edit or removal is `caller.not_allowed`. Why: sessions end, kinds don't (audit M3). Cost if wrong: one agent kind edits another session's note of the same kind.
- **P4c-R4** Carry-forward and `in_version` (audit M5): an open note whose `target` is `{version: V}` is shown on every sealed version later than `V` until it is resolved; nothing is copied. When a note is resolved, the core sets `resolved.in_version` to the asset's `approved_version` if that is later than the note's version, and leaves it out otherwise (and always for a note on a candidate file). No tool argument sets it. Cost if wrong: `in_version` names the newest version where an older one fixed the note.
- **P4c-R5** `notes[].by` holds an `Actor`, as CORE-180 says, although older manifest fields use `by` for a string and `actor` for the object (audit L1). Why: the rule is merged and names the field. Cost if wrong: one inconsistent field name.
- **P4c-R6** `assets.query {notes}`: `"open"` = at least one counted open note; `"any"` = at least one counted note, open or resolved; `"none"` = no counted note. The facet is `facets.notes: [{value: "open", count}]`, counted over every filter but `notes` (audit L4). A note counts when its target is a sealed version or a file of an open run (OD-20). `AssetSummary` gains `open_notes: <count>` for the tile badge. A saved search's `rule` takes `notes` with the same three values, so "Save search" keeps the filter.
- **P4c-R7** `notes_changed` (audit L5): on the asset's topic `{kind: "notes_changed", id, change: "added" | "updated" | "removed", open_notes}`; on `project:<p>` the same plus `asset_id`. A sign-off that moves or drops notes, or changes `open_notes`, publishes one `notes_changed` with `change: "updated"` and no `id`. The purge publishes nothing, as for everything else it does today: the notes it drops stopped counting when their run was closed, so no count changes, and the store has no event bus. No `previous`: note text is content and can be 2,000 characters.
- **P4c-R8** `A` and `Shift+A` work on takes and on sealed versions alike; the culling keys still don't apply to sealed versions (APP-141; audit L6). "Loupe" of a sealed version is the version's primary file in the same view.
- **P4c-R9** Hovering a note pin shows the note's text and its author (audit L7).
- **P4c-R10** Notes live only in the live manifest: a sealed version's `manifest.snapshot.json` is written without `notes` and `notes_seq` (audit L8). Why: notes are added and resolved after sealing, so a snapshot copy would be stale at once and would copy up to megabytes per version. Cost if wrong: a version folder copied out of the workspace carries no notes.
- **P4c-R11** Appendix H's "Changed after plan 4b" bullet is folded into Appendix H's own bullets by the close-out task (Task 29), when the code is on `main`, and the two older "never replaces" sentences are corrected then (audit L9, N3). Until then the bullet stays true.
- **P4c-R12** CORE-177 is built as a switch on the sign-off plan (`OtherRuns::Reject | Leave`), not by passing the open runs as `keep_runs`. Why: `keep_runs` also sets `pinned: true`, which CORE-032 reads as "never purge". Nothing in a left-open run is rewritten. Cost if wrong: a left-open run whose `target_version` is now behind signs off as the next version after the restore, which is what the spec's "for the version after it" asks.
- **P4c-R13** CORE-155: the trash reason is `collection.save`; `collection.save`'s result and its `workspace` event both carry `replaced_entry_id` (the trash entry's id), as `resource.save` does; one new fail point, `collections.after_replace_payload`, sits between the trash copy and the YAML edit.
- **P4c-R14** Panels never decode a workspace or inbox file. Tiles use the tier nearest above their size; Loupe, Compare, Survey and quick look use `large_px` in three fixed sizes only, **1024, 2048 and 4096**, so the cache holds at most three large renders of a picture (plan 4b's parked T12 M-5). "100%" in Compare means one picture pixel per screen pixel of the 4096 render, or of the original when it is smaller. Why: the thumbnail service is where untrusted decoding is bounded. Cost if wrong: a picture wider than 4,096 px can't be inspected at full size until the canvas exists (plan 5).
- **P4c-R15** How the grid follows events. The model subscribes to `workspace` (and to `inbox` for that source); it takes no `project:` subscription, whose snapshot is a whole `project.status`. For `asset_changed` (P4c-R38): a listed asset is re-read through `asset.get`, in place, at most once a frame, even if the row no longer matches the filter (a tile never vanishes while you cull); `change: "trashed"`, or a re-read that answers `asset.unknown` or `asset.trashed`, removes the row; `moved` reloads the source whatever the project (the event names only where the asset went); `created` and `untrashed` reload it when the source covers the event's project (a project source covers its own project; All, a collection and a saved search cover every project); any other change to an asset that isn't listed is ignored. A reload happens at most once a second and keeps the selection and the scroll place by `ref`. A `collection` event for the shown collection, `rescan`, `git_resumed` and `resync_required` reload the same way (after git has worked on the workspace, the watcher reconciles with no per-asset event). Facet counts are re-read at most once a second. Cost if wrong: a stale tile, or one missing after its status came to match the filter, until the next reload, which changing any filter does.
- **P4c-R16** Scoped keys: `Scope::BrowserReview` bindings are served with the map but dispatched by `ScopeKeys`, a key handler on the Asset browser's and Review's roots, so they reach a panel only through the focus chain; global bindings stay `Qt.ApplicationShortcut`. The conflict check is unchanged. Why: an application shortcut on `P` or `Space` fires while you type.
- **P4c-R17** Layout file version 2: it records `known: [panel ids]` at save. On restore, a panel in `Panels.js` that the file doesn't know is docked at its default area. A version 1 file is read with `known` = plan 4a's eight panel ids (`home`, `jobs`, `confirmations`, `hardware`, `usage`, `diagnostics`, `settings`, `backups`). Why: restore closes unknown docks, so a new panel would stay hidden for a saved layout. A new panel whose default area has no open dock in the restored layout becomes that area's first dock.
- **P4c-R18** The four new panels start their reads on first show, not at shell start (`DockedPanel` passes `shown`). Plan 4a's panels are unchanged. Why: every dock's content is created at start; the cold-start budget is 2,000 ms.
- **P4c-R19** Exported copies (APP-070) are made by the app, in `<local dir>\apps\<app>\exports\<sha256>\<name>`, when a program asks for the file URL (the MIME data's lazy retrieval). At app start, entries older than 7 days are removed; an entry on the clipboard or in a drag is never removed. Why: no core method is needed to copy a sealed file the app can already read. A cloud-only sealed file can't be exported until it is fetched; the copy command says so. The copy is made by `exports::materialize`, which the shim's `retrieveData` calls where Qt asks for the URL (the GUI thread, inside OLE's call); Qt's clipboard flush at quit asks the same way. The stall watchdog isn't paused for it: a copy that stalls the window is logged as a stall. A primary file over 64 MiB isn't left to that call: Copy, and the start of a drag, begin its copy at once off the GUI thread; Copy sets the clipboard when the copy is done, and a drag begins only once its copy is done (the owner's decision of 2026-12-04 on spike S0.5), so no `retrieveData` waits for a copy. Cost if wrong: a file just under 64 MiB on a slow disk freezes the window for the length of its copy, once per export; a drag of a larger file begins late, or not at all when the button is let go first.
- **P4c-R20** "Place / use as input" (APP-010's second dialog) moves to plan 5, where its first caller, the canvas, exists. This plan builds "Open from LILITH" (called from Home and the browser) and "Save to project" (called by the Inbox's Keep). Cost if wrong: one two-choice dialog arrives a plan later.
- **P4c-R21** The Libraries panel in this plan is generic: resources by kind and scope, name, updated, the data as read-only formatted JSON, rename, delete (to the trash) and "Show in Explorer". Kind-specific editors come with the studios that own the kinds. Cost if wrong: palettes and presets are browsable but not editable until plan 5 or 6.
- **P4c-R22** "Clear inactive" (APP-114) keeps a `cleared_before` time per workspace in the app's `jobs.json`; the Finished list hides jobs that finished before it. No record is deleted and no core call is made.
- **P4c-R23** APP-138's measure and its split. The 200 ms covers the core's query and the app's work. The core has `assets_query_facets_10000_ms = 110` (P4b-R23); the app gets the rest, **90 ms**, pinned as `asset_browser_first_page_10000_ms = 90`: from the moment a source with 10,000 assets is chosen to the frame in which the first page's tiles (200 rows, those in view created) are shown with their names and badges, not counting the wait for the core's answer (canned pages), with thumbnails already in the cache, on the offscreen platform, p95 of 20 runs. Task 0 measures it; Task 14 pins it with a bench in the `bench` label like plan 4a's budgets (the task's gate and the nightly run; not the pull-request tier, whose software renderer would make a timing gate flaky). If Task 0's p95 is above 70 ms, the owner hears before Task 14. Cost if wrong: the two halves are never gated in one run, and the tool dispatch, the encoding of 200 rows and the pipe are in neither; Task 14's real-core case logs the end-to-end time without gating it, and Task 29's real-app check looks, it doesn't measure.
- **P4c-R24** Rounds (APP-161, APP-163): Review groups takes by candidate run. Every run in the asset's manifest is numbered by `created`, oldest first, as Round 1, Round 2 and so on, and Review shows the open ones, so a round keeps its number when an earlier one is signed off; takes keep their numbers within the run.
- **P4c-R25** QA chips are drawn from the run's `qa` block in the manifest, which `asset.get` returns (workspace-format I5: keyed by file name, then check id), generically: one chip per check, its id and verdict; with no `qa` block Review shows none. The roadmap's note says `report.json`; no tool returns that file and panels read no workspace file (P4c-R14), so the block it summarises is used. Nothing writes `qa` before plan 6a.
- **P4c-R26** A sealed file opened from Explorer shows read-only in the Inspector (APP-019). "Edit → new working document" arrives with plan 5, which brings documents.
- **P4c-R27** The Loupe's Speed / Quality setting (APP-038) is a Settings entry kept in `browser.json` as `loupe: "quality" | "speed"`, default Quality: Speed scales the 512 tier, Quality asks for the fixed large sizes of P4c-R14.
- **P4c-R28** A note's region in words, for "Copy open notes as instructions": a 3 × 3 grid over the picture names the cell holding the point or the rectangle's centre ("top left", "top", "top right", "left", "centre", "right", "bottom left", "bottom", "bottom right"), followed by the numbers as percentages.
- **P4c-R29** An Inbox item selected in the browser shows in the Inspector as an Inbox item: name, size, detected time, the read metadata (tagged untrusted), and Keep and Dismiss. It has no marks, versions, notes or links.
- **P4c-R30** Default places: Asset browser and Review in the centre area as tabs beside Home; Inspector in the right area as its front tab; Libraries closed. Keys: Ctrl+7 Asset browser, Ctrl+8 Inspector, Ctrl+9 Review, Ctrl+0 Libraries.
- **P4c-R31** The panels show the core's default workspace, the one workspace a core serves (`app/thumbs.request` names none). When the default workspace changes, every model reloads and the thumbnail client forgets what it holds. Cost if wrong: showing a second workspace needs a `workspace` argument on `app/thumbs.request`, a protocol change.
- **P4c-R32** Notes on the unchosen files of a **selected** run stay stored and readable, uncounted, for as long as the run's files stay: maintenance trashes only rejected runs today (CORE-032), so nothing removes them before the asset itself goes. Whatever later trashes a selected run's leftover files calls `drop_run_notes` in the same manifest edit. Why: CORE-180 keeps such notes readable until maintenance moves the take's files to the trash, and OD-20 says the same. Cost if wrong: a manifest that slowly gathers uncounted notes, which the 500 limit doesn't bound.
- **P4c-R33** The UI kit's build lists go by folder. Task 9 replaces the per-task `qt_target_qml_sources` blocks with one list globbed from `apps/lil-ui-kit/qml/` (`CONFIGURE_DEPENDS`), and registers by its file name every `tst_*.qml`, `grab_*.qml` and `bench_*.qml` in `apps/lil-ui-kit/tests/` and `apps/lil-ui-kit/bench/` whose file no earlier line names (told by file, not by test name; labels `qml`, `grabs` and `bench`; the 1280 × 800 offscreen screen; the fonts folder and the grab folder for a grab; `${LIL_BUDGET_ENV}` for a bench). Why: with per-task blocks every Qt task changes the same two files, so no two of their PRs could share a merge batch and every rebase would conflict. Cost if wrong: if a glob can't feed `qt_add_qml_module` here, Task 9 says so and each task appends its own block, as plan 4a's did.
- **P4c-R34** Index 5 is reached by rebuilding: `open_existing` accepts only version 5, and the in-place 3 → 4 migration (`migrate_3_to_4`) goes with its test, since a migrated file would be rebuilt at once. Why: the two new columns can only be filled from the manifests. Cost if wrong: one index rebuild per workspace at the first start after the update.
- **P4c-R35** What Copy and a drag offer, by the sealed primary file's kind: a PNG gets all four formats of APP-068, except that a PNG over 64 MiB gets no "PNG" bytes (nothing that large is read into memory: the bitmap and the file carry it); another image the service renders (JPEG, WebP and the like) gets the ref, the bitmap and the file URL, and no "PNG" bytes, since there are no exact ones; any other kind gets the ref and the file URL. The bitmap is the thumbnail service's 4096 render (P4c-R14), so the app decodes only a PNG the core wrote; Copy asks for that render first and sets the clipboard when it is ready, and offers no bitmap for an `icon` answer. Cost if wrong: a pasted bitmap of a picture wider than 4,096 px is scaled down; the "PNG" bytes and the file are exact.
- **P4c-R36** Filter links (APP-145): a value the browser can filter by is a link (project, status, type, tag, rating, label, flag); every other value (seed, model, sizes, dates) is plain text until recipe search arrives (IMG-163, plan 6a). Task 1 records it on the roadmap. Cost if wrong: APP-145's "every value" is met in part for one plan.
- **P4c-R37** Compare picks no view by asset type in this plan, and no panel hides an action because of a project's `modules`: every kind shows what the thumbnail service renders, or the kind's icon, with the layout switch of OD-16; types and statuses no studio declares yet show by their id in facets and badges. Type-specific views (a turntable, a waveform) come with the studios.
- **P4c-R38** `asset_changed`: every event the core publishes on an asset's topic is followed by `workspace {kind: "asset_changed", project, asset_id, change}`, where `change` is that event's kind; and an asset's first manifest write publishes `{kind: "created"}` on its topic, so it is announced the same way. The event carries nothing else; a reader re-reads. Why: `status`, `manifest`, `candidate_run` and `version_sealed` reach only the asset's own topic today, a new asset is announced nowhere, and a `project:` subscription costs a whole `project.status` snapshot, so a grid can't follow its rows. It is an event kind on an existing topic, not a protocol change (P4c-R2). The two events are queued back to back under the bus's one lock; an event with no string `kind` isn't mirrored. `project.set_status` publishes `{kind: "status", status}` on the topic of each asset whose status it changes, as the sign-off hand-off does, so those changes are announced too. The mirror names no workspace: with a core serving a second workspace, a grid on the first re-reads or reloads for nothing, as other `workspace` kinds already allow (P4c-R31). Cost if wrong: one small event per asset change for every `workspace` subscriber (the top bar and the no-workspace banner get a callback each), and a 500-file import adds at least 1,000 events to a topic that keeps 1,024 of history and to a connection queue of 1,024, so an overflow is more likely during a large import; the grid reloads on `resync_required`.
- **P4c-R39** Spec tests are written by a test author before the code (QA-017), as plan 4b's were: Task 2 writes `versions_4c.rs`, `collections_4c.rs`, `notes_4c.rs` and `events_4c.rs` from the spec alone and merges them as expected-to-fail; Tasks 3, 4, 5, 7 and 8 only remove `expected-fail.toml` entries. Task 6's one changed value is the exception (QA-019).
- **P4c-R40** Note ids come from a per-asset counter: the manifest keeps `notes_seq`, the number of ids ever minted, and the next id is `n_` followed by one more than the larger of `notes_seq` and the highest stored id, as 8 hex digits, so a hand-edited or older manifest can't mint a used id. Why: CORE-180 says an id is never reused, and a random id checked only against stored notes could return after a removal or a purge.

## Number registry

"Now" was read on `main` at `0d0df503` on 2026-12-04; Task 1's Step 1 re-checks it and stops if it moved.

| Item | Now | Plan 4c allocates | Task |
|---|---|---|---|
| Rule ids | 1082 (`EXPECTED_RULE_COUNT`, `crates/lil-cli/src/dev/spec_report.rs`) | none (P4c-R1) | — |
| Spec appendix | H in the spec; I is `docs/reference/workspace-format.md` | J, "Browse and review panels (plan 4c clarification)" | 1 |
| Spike document | `docs/spikes/12-browse-core.md` | `docs/spikes/13-browse-panels.md` | 0 |
| Protocol | 1.4, 10 capabilities (`crates/lil-protocol/src/session.rs`) | unchanged (P4c-R2) | — |
| Error codes (`codes::ALL`) | 74 | 76: `note.unknown`, `note.limit` | 7 |
| `INDEX_SCHEMA_VERSION` | 4 (`crates/lil-core/src/index/mod.rs`) | 5 (`assets.open_notes`, `assets.notes_any`; a version 4 file is rebuilt) | 8 |
| Manifest `schema_version` | 1 | unchanged (`notes` is optional) | — |
| Fail points | 30 (`lil-testkit`'s `NAMES`, mirrored by `crates/lil-core/src/store/failpoints.rs`) | 31: +`collections.after_replace_payload` | 5 |
| Layout file `LAYOUT_VERSION` | 1 (`crates/lil-qt/src/layout_file.rs`) | 2 (P4c-R17) | 10 |
| Panels in `shell/Panels.js` | 8 | 12: `browser`, `inspector`, `review`, `libraries` | 10 |
| App state files (`<local dir>\apps\<app>\`) | `state.json` 1, `layout.json` 1 | `layout.json` 2; new `browser.json` 1 and `jobs.json` 1 | 10, 15, 27 |
| Tools | 65 | 68: `note.add`, `note.update`, `note.remove` | 7 |
| `test-params.toml` budgets (protected) | 9 | 10: `asset_browser_first_page_10000_ms = 90` | 14 |
| Shortcut actions | plan 4a's 10 | 4 panel keys (P4c-R30) and the browser and Review scope of APP-143 with `A` and `Shift+A` | 10 |
| Spec-test files (add-only) | — | `versions_4c.rs`, `collections_4c.rs`, `notes_4c.rs`, `events_4c.rs` | 2 |
| Event kinds | — | `asset_changed` on `workspace` and `created` on an asset's topic (P4c-R38); `notes_changed` (P4c-R7) | 3, 7 |

## Names that are contracts

Task 1 writes these into Appendix J. Everything else is the implementer's to name.

- **Notes in the manifest** (CORE-180): `notes: [{id: "n_<8 hex>", target: {version} | {run_id, file}, region?: {kind: "point", x, y} | {kind: "rect", x, y, w, h}, text, state: "open" | "resolved", by: Actor, utc, resolved?: {by: Actor, utc, in_version?}}]`. `x`, `y`, `w`, `h` are numbers from 0 to 1 with `x + w ≤ 1` and `y + h ≤ 1`; anything else is `params.invalid`. `text` is 1–2,000 characters after trimming. `notes_seq` beside `notes` counts the ids ever minted (P4c-R40).
- **Note tools** (`write`, module `workspace`): `note.add {project?, asset_id, target, region?, text}` → `{id, open_notes}`; `note.update {project?, asset_id, id, text?, region?: Region | null, state?}` → `{note, open_notes}` (`region: null` makes it a whole-file note; the returned `note` carries `counted` and `untrusted?` as in `asset.get`); `note.remove {project?, asset_id, id}` → `{open_notes}`. A `target` that names no sealed version or no file of an open run is `params.invalid`. Errors: `note.unknown` (`data {id}`), `note.limit` (`data {limit: 500}`), `caller.not_allowed` (P4c-R3), `asset.unknown`.
- **Notes in results:** `asset.get` gains `notes: [Note + {counted: bool, untrusted?: true}]`, every stored note, with `untrusted: true` on a note whose `by.kind` isn't `owner` (ARCH-060); `AssetSummary` gains `open_notes`; `assets.query` gains `notes` and `facets.notes` (P4c-R6).
- **Events:** `notes_changed` (P4c-R7); `workspace {kind: "asset_changed", project, asset_id, change}` and `created` on an asset's topic (P4c-R38).
- **Sign-off and maintenance:** signing off a candidate file rewrites its notes' `target` to `{version}`; the purge of a rejected run's files (CORE-032) removes that run's notes in the same manifest edit (a selected run's unchosen files: P4c-R32).
- **`collection.save`** (CORE-155): result `{collection, replaced_entry_id?, warnings?}`; event `workspace {kind: "collection", id, previous?, replaced_entry_id?}`; trash reason `collection.save`; fail point `collections.after_replace_payload` (P4c-R13).
- **`asset.import`:** `left_out: [{name, reason, untrusted: true}]`, in the result and in the all-left-out error's `data`.
- **App state** (`<local dir>\apps\<app>\`): `layout.json` version 2 with `known` (P4c-R17); `browser.json` = `{version: 1, sources: {<source key>: {filters, sort, tile_px}}, last_source, loupe: "quality" | "speed"}` (P4c-R27), where a source key is `project:<slug>`, `collection:<id>`, `all` or `inbox`; `jobs.json` = `{version: 1, cleared_before: {<workspace id>: utc}}` (P4c-R22); `exports\<sha256>\<name>` (P4c-R19).
- **Clipboard** (APP-068, ARCH-043): `application/x-lilith-ref` is UTF-8 JSON `{refs: [{ref, type, version, thumb?}]}`; the other formats follow the recipe in the roadmap's carry table. What each kind of file offers: P4c-R35.
- **Shortcut map:** scope `BrowserReview` gains APP-143's keys plus `A` (`note.add`) and `Shift+A` (`notes.toggle_pins`); global gains P4c-R30's four panel keys.

## Global Constraints

Plans 4a's and 4b's Global Constraints bind this plan unchanged: the toolchain, the owner constraints (nothing paid, no content rules, tracking and caps as built, agent confirmations, nothing personal in the repository), the test rules, isolation and desktop tests, privacy, copy and terms, and accessibility. What this plan adds or sharpens:

- **Protected files** (`dev/protected-paths.txt`). This plan changes these, each in the task named and nowhere else, and each needs the owner's approval at merge: `crates/lil-spec-tests/tests/workspace_4b.rs` (Task 6: one expected value, the QA-019 procedure), `test-params.toml` (Task 14: one budget), new spec-test files (Task 2, add-only) and `crates/lil-spec-tests/expected-fail.toml` (Task 2 adds entries; Tasks 3, 4, 5, 7 and 8 remove theirs). No task touches `.github/workflows/**`, `Cargo.toml` at the root, `.claude/**` or the hooks, nor `crates/lil-cli/src/dev/**`, with one exception: Task 25 may change the desktop tests' host set there, only if the Sandbox can't run its drag test and only after the owner says yes.
- **Tests.**
  - Rust: `cargo nextest run -p <crate> --retries 0 -E '<filter>'`; never `--workspace`. Never set `TZ` for a test run.
  - QML: `pwsh -NoProfile -File tools/dev-shell.ps1 ctest --preset qml -R tst_<name>`, offscreen, with `FakeCore.qml`; each panel task adds `A11yWalk.report() == []` and a grab (`ctest --preset grabs -R grab_<panel>`). The reviewer looks at every grab.
  - The flake guard: every new test runs 10 times with no retry before its task's commit.
  - The real app (`lil-image.exe`) is started on this PC only inside a hands-off stretch (`tools/sandbox/hands-off.ps1`): it clears every `QT_*` variable and always shows a real window. No task step starts it otherwise. The desktop group (`desktop_*` tests marked `#[ignore = "desktop"]`) runs in the Windows Sandbox runner, `cargo run -q -p lil-cli -- dev desktop-tests` (about 8 minutes a run, P4a-R31).
  - A run expected to take more than about 5 minutes is announced with its command and expected time before it starts.
- **Bridge code.** Logic lives in Qt-free modules of `crates/lil-qt/src/` with plain Rust tests; `src/qt/` holds only the cxx-qt wrappers. A new bridge file is added to `crates/lil-qt/build.rs`; after Task 9, a new QML, JS or test file needs no build-list change (P4c-R33). No feature but `qt` gates bridge code.
- **Panels.** A panel is an entry appended to `shell/Panels.js` (never reordered or renamed), takes `required property var core` and `required property string title`, gates writes on `core.connection === "ready"` (`requiresCore`), shows loading, empty, error and stale states in words, and reloads on `snapshot` and `resync_required`. A control inside a popup sets `core` itself. No panel hides an action because of a project's `modules` (P4c-R37).
- **Events.** A panel subscribes once per topic, through its bridge model or `CoreCall.subscribe` with an owner. No delegate subscribes to a topic. A panel that isn't shown holds no `asset:` subscription.
- **Stalls.** No GUI-thread stall over 16 ms at p99 (`gui_stall_p99_ms`) while the grid scrolls; JSON parsing of pages and events happens in Rust, once per model and never in a delegate; Task 0's S0.1 times the parse of a 200-row page, and a model moves it off the GUI thread only if that is over 4 ms.
- **Copy and terms** (QA-089, APP-163, APP-164): a candidate is a **take**, grouped by **round**; "version" only for a sealed result; "note pin", never "pin" alone, for a region note's marker; "pinned" stays the word for a kept run; "Inbox"; "confirmation", never "approval". Sentence case.
- **Accessibility** (APP-156): every new control sets `Accessible.role` and a name, takes keyboard focus and works from the keyboard. A grid is one tab stop with arrow-key movement; tiles have a row role and a name that reads the asset's name, status and version. Everything the mouse does to a note pin can be done from the Notes list.
- **Untrusted text.** Names, tags, note text, prompts and every other workspace or inbox string are shown through `Core.shownText` (or as `Text.PlainText`), never as rich text.
- **Spec values used verbatim:** thumbnail tiers **96, 160, 256, 384, 512** px × scale (APP-038); at most **500** notes an asset and **2,000** characters a note (CORE-180); Survey holds up to **9** takes (APP-142); rating **0–5**; labels red, yellow, green, blue, purple, with keys **6–9** for the first four (APP-143); `assets.query` pages of **200**, at most 1,000; APP-138's **< 200 ms**; trash purge **30 days**; the status log's newest **50** entries.

## Review Focus

Inputs and conditions the spec implies and that are most likely to bite. Each has its test in the task named.

1. **A core restart or an index rebuild while the browser is open** (Task 12): the model gets `resync_required`, reloads, keeps the selection by `ref`, and never shows two rows for one asset.
2. **Typing in the search field, a tag field or a note** (Tasks 10, 16, 24): no culling key, panel key or note key fires; `Space` in a text field types a space.
3. **A hostile name, tag or note** (Tasks 14, 18, 24): rich-text markup, a 2,000-character line and right-to-left override characters show as plain text and don't break the tile or the list.
4. **An asset trashed, moved or replaced under the selection** (Tasks 12, 13, 18, 21): the Inspector and Review say the asset is gone and offer nothing that would write to it.
5. **A picture the service won't render** (Tasks 11, 22): an `icon` answer (a kind with no renderer, a truncated JPEG, a file over the size limits) shows the kind's icon in the tile and in Loupe; a `pending` answer that never completes times out to the icon.

## Tasks

Parts A and B run side by side from the start; within Part C, each task names what it needs. A task starts when the tasks it depends on are on `main`. Where two tasks would change the same lines of a file, the later one depends on the earlier.

Command forms used in the Steps (each CMake or CTest command runs through `pwsh -NoProfile -File tools/dev-shell.ps1`, shortened below to `dev-shell`):
- **Build:** `dev-shell cmake --build --preset dev`: 1–3 minutes after the first build, about 25 minutes from a clean tree (announce that one).
- **Rust flake guard:** `pwsh -NoProfile -Command 'foreach ($i in 1..10) { cargo nextest run -p <crate> --retries 0 -E "<filter>"; if ($LASTEXITCODE) { exit 1 } }'`.
- **QML flake guard:** `dev-shell ctest --preset qml -R "<tests>" --repeat until-fail:10`.
- **Lint:** `cargo clippy -p <crate> --all-targets -- -D warnings` and `cargo fmt -p <crate> --check` for each crate touched.
- **Spec tests:** `cargo nextest run -p lil-spec-tests --profile spec --ignore-default-filter --retries 0 -E '<filter>'`.
- **Report:** `cargo run -q -p lil-cli -- dev spec-report` (1082 rules, 0 dangling); after each commit, `cargo run -q -p lil-cli -- dev privacy-scan --tree HEAD`.
- **A named run must run:** the `bench` and `grabs` presets pass when no test matches, so after a `-R` run check that CTest's summary counts the tests named.

### Task 0: Spike — the grid and the first page

**Depends on:** nothing. **Part B.** No shipped code; the prototype lives under `spikes/` and its results in `docs/spikes/13-browse-panels.md`.

**Files:**
- Create:
  - `spikes/browse-panels/` (`CMakeLists.txt`, `main.cpp`, `qml/GridSpike.qml`, `rust/` with the list model, `run-spike.ps1`; outside the `dev` preset, as `spikes/app-shell/`)
  - `docs/spikes/13-browse-panels.md` (from `docs/spikes/TEMPLATE.md`)
- Modify: `docs/spikes/README.md` (row 13)

**Scope.** Measure before building: a `GridView` of 10,000 rows fed by a Rust list model, tiles drawn as in OD-16, thumbnails as `file:` URLs of 256 px PNGs, on the offscreen platform.
- S0.1 First page: P4c-R23's measure, p95 of 20 runs, with canned pages (the core's own share is P4b-R23's, already measured). It also times the parse of one 200-row page in Rust.
- S0.2 Scroll: GUI-thread stalls at p99 while flicking through 10,000 rows at tile sizes 96 and 256; with `reuseItems` on and off; with `cacheBuffer` 0 and one screen.
- S0.3 Thumbnails: `Image { asynchronous: true; sourceSize }` on `file:` URLs, 200 on screen: time to all shown; memory after scrolling the whole list; whether the offscreen platform needs a backend setting for images.
- S0.4 Keys: a key handler on a panel root inside a KDDW dock receives `P`, `Space` and `1` only when no text field in the panel has focus; record what a focused `LButton` does with `Space`.
- S0.5 Drag: `QDrag::exec` from QML through the shim while the stall watchdog runs; record whether the watchdog must be paused.

**Produces:** `docs/spikes/13-browse-panels.md` with the numbers, the chosen `GridView` settings, and a yes or no on each of S0.3–S0.5. Tasks 10, 11, 14 and 25 use the settings and the answers; Task 14 pins P4c-R23's number. **Stop** and tell the owner if S0.1's p95 is above 70 ms, or S0.2's p99 is above 16 ms with every setting tried.

**Steps**
- [ ] **Step 1: Write §1–4 of `docs/spikes/13-browse-panels.md`** (question, setup, method, pass criteria) with S0.1–S0.5 and the stop lines above copied verbatim, and commit before running anything: `spike 13: the browse-panels questions, setup and pass bars`.
- [ ] **Step 2: Build the prototype** under `spikes/browse-panels/` from `. spikes/toolchain/env.ps1`: 10,000 canned `AssetSummary` rows, generated 256 px PNGs in a temporary folder, tiles as OD-16 chose. Run S0.1 and S0.2 offscreen (`QT_QPA_PLATFORM=offscreen:configfile=apps/lil-ui-kit/tests/offscreen-screen.json`) with `run-spike.ps1`; about 10 minutes for both, so announce it. Raw JSON goes to `spikes/browse-panels/results/` and is not committed (`spikes/README.md` rule 3).
- [ ] **Step 3: Run S0.3 and S0.4 offscreen.** S0.5 needs a real window: it runs only under the hands-off pop-up (`tools/sandbox/hands-off.ps1`, at least 10 s of warning, then a countdown), announced first, with the prototype's own window, never `lil-image.exe`.
- [ ] **Step 4: Write §5–8 and the README row**: n, p50, p95, p99 and max per series; the chosen `reuseItems` and `cacheBuffer`; yes or no for S0.3–S0.5. If a stop line is crossed, stop and tell the owner. Commit `spike 13: browse-panels results (first page, scroll, thumbnails, keys, drag)`, then the privacy scan.

### Task 1: Spec — Appendix J

**Depends on:** nothing. Docs only: the spec, `docs/GLOSSARY.md`, the roadmap.

**Files:**
- Modify:
  - `docs/superpowers/specs/2026-10-12-lilith-design.md` (Appendix J after Appendix H's last bullet; §0.5's map line, which ends "· Appendix H Browse and review core (plan 4b clarification)"; `(plan 4c clarification: Appendix J)` at each rule that gains a detail)
  - `docs/GLOSSARY.md`
  - `docs/superpowers/plans/2026-10-12-roadmap.md` (row 4c and row 5)

**Scope.** Write **Appendix J, "Browse and review panels (plan 4c clarification)"**, from "Names that are contracts" and the rulings that fix something a user or a caller can see (P4c-R3 to P4c-R10, P4c-R13 to P4c-R15, P4c-R17, P4c-R19, P4c-R21 to P4c-R25, P4c-R27 to P4c-R32, P4c-R34 to P4c-R38 and P4c-R40), each under the rule it clarifies, in Appendix H's style (one bullet per topic, and `(plan 4c clarification: Appendix J)` at each rule that gains a detail). The new fail point is listed in Appendix J, under CORE-155 (P4c-R1); Appendix H isn't touched before Task 29. Add the glossary terms this plan introduces (at least "Round" and "Browser source"; check each against the glossary's Avoid columns). Record P4c-R20, P4c-R26 and P4c-R36 on roadmap rows 4c, 5 and 6a. Appendix J says that `layout.json` version 2 supersedes Appendix G's `{"layout": 1}` shape, and that it extends Appendix E's lists of event kinds (`created` and `notes_changed` on `asset:`; `asset_changed` on `workspace`). The rule count stays 1082; `lil dev spec-report` reports 0 dangling and 0 private ruling citations.

**Produces:** Appendix J, which every later task cites and Task 2's author reads.

**Steps**
- [ ] **Step 1: Re-check the number registry** on `main`: `EXPECTED_RULE_COUNT` (`crates/lil-cli/src/dev/spec_report.rs`), `codes::ALL` and the `TABLE.len()` count test (`crates/lil-protocol/src/codes.rs`), `INDEX_SCHEMA_VERSION` (`crates/lil-core/src/index/mod.rs`), `PROTOCOL` and `CAPABILITIES.len()` (`crates/lil-protocol/src/session.rs`), the fail-point count test (`crates/lil-testkit/src/failpoints.rs`), `LAYOUT_VERSION` (`crates/lil-qt/src/layout_file.rs`), the entries of `shell/Panels.js`, and the `[budgets]` rows of `test-params.toml`. Expected: 1082, 74, 4, 1.4 and 10, 30, 1, 8, 9. If any moved, stop and tell the controller.
- [ ] **Step 2: Write `## Appendix J. Browse and review panels (plan 4c clarification)`** after Appendix H: a lead-in like Appendix H's ("…It adds no rule IDs…"), then one bullet per topic of "Names that are contracts", in order, with the rulings they rest on in plain words (no ruling ids). No line may start with `- **` followed by a rule id. The §0.5 map gains "· Appendix J Browse and review panels (plan 4c clarification)".
- [ ] **Step 3: Mark the rules.** Append `(plan 4c clarification: Appendix J)` to CORE-032, CORE-155, CORE-177, CORE-180, ARCH-032, ARCH-043, ARCH-044, ARCH-060, APP-010, APP-019, APP-038, APP-068, APP-070, APP-078, APP-112, APP-114, APP-138, APP-143, APP-145, APP-157, APP-161, APP-163 and APP-165, each where the detail applies, and to Appendix G's `layout.json` sentence.
- [ ] **Step 4: Glossary and roadmap.** Add the "Round" row and a "Browser source" row (a place the Asset browser lists assets from: a project, a collection, a saved search, every project or the Inbox; the panel's heading reads "Sources"). "Source" alone stays free for a run's `source/` folder, the trust record's `sources` and an Inbox entry's `source`. Record P4c-R20, P4c-R26 and P4c-R36 on roadmap rows 4c, 5 and 6a.
- [ ] **Step 5: Check.** Run the report command (expected: 1082 rules, 0 dangling, 0 private ruling citations) and `git diff --check` (expected: clean).
- [ ] **Step 6: Commit** `spec: Appendix J (browse and review panels)`, then the privacy scan.

### Task 2: Spec tests for the core changes, expected to fail (QA-017, QA-018)

**Depends on:** Task 1. **Part A.** Written by a test author who reads only the spec (Appendices D, H and J), Global Constraints and the Interfaces blocks of Tasks 3, 4, 5, 7 and 8 (P4c-R39).

**Files:**
- Create:
  - `crates/lil-spec-tests/tests/versions_4c.rs`
  - `crates/lil-spec-tests/tests/collections_4c.rs`
  - `crates/lil-spec-tests/tests/notes_4c.rs`
  - `crates/lil-spec-tests/tests/events_4c.rs`
- Modify: `crates/lil-spec-tests/expected-fail.toml` (protected: one entry per test, grouped under the task that removes it, each with its rules)

**Scope.** Scenario tests through tool calls, `TestApp` `app/*` calls, events and file formats only (QA-018), each citing its rules on its first line (`// spec: …`). Every test compiles against today's surfaces: none names a Rust item a later task adds, and a tool that doesn't exist yet is called by its name. They are merged as expected-to-fail.

**Interfaces.** Produces the expected-fail list that Tasks 3, 4, 5, 7 and 8 shrink.

**Tests.** By file, with the task that turns each green:
- `versions_4c.rs` (Task 4): `restore_leaves_other_open_runs_open` (CORE-177: with one sealed version and an open run, `asset.restore_version` leaves the run `open` and not `pinned`; `asset.signoff` of it then seals the version after the restored one).
- `collections_4c.rs` (Task 5): `a_replaced_list_goes_to_the_trash_first` (CORE-155: a `collection.save` with new `refs` returns `replaced_entry_id`, and `trash.list` shows the old list with reason `collection.save`); `restoring_it_swaps_the_lists` (`trash.restore` puts the old list back under the same `id` and the list it pushed out is in the trash; a second restore swaps again); `add_remove_and_rename_make_no_trash_entry`; `the_quick_collection_swaps_too`; `a_replaced_rule_goes_to_the_trash`.
- `notes_4c.rs` (Tasks 7 and 8): `add_update_remove_round_trip` (CORE-180: the three tools' results; `asset.get` lists the note with `counted`); `the_limits` (the 2,001st character and a region outside 0 to 1 are `params.invalid`; an unknown id is `note.unknown`); `an_agent_resolves_any_note_but_edits_only_its_own` (`caller.not_allowed`; an agent's note is tagged `untrusted` and yours isn't); `notes_changed_reaches_both_topics`; `signoff_moves_the_chosen_files_notes_to_the_version`; `the_snapshot_holds_no_notes`; `a_removed_notes_id_never_returns`; then, for Task 8: `the_notes_filter_and_facet` (`assets.query {notes}` with `open`, `any` and `none`; `facets.notes`) and `open_notes_is_on_the_summary`.
- `events_4c.rs` (Task 3): `every_asset_event_is_followed_by_asset_changed` (P4c-R38's shape on `workspace`, for an import, a mark, a status change and a sign-off, in order); `a_new_asset_is_announced_as_created`.

**Steps**
- [ ] **Step 1: Write the tests** as listed, with one `expected-fail.toml` entry each (`name`, `rule`, `file`), under a comment naming the task that removes it.
- [ ] **Step 2: Run them.** `cargo run -q -p lil-cli -- dev spec-tests` (it starts real cores; it may take more than 5 minutes, so announce it). Expected: exit 0, every new test listed as expected-fail.
- [ ] **Step 3: Gate**: lint for `lil-spec-tests`; the whole `cargo run -q -p lil-cli -- dev spec-tests` a second time (the same expected-fail list both times; a raw nextest run of the new tests fails by design, so there is no flake guard here); the report command.
- [ ] **Step 4: Commit** `spec tests: plan 4c restore, replaced lists, region notes and asset_changed (expected to fail)`, then the privacy scan.

### Task 3: Core — every asset change is announced on `workspace` (P4c-R38)

**Depends on:** Tasks 1 and 2. **Part A.** Adversarial review.

**Files:**
- Modify:
  - `crates/lil-core/src/events.rs` (`publish` follows an event on an `asset:` topic with `asset_changed` on `workspace`; the module doc describes the two kinds)
  - `crates/lil-core/src/tools/asset_tools.rs` and `crates/lil-core/src/pipeline/record.rs` (`{kind: "created"}` on the asset's topic at an asset's first manifest write. There are two paths. A copy-mode `asset.import`, which `inbox.keep` goes through, creates the manifest inside the Record stage's edit closure: the closure sets a flag that `record.rs` reads after the commit, since the closure can run again on a retry. A link-mode `asset.import` creates it in its own `edit_manifest`)
  - `crates/lil-core/src/tools/project_tools.rs` (`project.set_status` publishes `{kind: "status", status}` on the topic of each asset whose status it changed)
  - `crates/lil-spec-tests/expected-fail.toml` (protected: this task's entries go)
- Test:
  - `crates/lil-core/src/events.rs` (unit tests)
  - `crates/lil-core/tests/assets.rs`
  - `crates/lil-core/tests/projects.rs`
  - `crates/lil-core/tests/events.rs` and `crates/lil-core/tests/record.rs` (`asset_and_project_topics_carry_kinds_and_snapshots` and `record_runs_after_meter_and_applies_the_plan_in_write_order` assert the asset topic's exact kinds for a new asset; `created` now comes first)

**Scope.** In the one function every event goes through (`publish` in `crates/lil-core/src/events.rs`): after an event on a topic `asset:lil://<ws>/<project>/<asset_id>`, publish `{kind: "asset_changed", project, asset_id, change}` on `workspace`, with `change` the first event's `kind`, so every kind is covered, the ones a later plan adds too. `publish` holds the bus's one mutex for its whole body, so the mirror is queued under the same lock (factor the body into a function that takes the locked state and call it twice; a nested `publish` would deadlock), and a client that follows both topics gets the two back to back. A snapshot or a `resync_required` isn't mirrored, and neither is an event with no string `kind` (`test.publish` can put any data on a topic). An asset's first manifest write publishes `{kind: "created"}` on its topic, which the mirror announces like any other. `project.set_status` re-checks staleness, and so can change asset statuses, when it sets any status but `archived`, and announces only the project's own status today; it now publishes `{kind: "status", status}` on each changed asset's topic, as the sign-off hand-off does in `record.rs`.

**Interfaces.** Produces `workspace {kind: "asset_changed", project, asset_id, change}` and `created`, which Task 12's model follows (P4c-R15).

**Tests.** The mirror for each kind the core publishes today; order (the asset's event first); nothing for other topics; `created` once per asset, on a copy import, a link import and an Inbox keep; `project.set_status` announcing each asset it changed; a thousand asset events not overflowing a subscriber that drains; Task 2's `events_4c.rs` tests pass and their entries go.

**Steps**
- [ ] **Step 1: Write the failing tests.** In `events.rs`: `an_asset_event_is_followed_by_asset_changed_on_workspace` (the `project`, `asset_id` and `change` of the shape above; one client subscribed to both topics receives the asset's event first, then the mirror; `seq` is per topic and says nothing here); `an_event_without_a_kind_is_not_mirrored`; `a_thousand_asset_events_do_not_overflow_a_draining_subscriber`; `other_topics_are_not_mirrored` (`jobs`, `project:<p>`, `workspace` itself, `thumbs`); `a_topic_that_is_not_an_asset_ref_is_left_alone`. In `assets.rs`: `import_announces_created_once` (a second import into the same asset publishes none); `a_link_import_announces_created`; `an_inbox_keep_announces_created`; `mark_status_and_signoff_reach_workspace` (`change` is `mark`, `status`, `version_sealed`). In `projects.rs`: `set_status_announces_each_asset_whose_status_it_changed`.
- [ ] **Step 2: Run them.** `cargo nextest run -p lil-core --retries 0 -E '(binary(/^lil_core$/) & test(/^events::/)) | (binary(/^assets$/) & test(/created|reach_workspace/)) | (binary(/^projects$/) & test(/set_status_announces/))'`. Expected: FAIL.
- [ ] **Step 3: Implement** the mirror in `publish`, the two `created` paths and `project.set_status`'s per-asset events; describe both kinds in the module doc of `events.rs`.
- [ ] **Step 4: Run them** after removing this task's `expected-fail.toml` entries, then `cargo nextest run -p lil-spec-tests --profile spec --ignore-default-filter --retries 0 -E 'binary(/^events_4c$/)'` and the whole `cargo run -q -p lil-cli -- dev spec-tests` once (may exceed 5 minutes; announce). Expected: PASS. Then the event tests that count what a tool publishes: `cargo nextest run -p lil-core --retries 0 -E 'binary(/^(assets|inbox|trash|collections|events|record|projects)$/)'` (about 6 minutes; announce); the two tests named in Files gain `created`, and no existing test asserts an exact list of `workspace` events.
- [ ] **Step 5: Gate** (about 6 minutes; announce): the Rust flake guard on the Step 2 filter; lint for `lil-core`; the report command.
- [ ] **Step 6: Commit** `core: asset_changed on the workspace topic, and created (P4c-R38)`, then the privacy scan.

### Task 4: Core — a restore leaves open runs open (CORE-177)

**Depends on:** Tasks 1, 2 and 3 (Task 3 also changes `asset_tools.rs`). **Part A.**

**Files:**
- Modify:
  - `crates/lil-core/src/pipeline/signoff.rs` (`OtherRuns`; `SignoffRecord` gains `other_runs`; the rejection loop in `plan_signoff_with`; the module doc's sentence on other open runs)
  - `crates/lil-core/src/tools/asset_tools.rs` (`restore_version`'s two `SignoffRecord` literals, the leftover path's and the dry run's, whose record the final sign-off passes on; the module doc's sentence "As with any sign-off without `keep_runs`, the other open runs for the new version are rejected.")
- Test:
  - `crates/lil-core/src/pipeline/signoff.rs` (unit tests)
  - `crates/lil-core/tests/assets.rs` (`restore_holds_the_version_lock` and new tests)
  - `crates/lil-spec-tests/expected-fail.toml` (protected: this task's entries go)

**Scope.** `OtherRuns::{Reject, Leave}` on the sign-off plan (P4c-R12); `asset.restore_version` sets `Leave` in its two `SignoffRecord` literals (the leftover path and the dry run, whose record the final sign-off passes on), so the dry run and the real run agree. A plain `asset.signoff` is unchanged. Correct the two module-doc sentences that describe the old behaviour.

**Interfaces.** Consumes `plan_signoff_with` and `SignoffCall` (`crates/lil-core/src/pipeline/signoff.rs`, `crates/lil-core/src/tools/asset_tools.rs`). Produces: no wire change; `asset.restore_version`'s result is as before.

**Tests.** `restore_holds_the_version_lock` (`crates/lil-core/tests/assets.rs`) starts a sign-off of the waiting run that blocks on the version lock; it used to fail once the restore had rejected the run. It now asserts that the waiting sign-off succeeds as the version after the restored one, that the run ends `selected`, and that both seals ran under the lock. New: a restore with two other open runs, one targeting an older version, leaves both open, unpinned and unchanged in the manifest; a plain sign-off still rejects, and still pins `keep_runs`. Task 2's `versions_4c.rs` tests pass and their `expected-fail.toml` entries go.

**Steps**
- [ ] **Step 1: Write the failing tests.** Unit tests in `signoff.rs`: `leave_keeps_other_open_runs_as_they_are` (with `OtherRuns::Leave`, the other open run's manifest entry is byte-for-byte unchanged: no `rejected`, no `rejected_at_version`, no `pinned`); `reject_is_the_default` (`SignoffRecord::default().other_runs == OtherRuns::Reject`, and the existing `signoff_selects_rejects_and_keeps` still passes). In `assets.rs`: change `restore_holds_the_version_lock`'s ending: the waiting `asset.signoff` now succeeds as the version after the restored one (restore to 1.2.0, the run seals 1.3.0), the run is `selected`, and `at_seal` is `[true, true]`. New `restore_leaves_two_open_runs_open` (one run's `target_version` older than the restored version: both stay open, with no `pinned` and their entries unchanged; the older one later signs off as the next version) and `a_plain_signoff_still_rejects_and_pins_keep_runs`.
- [ ] **Step 2: Run them.** `cargo nextest run -p lil-core --retries 0 -E 'binary(/^assets$/) & test(/restore|plain_signoff/)'` and `cargo nextest run -p lil-core --retries 0 -E 'binary(/^lil_core$/) & test(/^pipeline::signoff::/)'`. Expected: FAIL (`OtherRuns` doesn't exist; the restore still rejects).
- [ ] **Step 3: Implement.** In `signoff.rs`: `#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)] pub enum OtherRuns { #[default] Reject, Leave }` and `pub other_runs: OtherRuns` on `SignoffRecord`; the rejection loop skips every other run when it is `Leave` (`keep_runs` still pins). Existing `SignoffRecord { .. }` literals take `..Default::default()`. In `asset_tools.rs`, `restore_version`'s two `SignoffRecord` literals set `other_runs: OtherRuns::Leave`. Correct both module-doc sentences.
- [ ] **Step 4: Run them, and the spec tests.** Remove this task's entries from `expected-fail.toml`. The Step 2 commands, then `cargo nextest run -p lil-spec-tests --profile spec --ignore-default-filter --retries 0 -E 'binary(/^(versions_4b|versions_4c)$/)'`. Expected: PASS. Then the whole `cargo run -q -p lil-cli -- dev spec-tests` once (it starts real cores; it may take more than 5 minutes, so announce it). Expected: exit 0.
- [ ] **Step 5: Gate** (about 5 minutes): the Rust flake guard on both Step 2 filters (`-p lil-core`) and on the spec filter (`-p lil-spec-tests --profile spec --ignore-default-filter`); lint for `lil-core` and `lil-spec-tests`; the report command.
- [ ] **Step 6: Commit** `core: a restore leaves the other open runs open (CORE-177)`, then the privacy scan.

### Task 5: Core — a replaced list goes to the trash and swaps back (CORE-155)

**Depends on:** Tasks 1 and 2. **Part A.** Adversarial review.

**Files:**
- Modify:
  - `crates/lil-core/src/pipeline/collections.rs` (`SAVE_REASON`, `AFTER_REPLACE_PAYLOAD`, `save`, `restore`)
  - `crates/lil-core/src/tools/collection_tools.rs` (the result's and the event's `replaced_entry_id`)
  - `crates/lil-core/src/tools/trash_tools.rs` (the routing beside `collections::DELETE_REASON`, `restore_collection`, the refusal of `to`, the module doc)
  - `crates/lil-testkit/src/failpoints.rs` (`NAMES`; the count test `(30, 5)` → `(31, 5)`)
  - `crates/lil-core/src/store/failpoints.rs` (`NAMES`, kept equal to the kit's by its parity test)
- Test:
  - `crates/lil-core/tests/collections.rs`
  - `crates/lil-core/tests/trash.rs`
  - `crates/lil-spec-tests/expected-fail.toml` (protected: this task's entries go)

**Scope.** In `crates/lil-core/src/pipeline/collections.rs`: `SAVE_REASON = "collection.save"`; on the replace branch, when `refs` or `rule` differs from the stored entry, put the old entry's one-entry payload in the trash first (as `delete` does), then the fail point, then the YAML edit; drop the trash entry if the edit fails. `add`, `remove`, a name-only change and a no-op make no trash entry. In `restore`, an entry with `SAVE_REASON` swaps: the live entry with that `id` goes to the trash (reason `collection.save`) and the payload takes its place under the same `id`; a `name` another entry uses is still `trash.restore_conflict`; if no entry has the `id` any more, the payload is appended as a deleted collection is. The quick collection swaps like any other. `trash.restore` routes the new reason and refuses `to` for it. The result and the event carry `replaced_entry_id` (P4c-R13).

**Interfaces.** Produces `collection.save` → `{collection, replaced_entry_id?, warnings?}`; `workspace {kind: "collection", id, previous?, replaced_entry_id?}`; `trash.restore {entry_id}` of such an entry → `{path, warnings?}` and the same event with the new `replaced_entry_id`. Fail point `collections.after_replace_payload` (`lil-testkit`'s `NAMES` 30 → 31, and the core's mirror list).

**Tests.** Replace `refs`, restore, restore again: the three states round-trip exactly; replace a `rule`; the quick collection; a name clash on restore; a crash at the fail point leaves the old list live with a trash copy, and a retry doesn't make a second trash entry; `add` and `remove` leave the trash empty. Task 2's `collections_4c.rs` tests pass and their `expected-fail.toml` entries go.

**Steps**
- [ ] **Step 1: Write the failing tests** in `crates/lil-core/tests/collections.rs`: `replacing_refs_trashes_the_old_list_and_restore_swaps_it_back` (save A, replace with B: result and event carry `replaced_entry_id`, trash holds A with reason `collection.save`; restore: B is in the trash, A is live under the same `id`, the event names the new entry; restore again: B is live; `registry/collections.yaml` equals each earlier state byte for byte); `replacing_a_rule_trashes_the_old_rule`; `the_quick_collection_swaps_like_any_other`; `a_name_taken_meanwhile_is_still_a_restore_conflict`; `a_crash_after_the_replace_payload_leaves_the_old_list_live` (fail point `collections.after_replace_payload`: old list live, one trash entry; the retry makes no second one); `add_remove_rename_and_noop_make_no_trash_entry`; `restore_without_a_live_entry_appends_it`. In `trash.rs`: `to_is_refused_for_a_replaced_list` (`params.invalid`).
- [ ] **Step 2: Run them.** `cargo nextest run -p lil-core --retries 0 -E 'binary(/^(collections|trash)$/)'`. Expected: FAIL.
- [ ] **Step 3: Implement** as the Scope says: `pub const SAVE_REASON: &str = "collection.save"`, `pub const AFTER_REPLACE_PAYLOAD: &str = "collections.after_replace_payload"`; `save` returns the trash entry's id with the saved entry; the fail point is appended to both `NAMES` lists, and the kit's count test reads `(31, 5)`.
- [ ] **Step 4: Run them** after removing this task's `expected-fail.toml` entries, then the kit's and the core's fail-point tests (`cargo nextest run -p lil-testkit --retries 0 -E 'test(/failpoints/)'`, `cargo nextest run -p lil-core --retries 0 -E 'binary(/^lil_core$/) & test(/^store::failpoints::/)'`) and `cargo nextest run -p lil-spec-tests --profile spec --ignore-default-filter --retries 0 -E 'binary(/^(collections_4b|collections_4c|trash_4b)$/)'`. Expected: PASS. Then the whole `cargo run -q -p lil-cli -- dev spec-tests` once (may exceed 5 minutes; announce).
- [ ] **Step 5: Gate** (about 5 minutes): Rust flake guards on the Step 2 filter and the spec filter; lint for `lil-core`, `lil-testkit` and `lil-spec-tests`; the report command.
- [ ] **Step 6: Commit** `core: a replaced list goes to the trash and swaps back (CORE-155)`, then the privacy scan.

### Task 6: Core — `left_out` entries are tagged untrusted (ARCH-060)

**Depends on:** Tasks 1 and 4 (Task 4 also changes `asset_tools.rs`). **Part A.** Changes one protected spec test (owner approval at merge).

**Files:**
- Modify:
  - `crates/lil-core/src/tools/asset_tools.rs` (`LeftOut`, where it is built, and the all-left-out error's `data`)
  - `crates/lil-spec-tests/tests/workspace_4b.rs` (protected: the one expected value in `agents_cannot_write_instruction_files`)
- Test:
  - `crates/lil-core/tests/assets.rs` (new tests; the two existing exact `left_out` assertions gain `untrusted: true`)
  - `crates/lil-core/tests/inbox.rs`

**Scope.** `LeftOut` gains `untrusted: bool`, always `true`, in `asset.import`'s result and in the all-left-out error's `data`. The protected test `agents_cannot_write_instruction_files` (`crates/lil-spec-tests/tests/workspace_4b.rs`) changes its one expected value to `[{"name": "CLAUDE.md", "reason": "instruction_surface", "untrusted": true}]`, by the QA-019 procedure; nothing else in that file changes. The PR's summary names the protected file and the one value.

**Tests.** The changed spec test; a core test for the error's `data`; `inbox.keep`'s result is unchanged (it passes no `left_out`).

**Steps**
- [ ] **Step 1: Write the failing tests.** In `assets.rs`: `left_out_entries_are_tagged_untrusted` (result `left_out[0].untrusted == true`) and `the_all_left_out_error_tags_its_entries` (the error's `data.left_out[0]` has `untrusted: true`). In `inbox.rs`: `inbox_keep_result_has_no_left_out`. Change the one expected value in `workspace_4b.rs` as the Scope says, nothing else.
- [ ] **Step 2: Run them.** `cargo nextest run -p lil-core --retries 0 -E 'binary(/^(assets|inbox)$/) & test(/left_out/)'` and `cargo nextest run -p lil-spec-tests --profile spec --ignore-default-filter --retries 0 -E 'binary(/^workspace_4b$/) & test(/^agents_cannot_write_instruction_files$/)'`. Expected: FAIL.
- [ ] **Step 3: Implement**: `pub untrusted: bool` on `LeftOut`, set `true` where it is built, serialised in both places.
- [ ] **Step 4: Run them.** Expected: PASS. Then `cargo run -q -p lil-cli -- dev spec-tests` once (may exceed 5 minutes; announce).
- [ ] **Step 5: Gate** (about 3 minutes): Rust flake guards on both Step 2 filters; lint for `lil-core` and `lil-spec-tests`; the report command.
- [ ] **Step 6: Commit** `core: tag left_out entries untrusted (ARCH-060)`, then the privacy scan. The PR body names `crates/lil-spec-tests/tests/workspace_4b.rs` and the one value.

### Task 7: Core — region notes: manifest, tools, sign-off (CORE-180)

**Depends on:** Tasks 2, 4 and 6 (Tasks 4 and 6 also change `asset_tools.rs` and `signoff.rs`). **Part A.** Adversarial review.

**Files:**
- Create:
  - `crates/lil-schema/src/notes.rs`
  - `crates/lil-core/src/tools/note_tools.rs`
  - `crates/lil-core/tests/notes.rs`
- Modify:
  - `crates/lil-schema/src/lib.rs` (`pub mod notes;`)
  - `crates/lil-core/src/tools/mod.rs` (`pub mod note_tools;`, `pub use note_tools::register_note_tools;`, the call beside `register_asset_tools`)
  - `crates/lil-core/src/pipeline/signoff.rs` (`plan_signoff_with` moves the chosen files' notes)
  - `crates/lil-core/src/tools/asset_tools.rs` (the `SealRequest`'s `snapshot` without `notes`)
  - `crates/lil-core/src/store/trash.rs` (`trash_rejected_runs`'s manifest edit drops the run's notes)
  - `crates/lil-core/src/pipeline/detail.rs` (`asset.get`'s `notes`)
  - `crates/lil-core/src/tools/topics.rs` (the `asset:` snapshot)
  - `crates/lil-protocol/src/codes.rs` (two constants, two `ALL` entries, the test table and its count 74 → 76)
  - `crates/lil-core/src/tools/tests.rs` (a pin test for the three tools)
  - `crates/lil-spec-tests/expected-fail.toml` (protected: this task's entries go)
  - `docs/reference/workspace-format.md` ("Region notes" after "Trust"; sign-off step 4's "a copy of the manifest" gains "without `notes`")

**Scope.**
- `crates/lil-schema/src/notes.rs`: the `Note` view over the manifest map; pure functions `add_note`, `update_note`, `remove_note`, `counted` (P4c-R6's rule), `open_count`, `move_notes_to_version(run_id, files, version)`, `drop_run_notes(run_id)`. The 500 limit counts counted notes only (OD-20). Ids are minted by the core from the manifest's `notes_seq` counter (P4c-R40).
- `crates/lil-core/src/tools/note_tools.rs`: `note.add`, `note.update`, `note.remove`, under the asset's version lock, through `Store::edit_manifest` (so the index hears through its change sink), then `notes_changed` on both topics (P4c-R7). No jobs-log line, no `progress.md` entry, no status change, no pick-log line. Ownership by P4c-R3; `in_version` by P4c-R4.
- Sign-off moves the chosen files' notes (`move_notes_to_version`) in the same manifest edit as the seal; the seal's `manifest.snapshot.json` is written without `notes` and `notes_seq` (P4c-R10); the purge of a rejected run's files calls `drop_run_notes` in its manifest edit. The sign-off publishes `notes_changed` when it moves or drops a note or changes `open_notes`; the purge publishes nothing (P4c-R7).
- `asset.get` returns `notes` with `counted` and the untrusted tag; the `asset:` snapshot carries them too.
- Error codes `note.unknown` and `note.limit` in all three places of `crates/lil-protocol/src/codes.rs` (74 → 76), with Appendix D's classes.
- `docs/reference/workspace-format.md`: a "Region notes" paragraph after "Trust", which names `notes_seq`.

**Interfaces.** Produces the note tools, `asset.get.notes`, `notes_changed`, and `lil_schema::notes::{Note, Region, NoteTarget, counted, open_count}` for Task 8.

**Tests.** Each tool's happy path and every error; region bounds; text trimming, and the 2,000 limit by characters, not bytes; the 501st counted note is refused while notes on a rejected run don't count; an agent can't edit or remove another kind's note but can resolve it; you can edit an agent's note; a note by an agent is tagged untrusted in `asset.get` and one by you isn't; sign-off moves the chosen files' notes and leaves the others; the snapshot has no `notes`; the purge drops a run's notes; a concurrent `asset.mark` and `note.add` both land. Task 2's `notes_4c.rs` tests of the tools and sign-off pass and their `expected-fail.toml` entries go.

**Steps**
- [ ] **Step 1: Write the failing `lil-schema` tests** in `notes.rs`: `a_region_outside_0_to_1_is_refused` (`x + w > 1`, a negative `y`, `NaN`); `text_is_trimmed_and_counted_in_characters` (2,000 four-byte characters pass, 2,001 fail, whitespace only fails); `ids_come_from_notes_seq_and_never_return` (add three, remove the last, add one: the new id is the fourth; with `notes_seq` missing or lower than a stored id, the new id is still one past the highest); `the_501st_counted_note_is_refused` (500 counted plus 10 on a rejected run: one more counted note fails, one more on the rejected run's file isn't reachable since its target is no open run); `counted_follows_od_20` (sealed version yes, open run's file yes, rejected run's file no, a selected run's unchosen file no); `move_notes_to_version_retargets_only_the_chosen_files`; `drop_run_notes_removes_only_that_run`; `resolving_sets_in_version_only_when_approved_is_later` (P4c-R4); `unknown_note_fields_round_trip`.
- [ ] **Step 2: Write the failing core and protocol tests.** In `crates/lil-core/tests/notes.rs`: `add_update_remove_answer_as_named` (`{id, open_notes}`, `{note, open_notes}`, `{open_notes}`; `region: null` clears the region); `each_change_publishes_notes_changed_on_both_topics` (`asset:` without `asset_id`, `project:<p>` with it; no `previous`); `the_errors` (`note.unknown` with `data.id`, `note.limit` with `data.limit == 500`, `params.invalid` for a target that is neither a sealed version nor a file of an open run, `asset.unknown`); `an_agent_can_resolve_but_not_edit_or_remove_another_kinds_note` (`caller.not_allowed`); `you_can_edit_an_agents_note`; `asset_get_tags_agent_notes_untrusted_and_says_counted`; `signoff_moves_the_chosen_files_notes` (target becomes `{version}`; the unchosen file's notes stay; one `notes_changed` with `change: "updated"` and no `id`); `the_snapshot_has_no_notes` (`v<version>/manifest.snapshot.json` has no `notes` key while the live manifest has them); `the_purge_drops_a_rejected_runs_notes` (`Store::maintenance` 91 days on; `asset.get` then lists none of them; no event); `a_signoff_that_only_changes_the_count_publishes_notes_changed` (a rejected run's notes stop counting); `note_update_returns_counted_and_the_untrusted_tag`; `a_concurrent_mark_and_note_add_both_land`; `notes_write_no_log_line_and_no_status_change`. In `codes.rs`: `the_two_note_codes_are_in_the_table` (classes from Appendix D) and the count 76. In `tools/tests.rs`: `the_note_tools_are_pinned` (three rows `(name, EffectClass::Write, WORKSPACE_MODULE)` and their input properties).
- [ ] **Step 3: Run them.** `cargo nextest run -p lil-schema --retries 0 -E 'test(/^notes::/)'`, `cargo nextest run -p lil-core --retries 0 -E 'binary(/^notes$/) | (binary(/^lil_core$/) & test(/note_tools/))'`, `cargo nextest run -p lil-protocol --retries 0 -E 'test(/codes::/)'`. Expected: FAIL.
- [ ] **Step 4: Implement.** `lil_schema::notes`: `Note`, `NoteTarget::{Version(Version), File { run_id, file }}`, `Region::{Point { x, y }, Rect { x, y, w, h }}`, `NoteState::{Open, Resolved}`, and `pub fn add_note(m: &mut Manifest, note: NewNote) -> Result<Note, NoteError>` (it mints the id from `notes_seq`), `pub fn update_note(m: &mut Manifest, id: &str, change: NoteChange) -> Result<Note, NoteError>`, `pub fn remove_note(m: &mut Manifest, id: &str) -> Result<Note, NoteError>`, `pub fn counted(m: &Manifest, note: &Note) -> bool`, `pub fn open_count(m: &Manifest) -> usize`, `pub fn move_notes_to_version(m: &mut Manifest, run_id: &str, files: &[String], version: &Version) -> usize`, `pub fn drop_run_notes(m: &mut Manifest, run_id: &str) -> usize`. `note_tools.rs`: `pub fn register_note_tools(reg: &mut Registry, services: &AssetServices)`, module `WORKSPACE_MODULE`. `plan_signoff_with` calls `move_notes_to_version` on the planned manifest, so the seal and the Record stage write the same notes; the `SealRequest` takes a copy of `planned` with `notes` removed. `trash_rejected_runs`' `edit_manifest` closure calls `drop_run_notes`. Then the codes, `asset.get`, the snapshot and the reference text.
- [ ] **Step 5: Run them** after removing this task's `expected-fail.toml` entries, then `cargo nextest run -p lil-core --retries 0 -E 'binary(/^(assets|versions|trash)$/)'` (sign-off, seal and purge unchanged otherwise) and `cargo nextest run -p lil-spec-tests --profile spec --ignore-default-filter --retries 0 -E 'binary(/^(notes_4c|versions_4b|marks_4b)$/)'`. Expected: PASS. Then `cargo run -q -p lil-cli -- dev spec-tests` once (may exceed 5 minutes; announce).
- [ ] **Step 6: Gate** (about 8 minutes; announce): Rust flake guards on the Step 3 filters and `binary(/^notes_4c$/)`; lint for `lil-schema`, `lil-protocol`, `lil-core` and `lil-spec-tests`; the report command.
- [ ] **Step 7: Commit** `core: region notes in the manifest, the note tools and sign-off (CORE-180)`, then the privacy scan.

### Task 8: Core — region notes in the index and `assets.query`

**Depends on:** Tasks 2 and 7. **Part A.**

**Files:**
- Modify:
  - `crates/lil-core/src/index/mod.rs` (`INDEX_SCHEMA_VERSION` 4 → 5 and its doc)
  - `crates/lil-core/src/index/schema.rs` (the two columns in `create`; `open_existing` loses its schema-3 branch and `migrate_3_to_4` goes, so every older file is rebuilt, P4c-R34; a column check for the new columns)
  - `crates/lil-core/src/index/reconcile.rs` (the columns from `lil_schema::notes`)
  - `crates/lil-core/src/index/query.rs` (`AssetQuery.notes`, the cursor's query hash, `facets.notes`)
  - `crates/lil-core/src/pipeline/detail.rs` (`AssetSummary.open_notes`)
  - `crates/lil-core/src/tools/asset_read_tools.rs` (`assets.query`'s `notes` argument and schema; a saved search's `rule` is read through the same `QueryArgs`, so it takes `notes` with no change of its own)
  - `crates/lil-spec-tests/expected-fail.toml` (protected: this task's entries go)
- Test:
  - `crates/lil-core/tests/index.rs` (`schema_3_index_is_migrated_to_4_in_place` becomes `schema_3_and_4_indexes_are_rebuilt`)
  - `crates/lil-core/tests/index_bench.rs` (`facet_queries` gains the notes facet)

**Scope.** `INDEX_SCHEMA_VERSION` 5: `assets.open_notes INTEGER NOT NULL DEFAULT 0` and `assets.notes_any INTEGER NOT NULL DEFAULT 0`, filled by reconcile from `lil_schema::notes`; a version 3 or 4 file is rebuilt (no in-place migration: the columns can only be filled from manifests; P4c-R34). `assets.query` gains `notes: "open" | "any" | "none"` (in the cursor's query hash), `facets.notes` (P4c-R6) and `AssetSummary.open_notes`. The facet query stays within `assets_query_facets_10000_ms`.

**Interfaces.** Consumes `lil_schema::notes::{counted, open_count}` (Task 7). Produces `assets.query {notes: "open" | "any" | "none"}`, `facets.notes` and `AssetSummary.open_notes`, which Tasks 12, 14 and 15 read.

**Tests.** The three filter values against a fixture with open, resolved, uncounted and no notes; the facet counted over the other filters; a version 4 index file is rebuilt and answers correctly; the existing facet budget test still passes with the new facet; `open_notes` follows `note.add`, `note.update {state}` and a sign-off without a rebuild.

**Steps**
- [ ] **Step 1: Write the failing tests** in `index.rs`: `notes_filter_open_any_none` (four assets: open, resolved only, only uncounted, none; `open` → 1, `any` → 2, `none` → 2); `notes_facet_counts_over_the_other_filters` (with `status` set, `facets.notes[0].count` follows it, and setting `notes` doesn't change it); `schema_3_and_4_indexes_are_rebuilt` (a file with `user_version` 3, then one with 4: each is rebuilt to 5 and answers `notes`); `open_notes_follows_the_note_tools_and_signoff` (`AssetSummary.open_notes` after `note.add`, `note.update {state: "resolved"}` and a sign-off, with no rebuild); `a_cursor_from_another_notes_value_is_refused`; and a saved search whose `rule` has `notes: "open"` lists the same assets. In `index_bench.rs`, `facet_queries` asks for the notes facet too.
- [ ] **Step 2: Run them.** `cargo nextest run -p lil-core --retries 0 -E 'binary(/^index$/) & test(/notes|schema_3/)'`. Expected: FAIL.
- [ ] **Step 3: Implement** as Files says: the version bump, both columns, `open_existing` without its schema-3 branch (`migrate_3_to_4` removed) and checking `SELECT open_notes, notes_any FROM assets LIMIT 0`, reconcile, `pub notes: Option<NotesFilter>` on `AssetQuery` with `pub enum NotesFilter { Open, Any, None }`, the hash, the facet, and the summary field.
- [ ] **Step 4: Run them** after removing this task's `expected-fail.toml` entries, then all of `binary(/^index$/)` and `binary(/^collections$/)`, then the benches: `cargo nextest run -p lil-core --run-ignored only --retries 0 -E 'binary(/^index_bench$/) & test(/assets_query_with_facets_10000/)'` (the bench is `#[ignore = "bench"]`; about 3 minutes). Then `cargo nextest run -p lil-spec-tests --profile spec --ignore-default-filter --retries 0 -E 'binary(/^notes_4c$/)'` and the whole `cargo run -q -p lil-cli -- dev spec-tests` once (may exceed 5 minutes; announce). Expected: PASS, the bench within `assets_query_facets_10000_ms`.
- [ ] **Step 5: Gate** (about 6 minutes; announce): the Rust flake guard on the Step 2 filter; lint for `lil-core`; the report command.
- [ ] **Step 6: Commit** `index: open notes, the notes filter and facet (index 5)`, then the privacy scan.

### Task 9: UI kit — build lists by folder, and the controls the panels need

**Depends on:** nothing. **Part B.**

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/controls/LCheckBox.qml`
  - `apps/lil-ui-kit/qml/controls/LSlider.qml`
  - `apps/lil-ui-kit/qml/controls/LComboBox.qml`
  - `apps/lil-ui-kit/qml/controls/LMenu.qml`
  - `apps/lil-ui-kit/qml/controls/LMenuItem.qml`
  - `apps/lil-ui-kit/qml/controls/LPopover.qml`
  - `apps/lil-ui-kit/qml/controls/LTabs.qml`
  - `apps/lil-ui-kit/qml/controls/LChip.qml`
  - `apps/lil-ui-kit/qml/controls/LStars.qml`
  - `apps/lil-ui-kit/qml/controls/LLabelDots.qml`
  - `apps/lil-ui-kit/qml/controls/LSection.qml`
  - `apps/lil-ui-kit/qml/controls/LSplit.qml`
  - `apps/lil-ui-kit/qml/controls/KindIcon.qml`
  - `apps/lil-ui-kit/tests/tst_controls2.qml`
  - `apps/lil-ui-kit/tests/grab_controls2.qml`
- Modify:
  - `apps/lil-ui-kit/qml/Theme.qml` (`tileSizes`, `tileGap`, the five label colours)
  - `apps/lil-ui-kit/CMakeLists.txt` (the per-task `qt_target_qml_sources` blocks become one globbed list, P4c-R33; the two singleton properties stay)
  - `apps/lil-ui-kit/tests/CMakeLists.txt` (a closing block that registers by file name every `tst_*.qml`, `grab_*.qml` and `bench_*.qml` of `tests/` and `bench/` whose file no earlier line names; the header comment)
  - `apps/lil-ui-kit/tests/tst_theme.qml`

**Scope.** The build lists (P4c-R33): one globbed QML list for the module, and a closing block in the tests' list, so that no later task of this plan changes either file; the existing registrations and their settings stay as they are (`tst_lazy_web.qml` keeps its one test, `lazy_web`; `tst_real_core.qml` stays with cargo; `bench_stall_watchdog.qml` keeps its `qml` label). Then the controls, on `QtQuick.Templates`, in the kit's style (`Theme` tokens, the focus ring, `requiresCore` where a control writes): `LCheckBox`, `LSlider` (with stops), `LComboBox`, `LMenu` and `LMenuItem` (also as a context menu), `LPopover` (anchored, closes on Esc, returns focus), `LTabs` (a tab bar inside a panel), `LChip` (removable), `LStars` (0–5, arrow keys and digits), `LLabelDots` (the five labels and none), `LSection` (a collapsible header), `LSplit` (a `SplitView` with the kit's handle), `KindIcon` (one glyph per media kind). `Theme` gains `tileSizes: [96, 160, 256, 384, 512]`, `tileGap` and the five label colours.

**Tests.** The build lists: `ctest -N` for the `qml`, `grabs` and `bench` presets lists every earlier test once, plus the new ones; the module still loads every type (plan 4a's tests pass). `tst_controls2.qml`: each control's keyboard use, its role and name (`A11yWalk`), `requiresCore` gating, a popup's focus return; `tst_theme` covers the label colours against `surface`; grab `grab_controls2`.

**Steps**
- [ ] **Step 1: Write the failing tests.** First save the test names `dev-shell ctest --preset qml -N`, `--preset grabs -N` and `--preset bench -N` list now. Then `tst_controls2.qml`: one `test_<control>_keyboard` per control (Space toggles `LCheckBox`; arrows step `LSlider` to its stops; `LStars` takes arrows and digits 0–5; `LLabelDots` cycles the five labels and none; `LTabs` moves with arrows; `LChip` removes with Delete; `LSection` folds with Enter), `test_popover_returns_focus_on_escape`, `test_menu_as_context_menu`, `test_requires_core_disables_writers` (a `FakeCore` whose `connection` isn't `ready`), `test_kind_icon_has_a_glyph_for_every_media_kind` (the nine kinds of Appendix H), `test_a11y_walk_is_clean` (`A11yWalk.report() == []`). `tst_theme.qml`: `test_label_colours_contrast_with_surface`. `grab_controls2.qml`: every control in its states.
- [ ] **Step 2: Run them.** Build; `dev-shell ctest --preset qml -R "^(tst_controls2|tst_theme)$"`. Expected: FAIL.
- [ ] **Step 3: Implement** the build lists (the three `-N` listings then show every saved name once, plus `tst_controls2` and `grab_controls2`; if the glob can't feed `qt_add_qml_module`, stop and report, P4c-R33), then the thirteen controls and the `Theme` tokens (`readonly property var tileSizes: [96, 160, 256, 384, 512]`, `readonly property int tileGap`, `readonly property color labelRed`, `labelYellow`, `labelGreen`, `labelBlue`, `labelPurple`).
- [ ] **Step 4: Run them**, then `dev-shell ctest --preset grabs -R "^grab_controls2$"` (the PNG in `build/dev/grabs/`) and plan 4a's `^(tst_controls|tst_a11y)$`. Expected: PASS.
- [ ] **Step 5: Gate** (about 4 minutes): the QML flake guard on `^(tst_controls2|tst_theme)$`; the report command.
- [ ] **Step 6: Commit** `ui kit: build lists by folder, and the controls the browse and review panels need`, then the privacy scan.

### Task 10: Shell — layout version 2, scoped keys, first-show start, the four panel entries

**Depends on:** Tasks 0, 1 and 9 (the build lists). **Part B.**

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/shell/ScopeKeys.qml`
  - `apps/lil-ui-kit/qml/core/Selection.qml`
  - `apps/lil-ui-kit/qml/panels/browser/BrowserPanel.qml`, `apps/lil-ui-kit/qml/panels/inspector/InspectorPanel.qml`, `apps/lil-ui-kit/qml/panels/review/ReviewPanel.qml` and `apps/lil-ui-kit/qml/panels/libraries/LibrariesPanel.qml` (placeholders, each a `PlaceholderPanel`; Tasks 14, 18, 21 and 26 replace them, so no later task changes `Panels.js`)
  - `apps/lil-ui-kit/tests/tst_scope_keys.qml`
- Modify:
  - `crates/lil-qt/src/layout_file.rs` (`LAYOUT_VERSION` 2, `LayoutFile.known`, `parse` of versions 1 and 2, `LayoutError::Version`'s text)
  - `crates/lil-qt/src/shortcuts.rs` (`PLAN_4C`, `ShortcutMap::plan_4c()`, the stale "(plan 4b)" in the module doc)
  - `crates/lil-qt/src/qt/layout.rs` (`shortcuts()` serves `ShortcutMap::plan_4c()`; its doc line)
  - `apps/lil-ui-kit/qml/shell/ShellWindow.qml` (the shortcut `Instantiator`'s model keeps only `scope === "global"` bindings; `restoreLayout` docks unknown panels at their default area; `applyDefaultLayout` honours `front`; `layoutText` writes version 2 with `known`; `runAction` covers the four panel actions; one shell-owned `Selection`, which `createDock` sets on content that declares `selection`, as it does `shell`)
  - `apps/lil-ui-kit/qml/shell/DockedPanel.qml` (`shown`)
  - `apps/lil-ui-kit/qml/shell/Panels.js` (four entries; `wantsStateDir: true` on `browser` and `review`, and on the existing `jobs` and `settings` entries)
- Test:
  - `crates/lil-qt/src/layout_file.rs`
  - `crates/lil-qt/src/shortcuts.rs` (unit tests)
  - `apps/lil-ui-kit/tests/tst_layout.qml`
  - `apps/lil-ui-kit/tests/tst_layout_full.qml`

**Scope.**
- `crates/lil-qt/src/layout_file.rs`: version 2 with `known` (P4c-R17); `ShellWindow.restoreLayout` docks unknown panels at their default area after a restore.
- `crates/lil-qt/src/shortcuts.rs`: `PLAN_4C` (P4c-R30's keys; APP-143's scope with `A` and `Shift+A`); the conflict test covers it. `apps/lil-ui-kit/qml/shell/ScopeKeys.qml`: given a scope and the bindings, it handles key presses and releases (for held `Space`) on the item it is attached to and emits the action; it ignores a key while the focus item is a text input (P4c-R16).
- `DockedPanel` gives its content `shown` (true from the first time the dock is open); the four new entries wait for it (P4c-R18).
- `shell/Panels.js`: append `browser`, `inspector`, `review`, `libraries` (P4c-R30), each with its final `source` (a placeholder file this task creates at that path), and a `front` flag for the Inspector's tab. `browser`, `review`, `jobs` and `settings` get `wantsStateDir`, so their content receives `stateDir` as Home's does (Tasks 15, 22 and 27 keep state files there).
- `core/Selection.qml`: one shell-owned object (`refs`, `active`, `scope: "grid" | "active"`, `source`) the browser writes `refs`, `active` and `source`; Review writes `scope` (`"active"` in Loupe, Compare and Survey, `"grid"` otherwise); the Inspector reads all four.
- Correct the stale "plan 4b" comment in `shortcuts.rs`.

**Interfaces.** Produces `ScopeKeys { scope; bindings; signal action(string name); signal released(string name) }`; `Selection` (above), which Tasks 14–24 use; panel ids `browser`, `inspector`, `review`, `libraries`; actions `panel.browser`, `panel.inspector`, `panel.review`, `panel.libraries`; and the scope's action names: `view.grid`, `view.loupe`, `view.compare`, `view.survey`, `view.quick_look`, `flag.pick`, `flag.reject`, `flag.clear`, `flag.pick_next`, `flag.reject_next`, `rate.0` to `rate.5`, `label.red`, `label.yellow`, `label.green`, `label.blue`, `quick.toggle`, `note.add`, `notes.toggle_pins`.

**Tests.** A version 1 layout restores and the four new panels appear at their defaults; a version 2 layout that closed the Inspector keeps it closed; a scope key fires in a panel, and not while an `LTextField` in it has focus; `Space` held and released gives each signal once; no scope key fires in another panel. Plan 4a's shell tests pass with three assertions brought up to date: the right area's front tab is the Inspector, not Jobs (`checkDefaultLayout` in `tst_layout.qml`); `tst_layout_full.qml`'s list of `Panels.all` ids gains the four; and the close-every-panel helper closes every open dock, not seven named ones.

**Steps**
- [ ] **Step 1: Write the failing Rust tests.** `layout_file.rs`: `a_version_1_file_reads_with_plan_4as_eight_ids`; `version_2_round_trips_known`; `version_3_is_refused` (the message names versions 1 and 2); `a_new_panel_whose_area_is_empty_is_listed_as_that_areas_first_dock`. `shortcuts.rs`: `plan_4c_has_no_conflicts`; `plan_4c_starts_with_plan_4a_in_order`; `the_browser_review_scope_has_app_143s_keys` (G, E, C, N, Space, P, X, U, Shift+P, Shift+X, 0–5, 6–9, B, A, Shift+A to the action names above); `ctrl_7_to_0_open_the_four_panels`.
- [ ] **Step 2: Write the failing QML tests.** `tst_scope_keys.qml`: `test_scope_key_fires_in_its_panel`; `test_no_key_while_a_text_field_has_focus` (an `LTextField` gets "p" and a space as text); `test_held_space_gives_one_action_and_one_release` (auto-repeat presses ignored); `test_no_key_reaches_another_panel`. `tst_layout.qml`: `test_version_1_docks_the_new_panels_at_their_defaults` (browser and review in the centre, inspector the right area's front tab, libraries closed); `test_version_2_keeps_a_closed_inspector_closed`; `test_scope_bindings_are_not_application_shortcuts` (the `Instantiator`'s count equals the global bindings' count); `test_new_panels_wait_for_shown`; `test_one_selection_reaches_every_panel_that_declares_it`.
- [ ] **Step 3: Run them.** `cargo nextest run -p lil_qt --retries 0 -E 'test(/^(layout_file|shortcuts)::/)'`; build; `dev-shell ctest --preset qml -R "^(tst_scope_keys|tst_layout)$"`. Expected: FAIL.
- [ ] **Step 4: Implement.** `pub const LAYOUT_VERSION: u64 = 2`; `pub known: Vec<String>` on `LayoutFile`, filled with the eight ids for a version 1 file; `pub fn plan_4c() -> ShortcutMap`; `ScopeKeys.qml` as the Interfaces say, with `property string scope`, `property var bindings`; `DockedPanel`'s `property bool shown`, latched true on first open and passed to content that declares it; the four `Panels.js` entries and their placeholder files; `core/Selection.qml` (a `QtObject` with `property var refs: []`, `property string active`, `property string scope: "grid"`, `property string source`, signal `selectionChanged()`); the `ShellWindow.qml` changes in Files.
- [ ] **Step 5: Run them**, then plan 4a's shell tests: `dev-shell ctest --preset qml -R "^(tst_layout|tst_layout_full|tst_boot|tst_a11y|tst_scope_keys)$"`. Expected: PASS.
- [ ] **Step 6: Gate** (about 6 minutes): the Rust flake guard on the Step 3 filter (`-p lil_qt`); the QML flake guard on `^(tst_scope_keys|tst_layout)$`; lint for `lil_qt`; the report command.
- [ ] **Step 7: Commit** `shell: layout version 2, scoped keys, first-show start and the four panel entries`, then the privacy scan.

### Task 11: Bridge — `ThumbClient` and `ThumbImage`

**Depends on:** Tasks 0, 9 (`KindIcon`) and 10 (it also changes `ShellWindow.qml`). **Part B.**

**Files:**
- Create:
  - `crates/lil-qt/src/thumbs.rs`
  - `crates/lil-qt/src/qt/thumb_client.rs`
  - `apps/lil-ui-kit/qml/core/ThumbImage.qml`
  - `apps/lil-ui-kit/tests/tst_thumb_image.qml`
- Modify:
  - `crates/lil-qt/src/lib.rs` (`pub mod thumbs;`)
  - `crates/lil-qt/src/qt/mod.rs` (`pub mod thumb_client;`)
  - `crates/lil-qt/build.rs` (`.file("src/qt/thumb_client.rs")`)
  - `crates/lil-qt/src/qt/core_link.h` and `core_link.cpp` (binding the singleton to `core`, as `bindListModel` does)
  - `apps/lil-ui-kit/qml/shell/ShellWindow.qml` (sets `Thumbs.core` at start)
  - `apps/lil-ui-kit/tests/FakeCore.qml` (a helper that answers `app/thumbs.request`)

**Scope.** Qt-free `crates/lil-qt/src/thumbs.rs`: a request queue keyed by `(path, size)`, where size is a tier × scale or one of P4c-R14's large sizes; batches of at most 500 per frame; a map from `(sha256, px)` to the waiting keys, so an event of another size never answers a request; an answer of `ready` gives the `file:` URL, `icon` the media kind, and `pending` waits for the `thumbs` event, falling back to the icon after 15 s with no event (Review Focus 5). Bridge `crates/lil-qt/src/qt/thumb_client.rs`: singleton `Thumbs` with `request(path, tier, scalePct)` and `requestLarge(path, px)` (each answers the known state at once; QML never passes a bare pixel size, since 768 is 384 × 2 and no large size) and signal `changed(path)`. QML `core/ThumbImage.qml`: `path` with `tier` and `scalePct`, or with `largePx`; it shows the PNG (`asynchronous`, `sourceSize`) or `KindIcon`, and a neutral placeholder while pending. The process holds one client: `crates/lil-qt/src/qt/thumb_client.rs` keeps it behind `fn shared() -> &'static Mutex<ThumbClient>`, and only the singleton calls the core. The models of Tasks 12 and 13 fill a `thumb` role from that client: each registers a listener (`ThumbClient::listen`) that queues the changed keys onto its own object through cxx-qt's `qt_thread()`. Listeners are called after the mutex is released, and a model unlistens when it is destroyed. Setting `core`, or a change of the default workspace (P4c-R31), resets the client.

**Interfaces.** Produces `ThumbClient` (Rust) with `want(key) -> ThumbState`, `on_answer`, `on_event`, `take_batch`; `ThumbState::{Ready {url, px}, Icon {media_kind}, Pending}`; QML `ThumbImage`.

**Tests.** Rust: batching; de-duplication; one sha256 answering two paths with the same content; the 15 s fallback, with the time passed in as an argument (lil-qt's Qt-free modules take `now_ms`, as `AnswerGate` does; there is no fake clock); a `resync_required` on `thumbs` asks again for what is pending. QML with `FakeCore`: ready, pending then ready, icon, and a path whose answer never comes.

**Steps**
- [ ] **Step 1: Write the failing Rust tests** in `thumbs.rs`: `a_batch_holds_at_most_500`; `one_key_is_asked_once`; `one_sha256_answers_two_paths` (a `thumbs` `ready` event updates both keys); `a_ready_event_of_another_size_does_not_answer`; `pending_turns_to_icon_after_15_s` (`tick(now_ms + 15_000)`); `pending_with_a_null_sha256_waits_for_the_timeout`; `resync_asks_again_for_what_is_pending`; `listeners_hear_each_changed_key_once`; `reset_forgets_everything`; `tiers_and_large_sizes_map_to_request_arguments` (96–512 × scale use `tier` and `scale`; 1024, 2048, 4096 use `large_px`; any other size is refused).
- [ ] **Step 2: Write the failing QML tests** in `tst_thumb_image.qml`: `test_ready_shows_the_png` (the `Image`'s `source` is the `file:` URL); `test_pending_then_ready`; `test_icon_shows_kind_icon`; `test_no_answer_falls_back_to_the_icon`; `test_a11y`.
- [ ] **Step 3: Run them.** `cargo nextest run -p lil_qt --retries 0 -E 'test(/^thumbs::/)'`; build; `dev-shell ctest --preset qml -R "^tst_thumb_image$"`. Expected: FAIL.
- [ ] **Step 4: Implement.** `pub struct ThumbKey { pub path: String, pub size: ThumbSize }` with `pub enum ThumbSize { Tier { tier: u16, scale_pct: u16 }, Large(u32) }` and `ThumbSize::px()`; `pub enum ThumbState { Ready { url: String, px: u32 }, Icon { media_kind: String }, Pending }`; `impl ThumbClient { pub fn want(&mut self, key: ThumbKey, now_ms: u64) -> ThumbState; pub fn take_batch(&mut self) -> Vec<(Value /* request params */, Vec<ThumbKey>)>; pub fn on_answer(&mut self, result: &Value, now_ms: u64) -> Vec<ThumbKey>; pub fn on_event(&mut self, event: &Value) -> Vec<ThumbKey>; pub fn tick(&mut self, now_ms: u64) -> Vec<ThumbKey>; pub fn on_resync(&mut self); pub fn listen(&mut self, f: Box<dyn Fn(&[ThumbKey]) + Send>) -> ListenerId; pub fn unlisten(&mut self, id: ListenerId); pub fn reset(&mut self) }` (each `Vec<ThumbKey>` lists the keys whose state changed). The singleton `Thumbs` (`QML_SINGLETON` in `Lilith.Core`) holds the one client for the process, with `core` set by the shell (and by `FakeCore` in tests), `request(path, tier, scalePct)`, `requestLarge(path, px)`, `changed(path)`, the one `thumbs` subscription and a per-frame batch timer.
- [ ] **Step 5: Run them.** Expected: PASS.
- [ ] **Step 6: Gate** (about 4 minutes): the Rust flake guard on `test(/^thumbs::/)` (`-p lil_qt`); the QML flake guard on `^tst_thumb_image$`; lint for `lil_qt`; the report command.
- [ ] **Step 7: Commit** `bridge: ThumbClient and ThumbImage`, then the privacy scan.

### Task 12: Bridge — `AssetListModel`

**Depends on:** Task 11. **Part B.** Adversarial review. `open_notes` is read from the summary when it is there, so the model doesn't wait for Task 8.

**Files:**
- Create:
  - `crates/lil-qt/src/asset_list.rs`
  - `crates/lil-qt/src/qt/asset_list_model.rs`
  - `apps/lil-ui-kit/tests/tst_asset_list_model.qml`
- Modify:
  - `crates/lil-qt/src/lib.rs`
  - `crates/lil-qt/src/qt/mod.rs`
  - `crates/lil-qt/build.rs` (`.file("src/qt/asset_list_model.rs")`)
  - `crates/lil-qt/src/qt/core_link.h` and `core_link.cpp` (`bindAssetListModel`, beside `bindListModel`)
  - `apps/lil-ui-kit/tests/FakeCore.qml` (an `assets.query` page helper, as `jobsListAnswer`)
  - `apps/lil-ui-kit/tests/CoreShapes.js` (`AssetSummary` and `inbox.list` fixtures)

**Scope.** Qt-free `crates/lil-qt/src/asset_list.rs`: rows keyed by `ref` in the server's order; page append; in-place update; removal; a reload that keeps an anchor `ref`; the event policy of P4c-R15; a facet refresh at most once a second; the query built from a source (`project:<slug>`, `collection:<id>`, `all`, `inbox`) plus filters and sort, with `deprecated: "hide"` unless the filter says otherwise (P4b-R11). The Inbox source maps `inbox.list` rows to the same roles (`ref` = `import_id`, `untrusted`, no marks). Bridge `crates/lil-qt/src/qt/asset_list_model.rs`: a list model with properties `core`, `source`, `filtersJson`, `sortJson`, `loaded`, `error`, `total`, `facetsJson`, `stale`; invokables `reload()`, `get(row)`, `rowOf(ref)`, `visibleRange(first, last, tier, scalePct)` (asks `ThumbClient` for those rows); a role for every `AssetSummary` field the tile shows, plus `thumb`. It subscribes to `workspace`, and to `inbox` for that source; it takes no `project:` subscription (P4c-R15).

**Interfaces.** Produces `AssetListModel` as above, with the role names `ref`, `project`, `asset_id`, `type`, `status`, `approved_version`, `runs_waiting`, `working_doc`, `external`, `needs_repair`, `repair_kind`, `tags`, `rating`, `label`, `open_notes`, `deprecated`, `last_change_by`, `display_path`, `media_kind`, `thumb`, `untrusted` (`deprecated`, `repair_kind`, `display_path`, `media_kind` and `last_change_by` are derived from `status`, `repair.kind`, `display.path`, `display.media_kind` and `last_change.by`).

**Tests.** Rust: every event kind of P4c-R15 against a three-page list; a reload during a fetch; two events for one asset in one frame give one `asset.get`; `resync_required` (Review Focus 1); a moved asset never shows twice; the Inbox mapping. QML with `FakeCore`: the roles, `fetchMore`, removal, and the error and stale states.

**Steps**
- [ ] **Step 1: Write the failing Rust tests** in `asset_list.rs`: `queries_for_each_source` (`project:p` sets `project`; `collection:<id>` sets `collection`; `all` neither; `inbox` uses `inbox.list`; `deprecated: "hide"` unless the filters set it; `limit` 200); `pages_append_in_server_order`; one test per case of P4c-R15, each fed `workspace {kind: "asset_changed", project, asset_id, change}` in the shape of "Names that are contracts" (a listed asset's `mark`, `status`, `deprecated`, `manifest`, `version_sealed`, `candidate_run` and `notes_changed` re-read in place, kept even when no longer matching; `trashed` removes; `created` and `untrashed` reload when the source covers the project; `moved` reloads whatever the project; a re-read that answers `asset.unknown` or `asset.trashed` removes the row; any other change to an asset that isn't listed is ignored; the shown collection's `collection` event, `rescan`, `git_resumed` and `resync_required` reload); `a_created_asset_of_another_project_is_ignored_by_a_project_source`; `a_collection_source_reloads_on_created_in_any_project`; `two_events_for_one_asset_in_a_frame_give_one_reread`; `a_reload_during_a_fetch_drops_the_old_page`; `reload_keeps_the_anchor_ref`; `a_moved_asset_never_shows_twice`; `facets_are_reread_at_most_once_a_second` (`now_ms` argument); `inbox_rows_map_to_the_same_roles` (`ref` = `import_id`, `untrusted: true`, no marks).
- [ ] **Step 2: Write the failing QML tests** in `tst_asset_list_model.qml` with `FakeCore`: `test_roles` (every role name in the Interfaces); `test_fetch_more`; `test_trashed_removes_the_row`; `test_error_state` (`error` holds the body); `test_stale_after_disconnect`; `test_resync_keeps_selection_by_ref`.
- [ ] **Step 3: Run them.** `cargo nextest run -p lil_qt --retries 0 -E 'test(/^asset_list::/)'`; build; `dev-shell ctest --preset qml -R "^tst_asset_list_model$"`. Expected: FAIL.
- [ ] **Step 4: Implement.** Qt-free: `pub enum Source { Project(String), Collection(String), All, Inbox }` with `parse(key)` and `key()`; `pub struct AssetList` with `new(source, filters: Value, sort: Value)`, `page_request(&self, cursor: Option<&str>) -> (String, Value)`, `add_page(&mut self, result: &Value) -> Change`, `apply_event(&mut self, topic: &str, event: &Value) -> Action` (`Action::{None, Reread(String), Remove(usize), Reload}`), `take_rereads(&mut self) -> Vec<String>`, `apply_reread(&mut self, r: &str, asset: &Value) -> Option<usize>`, `facets_due(&mut self, now_ms: u64) -> bool`. Bridge: `AssetListModel` as the Interfaces say, through `core_link` like `JsonListModel`, asking `Thumbs`' Qt-free client for the `thumb` role.
- [ ] **Step 5: Run them.** Expected: PASS.
- [ ] **Step 6: Gate** (about 5 minutes): the Rust flake guard on `test(/^asset_list::/)` (`-p lil_qt`); the QML flake guard on `^tst_asset_list_model$`; lint for `lil_qt`; the report command.
- [ ] **Step 7: Commit** `bridge: AssetListModel`, then the privacy scan.

### Task 13: Bridge — `AssetDetail`

**Depends on:** Task 11. **Part B.** It reads notes from `asset.get`'s JSON by the shapes in "Names that are contracts", so it doesn't wait for Task 7.

**Files:**
- Create:
  - `crates/lil-qt/src/asset_detail.rs`
  - `crates/lil-qt/src/qt/asset_detail.rs`
  - `apps/lil-ui-kit/tests/tst_asset_detail.qml`
- Modify:
  - `crates/lil-qt/src/lib.rs`
  - `crates/lil-qt/src/qt/mod.rs`
  - `crates/lil-qt/build.rs` (`.file("src/qt/asset_detail.rs")`)
  - `crates/lil-qt/src/qt/core_link.h` and `core_link.cpp` (`bindAssetDetail`)
  - `apps/lil-ui-kit/tests/CoreShapes.js` (`asset.get` fixtures with runs, takes, notes and versions)

**Scope.** Qt-free `crates/lil-qt/src/asset_detail.rs`: from an `asset.get` result, build the header fields, the version list, the rounds and takes (`lil_schema::takes_of`; rounds by P4c-R24), the notes for a given target with carried-forward ones marked (P4c-R4), the status-log timeline, uses and used-by, file states, `human_edits` and `trust`; and "gone" when the asset is trashed, moved or unknown (Review Focus 4). Bridge `crates/lil-qt/src/qt/asset_detail.rs`: `AssetDetail { core; ref }`, subscribed to that `asset:` topic (a snapshot is the `asset.get` result). Any event on it re-reads `asset.get`, at most once a frame; `trashed` and `moved` set `gone`; a change of `ref` waits 100 ms before it subscribes, so arrow-key movement through the grid costs one read; while its panel isn't shown it holds no subscription. It comes with list models `versions`, `takes`, `notes`, `timeline`, `uses`, `usedBy` and `files`, and `version(v)` reading `asset.get_version` on demand. `takes` rows carry `thumb` through `ThumbClient`.

**Interfaces.** Produces `AssetDetail` with properties `loaded`, `gone`, `goneReason`, `summary` (a map), `nextVersions`, `proposedBump`, `autoPick`; the models named above; invokable `notesFor(targetJson)`.

**Tests.** Rust: takes for a run with and without `take` fields; round numbering; carry-forward across three versions with one note resolved; the gone states; a snapshot replaces everything. QML with `FakeCore`: the models' roles; an `untrashed` event brings a gone asset back.

**Steps**
- [ ] **Step 1: Write the failing Rust tests** in `asset_detail.rs`: `takes_with_and_without_take_fields` (through `lil_schema::takes::takes_of`); `rounds_are_numbered_by_created_oldest_first`; `notes_carry_forward_until_resolved` (a note on 1.0.0 shows on 1.1.0 and 1.2.0 marked "from 1.0.0"; resolved in 1.2.0, it shows there resolved and not on 1.3.0); `notes_for_a_file_target`; `gone_for_trashed_moved_and_unknown` (`goneReason` `trashed`, `moved`, `unknown`); `a_snapshot_replaces_everything`; `the_timeline_is_the_status_logs_newest_50`.
- [ ] **Step 2: Write the failing QML tests** in `tst_asset_detail.qml`: `test_model_roles`; `test_version_reads_on_demand` (`asset.get_version` called once); `test_untrashed_brings_a_gone_asset_back`; `test_notes_for_target`; `test_an_event_rereads_asset_get_once_a_frame`; `test_fast_ref_changes_subscribe_once`.
- [ ] **Step 3: Run them.** `cargo nextest run -p lil_qt --retries 0 -E 'test(/^asset_detail::/)'`; build; `dev-shell ctest --preset qml -R "^tst_asset_detail$"`. Expected: FAIL.
- [ ] **Step 4: Implement.** Qt-free `pub struct Detail` with `from_get(result: &Value) -> Detail`, `rounds(&self) -> Vec<Round>`, `notes_for(&self, target: &Target) -> Vec<ShownNote>`, `open_counted_notes(&self) -> Vec<(Target, ShownNote)>` (`pub enum Target { Version(Version), File { run_id: String, file: String } }`, the module's own, parsed from the JSON; `ShownNote` carries `region: Option<Region>` with the module's own `pub enum Region { Point { x: f64, y: f64 }, Rect { x: f64, y: f64, w: f64, h: f64 } }`), `gone(&self) -> Option<GoneReason>`; bridge `AssetDetail` with the Interfaces' properties, the seven list models and `notesFor(targetJson)`.
- [ ] **Step 5: Run them.** Expected: PASS.
- [ ] **Step 6: Gate** (about 4 minutes): the Rust flake guard on `test(/^asset_detail::/)` (`-p lil_qt`); the QML flake guard on `^tst_asset_detail$`; lint for `lil_qt`; the report command.
- [ ] **Step 7: Commit** `bridge: AssetDetail`, then the privacy scan.

### Task 14: Asset browser I — tile, grid, toolbar, the first-page budget

**Depends on:** Tasks 3 (the real-core case), 9, 10, 12 and 13 (`TakeStack` reads takes through `AssetDetail`). Changes `test-params.toml` (protected; owner approval at merge).

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/panels/browser/BrowserPanel.qml` (Task 10's placeholder exists at this path; this task writes the real panel over it)
  - `apps/lil-ui-kit/qml/panels/browser/AssetTile.qml`
  - `apps/lil-ui-kit/qml/panels/browser/AssetGrid.qml`
  - `apps/lil-ui-kit/qml/panels/browser/BrowserToolbar.qml`
  - `apps/lil-ui-kit/qml/panels/browser/QuickLook.qml`
  - `apps/lil-ui-kit/qml/panels/browser/TakeStack.qml`
  - `apps/lil-ui-kit/tests/tst_browser.qml`
  - `apps/lil-ui-kit/tests/grab_browser.qml`
  - `apps/lil-ui-kit/bench/bench_browser_first_page.qml`
- Modify:
  - `apps/lil-ui-kit/bench/bench_gui_stalls.qml` (a grid flick)
  - `apps/lil-ui-kit/tests/tst_real_core.qml` (one case; it runs through cargo against a real test-channel core, as its other cases do)
  - `test-params.toml` (protected: `asset_browser_first_page_10000_ms = 90` in `[budgets]`)

**Scope.** `panels/browser/AssetTile.qml` as OD-16 chose: the status badge top left, the version bottom left, counters top right for waiting rounds and open notes; marks for a working document, a linked outside file, stale, blocked and needs repair; rating and label under the picture; the status log's `by` in the tooltip; dimmed when deprecated; "untrusted" for an Inbox item. `AssetGrid.qml`: a `GridView` with Task 0's settings, one tab stop, arrow, Home, End and Page keys, Ctrl and Shift selection. `BrowserPanel.qml`: the toolbar (search, sort, the size slider over `Theme.tileSizes`, the view-key hint) over the current project as the only source; loading, empty ("Nothing here yet."), error and stale states; `Space` quick look; a tile expands in place into its latest round's takes, read through one `AssetDetail` for the expanded asset (APP-147). The budget `asset_browser_first_page_10000_ms = 90` and the bench `bench_browser_first_page`, in the `bench` label (P4c-R23).

**Interfaces.** Consumes Task 10's `Selection`, which this panel writes. Produces `BrowserPanel.showAsset(ref, focus)` for open routing; `BrowserPanel.setFilter(arg, focus)`, with `arg = {field, value}`, for the Inspector's filter links and Home's buckets (`openPanelOn` calls `content[method](arg, focus)`).

**Tests.** `tst_browser.qml`: one tile per state of the mockup, from fixtures; keyboard movement and selection; quick look; stack expansion; hostile names (Review Focus 3); `A11yWalk`. The first-page bench; `bench_gui_stalls` extended with a grid flick. Grab `grab_browser`.

**Steps**
- [ ] **Step 1: Write the failing tests.** `tst_browser.qml`: `test_tile_states` (one fixture per state: each badge, mark and counter present by `objectName`, dimmed when deprecated, "untrusted" on an Inbox row); `test_arrow_home_end_page_keys`; `test_ctrl_and_shift_selection` (`Selection.refs` and `active`); `test_space_quick_look_while_held`; `test_stack_expands_into_the_latest_rounds_takes`; `test_hostile_names_are_plain_text` (markup, a 2,000-character line, RTL override); `test_states_in_words` (loading, "Nothing here yet.", error, stale); `test_show_asset_and_set_filter`; `test_reads_wait_for_shown`; `test_a11y`. `tst_real_core.qml` gains `test_the_grid_follows_the_real_core`: an asset imported through the core appears as a tile, and a status change made through a tool updates its badge, with no reload asked for. It logs the time from choosing the source to the first page shown, without gating it (P4c-R23). `bench_browser_first_page.qml`: 20 runs of P4c-R23's measure with canned pages of 10,000 assets; fails when p95 ≥ `LIL_BUDGET_ASSET_BROWSER_FIRST_PAGE_10000_MS`. `bench_gui_stalls.qml` gains a flick through the grid. `grab_browser.qml`: the grid at tile sizes 160 and 256, a selection and an expanded stack.
- [ ] **Step 2: Run them.** Add the budget line to `test-params.toml`; build; `dev-shell ctest --preset qml -R "^tst_browser$"` and `dev-shell ctest --preset bench -R "^bench_browser_first_page$"`. Expected: FAIL.
- [ ] **Step 3: Implement** the six browser files on Task 10's `Selection`, and `BrowserPanel`'s `function showAsset(ref, focus)` and `function setFilter(arg, focus)`.
- [ ] **Step 4: Run them**, then `dev-shell ctest --preset grabs -R "^grab_browser$"` and `dev-shell ctest --preset bench -R "^(bench_gui_stalls|bench_browser_first_page)$"`. Expected: PASS; the grab in `build/dev/grabs/`.
- [ ] **Step 5: Gate** (about 6 minutes; announce): the QML flake guard on `^tst_browser$`, and the bench 10 times (`dev-shell ctest --preset bench -R "^bench_browser_first_page$" --repeat until-fail:10`); the report command.
- [ ] **Step 6: Commit** `browser: tile, grid, toolbar and the first-page budget`, then the privacy scan. The PR body names `test-params.toml` and the one budget line.

### Task 15: Asset browser II — sources and facets

**Depends on:** Task 14.

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/panels/browser/SourceList.qml`
  - `apps/lil-ui-kit/qml/panels/browser/FacetPanel.qml`
  - `apps/lil-ui-kit/qml/panels/browser/FilterChips.qml`
  - `apps/lil-ui-kit/qml/panels/browser/CollectionDialog.qml`
  - `crates/lil-qt/src/browser_state.rs` (`browser.json`)
  - `apps/lil-ui-kit/tests/tst_browser_sources.qml`
  - `apps/lil-ui-kit/tests/grab_browser_facets.qml`
- Modify:
  - `apps/lil-ui-kit/qml/panels/browser/BrowserPanel.qml`
  - `crates/lil-qt/src/lib.rs`
  - `crates/lil-qt/src/qt/layout.rs` (`ShellState.browserState(dir)` and `setBrowserState(dir, json)`, the state folder first, as the existing file methods take it)

**Scope.** The left column: Sources (Projects; Collections, with the quick collection first; Saved searches; Inbox, with its count of new items, the rows of `inbox.list {state: "new"}`, shown as "500+" past 500) and the facet panel with live counts (Status, Type, Tags with "more", Rating, Label, Flag, "Has open notes", "Show deprecated"). Values in one facet combine with OR, facets with AND (APP-157). Filters, sort and tile size are kept per source in `browser.json` and restored. Create, rename and delete a collection or a saved search ("Save search" stores the current filters as a `rule`); a deleted or replaced one can be brought back from a "Recently deleted" line that calls `trash.restore`. Active filters show as removable chips over the grid.

**Tests.** With `FakeCore`: the query each facet click sends; per-source restore; counts follow `facetsJson`; the collection calls and their error texts (`collection.name_taken`); a replaced list's restore; `A11yWalk`; grab `grab_browser_facets`.

**Steps**
- [ ] **Step 1: Write the failing tests.** Rust in `browser_state.rs`: `browser_json_round_trips`; `an_unknown_version_is_set_aside_and_defaults_used`; `the_source_keys` (`project:<slug>`, `collection:<id>`, `all`, `inbox`). QML `tst_browser_sources.qml`: `test_facet_click_sends_or_within_and_across` (the `assets.query` arguments); `test_filters_sort_and_size_restore_per_source`; `test_counts_follow_facets`; `test_save_search_stores_the_filters_as_rule`; `test_collection_create_rename_delete` and `test_name_taken_text`; `test_recently_deleted_restores_a_replaced_list` (`trash.restore {entry_id}`); `test_chips_remove_filters`; `test_a11y`. `grab_browser_facets.qml`: the left column with counts and two chips.
- [ ] **Step 2: Run them.** `cargo nextest run -p lil_qt --retries 0 -E 'test(/^browser_state::/)'`; build; `dev-shell ctest --preset qml -R "^tst_browser_sources$"`. Expected: FAIL.
- [ ] **Step 3: Implement** the four files, `browser_state.rs` (`pub fn load(dir: &Path) -> BrowserState`, `pub fn save(dir: &Path, s: &BrowserState) -> io::Result<()>`, written through the same replace path as `app_state.rs`), and the two `ShellState` invokables.
- [ ] **Step 4: Run them**, then `dev-shell ctest --preset grabs -R "^grab_browser_facets$"` and `^tst_browser$`. Expected: PASS.
- [ ] **Step 5: Gate** (about 5 minutes): the Rust flake guard on `test(/^browser_state::/)`; the QML flake guard on `^tst_browser_sources$`; lint for `lil_qt`; the report command.
- [ ] **Step 6: Commit** `browser: sources, facets and per-source state`, then the privacy scan.

### Task 16: Asset browser III — culling keys and the context menu

**Depends on:** Tasks 14, 15.

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/panels/browser/AssetMenu.qml`
  - `apps/lil-ui-kit/tests/tst_browser_keys.qml`
- Modify:
  - `apps/lil-ui-kit/qml/panels/browser/BrowserPanel.qml` (a `ScopeKeys` on its root)
  - `apps/lil-ui-kit/qml/panels/browser/AssetGrid.qml`

**Scope.** The browser and Review scope in the grid, through `ScopeKeys`: P, X and U on an expanded stack's take (`asset.mark {take, flag, review_view: "grid"}`); 1–5, 0 and 6–9 on the selected assets; Shift+P and Shift+X move on; B adds to or removes from the quick collection; G, E, C and N switch view (E, C and N open Review on the active asset, Task 21). An edit in the grid applies to every selected asset, one call each, with one summary line when some fail. The context menu: Open in Review, Add to collection, Copy and Copy reference (Task 25 fills them in), Deprecate or its undo, Move to trash.

**Tests.** Each key's call; nothing fires while the search field has focus (Review Focus 2); a selection of several sends one call per asset and reports a partial failure; the menu's items by state; `A11yWalk`.

**Steps**
- [ ] **Step 1: Write the failing tests** in `tst_browser_keys.qml`: `test_flag_keys_on_an_expanded_take` (`asset.mark {take, flag, review_view: "grid"}` for P, X, U); `test_rating_and_label_keys_on_the_selection` (1–5, 0, 6–9); `test_shift_p_and_shift_x_move_on`; `test_b_toggles_the_quick_collection`; `test_e_c_n_open_review` (`shell.openPanelOn("review", "showView", {ref, view}, true)`); `test_no_key_while_search_has_focus`; `test_several_selected_one_call_each_and_one_summary_line`; `test_menu_items_by_state`; `test_a11y`.
- [ ] **Step 2: Run them.** Build; `dev-shell ctest --preset qml -R "^tst_browser_keys$"`. Expected: FAIL.
- [ ] **Step 3: Implement** the key handling through `ScopeKeys` (`scope: "browser_review"`), the per-asset calls and summary line, and `AssetMenu.qml` (Copy and Copy reference present and disabled until Task 25).
- [ ] **Step 4: Run them**, then `^(tst_browser|tst_browser_sources)$`. Expected: PASS.
- [ ] **Step 5: Gate** (about 4 minutes): the QML flake guard on `^tst_browser_keys$`; the report command.
- [ ] **Step 6: Commit** `browser: culling keys and the context menu`, then the privacy scan.

### Task 17: The Inbox source and "Save to project"

**Depends on:** Tasks 14, 15 and 16 (the Inbox's keys go through Task 16's `ScopeKeys`, and both change `BrowserPanel.qml`).

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/panels/browser/InboxWatchLine.qml`
  - `apps/lil-ui-kit/qml/dialogs/SaveToProjectDialog.qml`
  - `apps/lil-ui-kit/tests/tst_inbox.qml`
  - `apps/lil-ui-kit/tests/grab_inbox.qml`
- Modify:
  - `apps/lil-ui-kit/qml/panels/browser/BrowserPanel.qml`
  - `apps/lil-ui-kit/qml/panels/browser/SourceList.qml`

**Scope.** The Inbox source over `inbox.list` (new items by default, with Kept and Dismissed filters), with the same grid and the keys that apply (X dismisses, P opens Keep); the watch line ("Watching <folder>", "Starting…", "Not watching: ComfyUI isn't set up"); a refused item says why (`too_large`, `link`, `path_invalid`, `instruction_surface`) and can only be dismissed. `dialogs/SaveToProjectDialog.qml` (APP-010): project (default `sketchbook`), asset name, and type (the types the index knows, plus `other`); Keep calls `inbox.keep`. Dismiss takes the selection (up to 500 a call). `BrowserPanel.keepInboxItem(arg, focus)`, with `arg = {import_id}`, opens the dialog for one item, so the Inspector's Keep (Task 18) reaches it through `openPanelOn`.

**Tests.** With `FakeCore`: list, keep, already kept, dismiss many, refused items, `inbox.unknown`, and `store.hash_conflict`'s text; the dialog's validation; the events `new`, `kept`, `dismissed` and `watching`; `A11yWalk`; grab `grab_inbox`.

**Steps**
- [ ] **Step 1: Write the failing tests** in `tst_inbox.qml`: `test_lists_new_by_default_with_kept_and_dismissed_filters`; `test_keep_opens_save_to_project_and_calls_inbox_keep`; `test_already_kept`; `test_keep_inbox_item_opens_the_dialog`; `test_dismiss_many_in_calls_of_500`; `test_refused_items_say_why_and_only_dismiss`; `test_inbox_unknown_and_hash_conflict_texts`; `test_dialog_validation` (empty name, an invalid id, type `other`); `test_events_new_kept_dismissed_watching`; `test_watch_line_words`; `test_a11y`. `grab_inbox.qml`: the Inbox with a refused item and the dialog open.
- [ ] **Step 2: Run them.** Build; `dev-shell ctest --preset qml -R "^tst_inbox$"`. Expected: FAIL.
- [ ] **Step 3: Implement** the watch line, the Inbox's keys and calls, and `SaveToProjectDialog.qml` (`signal accepted(string project, string assetId, string type)`).
- [ ] **Step 4: Run them**, then `dev-shell ctest --preset grabs -R "^grab_inbox$"`. Expected: PASS.
- [ ] **Step 5: Gate** (about 4 minutes): the QML flake guard on `^tst_inbox$`; the report command.
- [ ] **Step 6: Commit** `browser: the Inbox source and Save to project`, then the privacy scan.

### Task 18: Inspector I — the panel, Info, Links, several selected

**Depends on:** Tasks 9, 13, 14.

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/panels/inspector/InspectorPanel.qml` (Task 10's placeholder exists at this path; this task writes the real panel over it)
  - `apps/lil-ui-kit/qml/panels/inspector/InspectorHeader.qml`
  - `apps/lil-ui-kit/qml/panels/inspector/InfoTab.qml`
  - `apps/lil-ui-kit/qml/panels/inspector/LinksTab.qml`
  - `apps/lil-ui-kit/qml/panels/inspector/StatusTimeline.qml`
  - `apps/lil-ui-kit/qml/panels/inspector/InboxItemView.qml`
  - `apps/lil-ui-kit/qml/panels/inspector/ScopeChip.qml`
  - `apps/lil-ui-kit/tests/tst_inspector.qml`
  - `apps/lil-ui-kit/tests/grab_inspector.qml`
  - `apps/lil-ui-kit/tests/grab_inspector_multi.qml`

**Scope.** `panels/inspector/InspectorPanel.qml` as OD-16 chose: a header (preview, name, id, type, status), the tabs Info, Versions, Notes and Links, and the actions below. Info: tags as chips with an add field, stars, label dots, the status log as a timeline (CORE-156), and fields with the preset switch Generation, File, QA, Usage; each value the browser can filter by is a link that sets its filter, and the others are plain text (APP-145, P4c-R36). Links: Uses and Used by at depth 1, with stale and broken marks, each a link that selects that asset (APP-148); file states. With several selected: shared values show, differing ones show "‹mixed›", and the scope chip reads "Applies to N selected" or "Applies to the active item" (APP-145); edits follow it. An Inbox item shows as P4c-R29 says; its Keep calls `shell.openPanelOn("browser", "keepInboxItem", {import_id}, true)`. A gone asset says so and disables every write (Review Focus 4).

**Tests.** With `FakeCore`: each field preset; a filter link's effect on the browser model; mixed values over three fixtures; the scope chip in the grid and in Loupe; marks edits send `asset.mark`; hostile strings; the gone states; `A11yWalk`; grabs `grab_inspector` and `grab_inspector_multi`.

**Steps**
- [ ] **Step 1: Write the failing tests** in `tst_inspector.qml`: `test_field_presets` (Generation, File, QA, Usage); `test_filter_link_sets_the_browsers_filter` (`shell.openPanelOn("browser", "setFilter", {field, value}, true)`; a seed or a date is plain text); `test_mixed_values_over_three_assets`; `test_scope_chip_in_grid_and_loupe` (`Selection.scope`); `test_marks_edits_send_asset_mark`; `test_tags_add_and_remove`; `test_links_select_the_asset`; `test_inbox_item_view` (P4c-R29: Keep and Dismiss only); `test_gone_disables_writes`; `test_hostile_strings`; `test_a11y`. Grabs: one asset (`grab_inspector`) and three selected (`grab_inspector_multi`).
- [ ] **Step 2: Run them.** Build; `dev-shell ctest --preset qml -R "^tst_inspector$"`. Expected: FAIL.
- [ ] **Step 3: Implement** the seven files on `AssetDetail` and `Selection` (`required property var core`, `required property string title`, `property var selection`, `property var shell`).
- [ ] **Step 4: Run them**, then `dev-shell ctest --preset grabs -R "^(grab_inspector|grab_inspector_multi)$"`. Expected: PASS.
- [ ] **Step 5: Gate** (about 4 minutes): the QML flake guard on `^tst_inspector$`; the report command.
- [ ] **Step 6: Commit** `inspector: the panel, Info, Links and several selected`, then the privacy scan.

### Task 19: Inspector II — versions and actions

**Depends on:** Tasks 4, 18.

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/panels/inspector/VersionsTab.qml`
  - `apps/lil-ui-kit/qml/panels/inspector/InspectorActions.qml`
  - `apps/lil-ui-kit/qml/panels/inspector/RestoreDialog.qml`
  - `apps/lil-ui-kit/tests/tst_inspector_versions.qml`
  - `apps/lil-ui-kit/tests/grab_inspector_versions.qml`
- Modify:
  - `apps/lil-ui-kit/qml/panels/inspector/InspectorPanel.qml`

**Scope.** The Versions tab: each sealed version with its date, who signed it off and "restored from"; **Compare with…** (opens Compare on two versions, Task 23) and **Restore as new version** with the bump choice (`asset.restore_version`; the text says open takes stay open). Actions: Repair (by `repair.kind`: `asset.accept_move`, `asset.make_independent`, or the doctor's words for `invalid`), Move to trash (`asset.trash`; the confirmation shows dependents and versions from its `facts`), Deprecate and its undo, Trust these files (`app/asset.trust`), and "This was an AI edit" on a `human_edits` entry (`app/asset.ai_edit`; OD-10).

**Tests.** With `FakeCore`: each action's call, its pending-confirmation path and its errors (`asset.in_use`, `repair.not_needed`, `version.exists`); a restore's result selects the new version; the buttons a sealed, a legacy and a cloud-only version offer; `A11yWalk`; grab `grab_inspector_versions`.

**Steps**
- [ ] **Step 1: Write the failing tests** in `tst_inspector_versions.qml`: `test_versions_list` (date, signed off by, "restored from"); `test_restore_sends_bump_and_selects_the_new_version`; `test_restore_text_says_open_takes_stay_open`; `test_compare_with_opens_compare` (`shell.openPanelOn("review", "compareVersions", …)`); `test_repair_by_kind`; `test_trash_confirmation_shows_facts`; `test_deprecate_and_undo`; `test_trust_and_ai_edit_call_the_app_methods`; `test_errors_in_use_not_needed_version_exists`; `test_buttons_for_sealed_legacy_and_cloud_only`; `test_a11y`.
- [ ] **Step 2: Run them.** Build; `dev-shell ctest --preset qml -R "^tst_inspector_versions$"`. Expected: FAIL.
- [ ] **Step 3: Implement** the three files.
- [ ] **Step 4: Run them**, then `dev-shell ctest --preset grabs -R "^grab_inspector_versions$"` and `^tst_inspector$`. Expected: PASS.
- [ ] **Step 5: Gate** (about 4 minutes): the QML flake guard on `^tst_inspector_versions$`; the report command.
- [ ] **Step 6: Commit** `inspector: versions and actions`, then the privacy scan.

### Task 20: Open routing and "Open from LILITH"

**Depends on:** Tasks 14, 18.

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/dialogs/OpenFromLilithDialog.qml`
  - `apps/lil-ui-kit/tests/tst_open_routing.qml`
  - `apps/lil-ui-kit/tests/tst_open_from_lilith.qml`
- Modify:
  - `crates/lil-qt/src/args.rs` (the private `final_path_is_local` becomes `pub(crate)` and also checks an `open/` target; its unit tests)
  - `apps/lil-ui-kit/qml/shell/ShellWindow.qml` (open requests go through `ref.resolve`, then `openPanelOn("browser", "showAsset", …)` and the Inspector, instead of Home)
  - `apps/lil-ui-kit/qml/panels/home/OpenedCard.qml` (the stale "Plan 4b routes the target to the Inspector instead." comment; the routing retired)
  - `apps/lil-ui-kit/qml/panels/home/HomePanel.qml` ("Open from LILITH")
  - `apps/lil-ui-kit/qml/panels/browser/BrowserToolbar.qml`
  - `apps/lil-ui-kit/tests/tst_open_card.qml`
  - `crates/lil-qt/tests/desktop_app.rs` (`desktop_open_routes_to_inspector`)

**Scope.** Open requests (`lil:open/<ref>`, a raw `lil://` ref, a `.lilref` file, an agent's `ui.show`, a file opened from Explorer) go through `ref.resolve`, then select the asset in the browser and show it in the Inspector, replacing Home's Opened card (P4a-R21, APP-019). A sealed file reads "Read-only" (P4c-R26); a redirect says where from; `ref.hash_mismatch` shows "This file changed since the link was made" (SP-08); `asset.trashed` offers the trash entry; an `outside` path offers "Show in Explorer" only. LT-06: an `open/` target on a mapped or network drive is refused in the `.lilref` rule's words, by the same final-path-is-local check. `dialogs/OpenFromLilithDialog.qml` (APP-010): search, a type filter, a version or take choice, and "Loose file…" (the native dialog); it returns a ref or a path to its caller; Home and the browser's toolbar open it. Correct the stale comment in `OpenedCard.qml` and retire the card's routing.

**Tests.** With `FakeCore`: each `Resolved.kind` and each error; the mapped-drive refusal, through the Rust check's unit tests; the dialog's search and choice. Desktop group, in the Sandbox runner: `desktop_open_routes_to_inspector`.

**Steps**
- [ ] **Step 1: Write the failing tests.** Rust in `args.rs`: `an_open_target_on_a_mapped_drive_is_refused` and `an_open_target_on_a_network_path_is_refused` (the `.lilref` rule's words), beside the existing `final_path_is_local` test. QML `tst_open_routing.qml`: one `test_resolved_<kind>` per `Resolved.kind`; `test_sealed_reads_read_only`; `test_redirect_says_where_from`; `test_hash_mismatch_text`; `test_trashed_offers_the_trash_entry`; `test_outside_offers_show_in_explorer_only`; `test_home_card_no_longer_routes`. `tst_open_from_lilith.qml`: `test_search_type_filter_and_choice`; `test_returns_a_ref_or_a_path`; `test_a11y`. `desktop_app.rs`: `desktop_open_routes_to_inspector` (`#[ignore = "desktop"]`, `require_desktop_group` first): the deployed app opened with `lil:open/<ref>` on a fixture workspace shows the asset in the Inspector.
- [ ] **Step 2: Run them.** `cargo nextest run -p lil_qt --retries 0 -E 'test(/^args::/)'`; build; `dev-shell ctest --preset qml -R "^(tst_open_routing|tst_open_from_lilith)$"`. Expected: FAIL.
- [ ] **Step 3: Implement** the routing in `ShellWindow.qml`, the check's reuse, and `OpenFromLilithDialog.qml` (`signal chosen(string refOrPath)`).
- [ ] **Step 4: Run them**, then `^(tst_open_card|tst_home)$`. Expected: PASS. Then the desktop group in the Sandbox runner: `cargo run -q -p lil-cli -- dev desktop-tests` (about 8 minutes; announce). Expected: exit 0.
- [ ] **Step 5: Gate** (about 4 minutes, after the Sandbox run): the Rust flake guard on `test(/^args::/)` (`-p lil_qt`); the QML flake guard on `^(tst_open_routing|tst_open_from_lilith)$`; lint for `lil_qt`; the report command.
- [ ] **Step 6: Commit** `shell: open routing to the browser and Inspector, and Open from LILITH`, then the privacy scan.

### Task 21: Review I — the panel, the round grid, sign-off

**Depends on:** Tasks 9, 10, 13, 16.

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/panels/review/ReviewPanel.qml` (Task 10's placeholder exists at this path; this task writes the real panel over it)
  - `apps/lil-ui-kit/qml/panels/review/RoundGrid.qml`
  - `apps/lil-ui-kit/qml/panels/review/TakeCell.qml`
  - `apps/lil-ui-kit/qml/panels/review/QaChips.qml`
  - `apps/lil-ui-kit/qml/panels/review/AutoPickBanner.qml`
  - `apps/lil-ui-kit/qml/panels/review/SignoffBar.qml`
  - `apps/lil-ui-kit/tests/tst_review.qml`
  - `apps/lil-ui-kit/tests/grab_review_grid.qml`

**Scope.** `panels/review/ReviewPanel.qml` on `AssetDetail`. The Grid view groups takes by round ("Round 2 · 4 takes", P4c-R24), each take with its number, flag, rating and QA chips (P4c-R25); the culling keys with `review_view: "grid"`. The automatic pick's banner gives its reason and the per-take gate results from `signed_off.auto_pick`, with **Override** (`asset.signoff {overrides}`; CORE-052). The bottom bar: the takes chosen (those flagged pick), the bump choice with the resulting version from `next_versions` (`proposed_bump` preselected), "Keep these rounds open" (`keep_runs`, shown as "pinned"), and **Sign off**. An asset with no open round says "Nothing to review. This asset has no open takes." Review follows the browser's active asset. It sets `Selection.scope` to `"active"` in Loupe, Compare and Survey and to `"grid"` in its Grid view (Tasks 22 and 23 keep that up).

**Tests.** With `FakeCore`: rounds and takes from fixtures (with and without `take` fields); each key; sign-off's arguments for one take and for several; `version.exists`; the override; a gone asset; `A11yWalk`; grab `grab_review_grid`.

**Steps**
- [ ] **Step 1: Write the failing tests** in `tst_review.qml`: `test_rounds_and_takes` ("Round 2 · 4 takes"; fixtures with and without `take` fields); `test_qa_chips_from_the_qa_block_by_take_primary` and `test_no_qa_block_no_chips`; one `test_key_<action>` per culling key with `review_view: "grid"`; `test_signoff_arguments_for_one_and_several_takes` (`takes`, `bump`, `keep_runs`); `test_version_exists_text`; `test_override_sends_overrides`; `test_nothing_to_review_text`; `test_follows_the_browsers_active_asset`; `test_show_view` (`showView({ref, view})`); `test_gone_asset`; `test_a11y`.
- [ ] **Step 2: Run them.** Build; `dev-shell ctest --preset qml -R "^tst_review$"`. Expected: FAIL.
- [ ] **Step 3: Implement** the six files; `ReviewPanel` takes `selection` and `shell` and has `function showView(arg, focus)` and `function compareVersions(arg, focus)` (the second filled in by Task 23). QA chips read `run.qa[<take's primary file name>]` (workspace-format's `qa` block is keyed by file name, then check).
- [ ] **Step 4: Run them**, then `dev-shell ctest --preset grabs -R "^grab_review_grid$"`. Expected: PASS.
- [ ] **Step 5: Gate** (about 4 minutes): the QML flake guard on `^tst_review$`; the report command.
- [ ] **Step 6: Commit** `review: the panel, the round grid and sign-off`, then the privacy scan.

### Task 22: Loupe, quick look and `ZoomView`

**Depends on:** Tasks 11, 21.

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/core/ZoomView.qml`
  - `apps/lil-ui-kit/qml/panels/review/LoupeView.qml`
  - `apps/lil-ui-kit/qml/panels/review/Filmstrip.qml`
  - `apps/lil-ui-kit/qml/panels/settings/LoupeQuality.qml`
  - `apps/lil-ui-kit/tests/tst_zoomview.qml`
  - `apps/lil-ui-kit/tests/tst_review_loupe.qml`
  - `apps/lil-ui-kit/tests/grab_review_loupe.qml`
- Modify:
  - `apps/lil-ui-kit/qml/panels/review/ReviewPanel.qml`
  - `apps/lil-ui-kit/qml/panels/browser/QuickLook.qml` (on `ZoomView`)
  - `apps/lil-ui-kit/qml/panels/settings/SettingsPanel.qml`
  - `crates/lil-qt/src/browser_state.rs` (`loupe`, P4c-R27)
  - `crates/lil-qt/src/qt/layout.rs` (`ShellState.loupeQuality(dir)` and `setLoupeQuality(dir, value)`)

**Scope.** `core/ZoomView.qml`: one picture from `ThumbClient` at P4c-R14's sizes; fit and 100%; wheel and pinch zoom about the pointer; drag to pan; keyboard zoom and pan; an exposed view (centre and scale as fractions) that another `ZoomView` can bind to; and an overlay slot in picture coordinates, for note pins. It steps up the large sizes as the zoom needs, and keeps showing the smaller render while a larger one loads. Loupe: one take large, the filmstrip of its round, the keys (`review_view: "loupe"`), left and right to move. The Settings entry of P4c-R27, through `ShellState.loupeQuality(dir)` and `setLoupeQuality(dir, value)`, which change only the `loupe` key of `browser.json` (`setBrowserState` never writes it); Loupe and quick look read it each time they open. An `icon` answer shows the kind's icon with "No preview for this kind of file" (Review Focus 5).

**Tests.** `tst_zoomview.qml`: zoom about a point keeps that point still; pan limits; the sizes asked for; two bound views stay in step, and unlink. `tst_review_loupe.qml`: keys, filmstrip, the icon state; `A11yWalk`; grab `grab_review_loupe`.

**Steps**
- [ ] **Step 1: Write the failing tests.** `tst_zoomview.qml`: `test_zoom_about_a_point_keeps_it_still`; `test_pan_limits`; `test_sizes_asked_are_1024_2048_4096_only` (and the 512 tier × scale under Speed); `test_smaller_render_shows_while_larger_loads`; `test_bound_views_stay_in_step_and_unlink`; `test_overlay_in_picture_coordinates`; `test_keyboard_zoom_and_pan`. `tst_review_loupe.qml`: `test_loupe_keys_send_review_view_loupe`; `test_left_right_move_through_the_filmstrip`; `test_icon_state_text`; `test_sealed_version_shows_its_primary_file`; `test_quality_setting_is_kept`; `test_a11y`.
- [ ] **Step 2: Run them.** Build; `dev-shell ctest --preset qml -R "^(tst_zoomview|tst_review_loupe)$"`. Expected: FAIL.
- [ ] **Step 3: Implement** `ZoomView.qml` (`property string path`, `property real centreX`, `centreY`, `scale`, `property ZoomView follows`, `default property alias overlay`), Loupe, the filmstrip, quick look on `ZoomView`, and the Settings entry (default Quality).
- [ ] **Step 4: Run them**, then `dev-shell ctest --preset grabs -R "^grab_review_loupe$"` and `^(tst_browser|tst_settings)$`. Expected: PASS.
- [ ] **Step 5: Gate** (about 5 minutes): the QML flake guard on `^(tst_zoomview|tst_review_loupe)$`; the report command.
- [ ] **Step 6: Commit** `review: Loupe, quick look and ZoomView`, then the privacy scan.

### Task 23: Compare and Survey

**Depends on:** Task 22.

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/panels/review/CompareView.qml`
  - `apps/lil-ui-kit/qml/panels/review/SurveyView.qml`
  - `apps/lil-ui-kit/tests/tst_review_compare.qml`
  - `apps/lil-ui-kit/tests/tst_review_survey.qml`
  - `apps/lil-ui-kit/tests/grab_review_compare.qml`
  - `apps/lil-ui-kit/tests/grab_review_compare_stacked.qml`
  - `apps/lil-ui-kit/tests/grab_review_survey.qml`
- Modify:
  - `apps/lil-ui-kit/qml/panels/review/ReviewPanel.qml` (`compareVersions`)

**Scope.** Compare (APP-141): two takes in two `ZoomView`s, side by side or stacked by a switch (OD-16); linked zoom and pan with an unlink toggle; Swap; "Next take" into the second slot; the culling keys on the active side (`review_view: "compare"`); sign-off from the bar. With two sealed versions (from the Inspector): "Next version" instead, no culling keys, no sign-off, and "Read-only" shown. Survey (APP-142): up to 9 takes; X rejects the active one and drops it from the view; sign-off from the bar (`review_view: "survey"`). With more than 9, Survey takes the first 9 and says so.

**Tests.** With `FakeCore`: both layouts; link and unlink; swap; next take wraps; the versions mode's missing actions; Survey's drop and its `asset.mark`; `A11yWalk`; grabs `grab_review_compare`, `grab_review_compare_stacked` and `grab_review_survey`.

**Steps**
- [ ] **Step 1: Write the failing tests.** `tst_review_compare.qml`: `test_side_by_side_and_stacked`; `test_link_and_unlink`; `test_swap`; `test_next_take_wraps`; `test_keys_on_the_active_side_send_review_view_compare`; `test_versions_mode_has_no_culling_or_signoff_and_reads_read_only`; `test_a11y`. `tst_review_survey.qml`: `test_up_to_9_and_says_so_past_9`; `test_x_rejects_and_drops_the_active_take` (`asset.mark {review_view: "survey"}`); `test_signoff_from_the_bar`; `test_a11y`.
- [ ] **Step 2: Run them.** Build; `dev-shell ctest --preset qml -R "^(tst_review_compare|tst_review_survey)$"`. Expected: FAIL.
- [ ] **Step 3: Implement** both views and `ReviewPanel.compareVersions(arg, focus)`.
- [ ] **Step 4: Run them**, then `dev-shell ctest --preset grabs -R "^(grab_review_compare|grab_review_compare_stacked|grab_review_survey)$"`. Expected: PASS.
- [ ] **Step 5: Gate** (about 5 minutes): the QML flake guard on `^(tst_review_compare|tst_review_survey)$`; the report command.
- [ ] **Step 6: Commit** `review: Compare and Survey`, then the privacy scan.

### Task 24: Region notes in Review and the Inspector (APP-165)

**Depends on:** Tasks 8, 18, 19 (both add a tab to `InspectorPanel.qml`), 22, 23.

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/core/NotePins.qml`
  - `apps/lil-ui-kit/qml/panels/review/NoteEditor.qml`
  - `apps/lil-ui-kit/qml/panels/inspector/NotesTab.qml`
  - `crates/lil-qt/src/notes_text.rs`
  - `apps/lil-ui-kit/tests/tst_notes.qml`
  - `apps/lil-ui-kit/tests/grab_notes_loupe.qml`
  - `apps/lil-ui-kit/tests/grab_inspector_notes.qml`
- Modify:
  - `crates/lil-qt/src/lib.rs` (`pub mod notes_text;`)
  - `crates/lil-qt/src/qt/asset_detail.rs` (`copyNotesText()`)
  - `apps/lil-ui-kit/qml/panels/review/LoupeView.qml`
  - `apps/lil-ui-kit/qml/panels/review/CompareView.qml`
  - `apps/lil-ui-kit/qml/panels/inspector/InspectorPanel.qml`

**Scope.** `core/NotePins.qml` in `ZoomView`'s overlay, in Loupe and Compare: numbered circles, filled for open and hollow for resolved, in `accent` for yours and `warning` for an agent's; a rectangle as a thin outline with its number on the corner; hover shows the text and the author (P4c-R9); a click selects the note in the Inspector. `A` starts a note: click for a point or drag for a rectangle, type, Enter saves (`note.add`), Esc cancels. `Shift+A` hides and shows the note pins. Both work on sealed versions (P4c-R8). The Inspector's Notes tab: number, text, author, state, "from v1.3.0" on a carried-forward note, the Open, Resolved and All filter, and resolve, reopen, edit, delete and "Show on the picture", all from the keyboard. The tile's open-notes badge and the "Has open notes" facet are Tasks 14's and 15's; this task checks that both follow `notes_changed`. **Copy open notes as instructions** takes the asset's counted open notes, grouped by the version or take they are on: a numbered list, each note's region in words and numbers (P4c-R28; a Rust function in `crates/lil-qt/src/notes_text.rs`), agents' notes marked "(note by <name>)" (OD-21), put on the clipboard as plain text.

**Tests.** Rust: the region words for points and rectangles in every cell and on cell borders; the copied text for a fixture with your notes, an agent's note and a carried-forward one. QML with `FakeCore`: add a point and a rectangle; cancel; the calls and their errors (`note.limit`, `caller.not_allowed`, `note.unknown`); the note pins follow zoom and pan; hide and show; the list's actions; `notes_changed` updates the pins, the list and the badge; typing a note fires no key (Review Focus 2); hostile text (Review Focus 3); `A11yWalk`; grabs `grab_notes_loupe` and `grab_inspector_notes`.

**Steps**
- [ ] **Step 1: Write the failing Rust tests** in `notes_text.rs`: `region_words_for_points_in_every_cell`; `region_words_on_cell_borders` (exactly 1/3 and 2/3 fall in one named cell, the same every time); `a_rectangle_is_named_by_its_centre`; `copied_text_numbers_open_notes_and_marks_agents` (your note plain, an agent's ending "(note by <name>)", a carried-forward one included, resolved ones left out).
- [ ] **Step 2: Write the failing QML tests** in `tst_notes.qml`: `test_a_then_click_adds_a_point`; `test_a_then_drag_adds_a_rectangle`; `test_escape_cancels`; `test_errors_limit_not_allowed_unknown`; `test_pins_follow_zoom_and_pan`; `test_shift_a_hides_and_shows`; `test_a_works_on_a_sealed_version`; `test_list_actions_from_the_keyboard` (resolve, reopen, edit, delete, "Show on the picture"); `test_notes_changed_updates_pins_list_and_badge`; `test_typing_a_note_fires_no_key`; `test_hostile_note_text`; `test_copy_open_notes_as_instructions`; `test_a11y`.
- [ ] **Step 3: Run them.** `cargo nextest run -p lil_qt --retries 0 -E 'test(/^notes_text::/)'`; build; `dev-shell ctest --preset qml -R "^tst_notes$"`. Expected: FAIL.
- [ ] **Step 4: Implement.** `pub fn region_words(region: Option<&Region>) -> String` (`Region` is Task 13's `asset_detail::Region`) and `pub fn instructions_text(notes: &[(Target, ShownNote)]) -> String` (fed by Task 13's `Detail::open_counted_notes`) in `notes_text.rs`; `AssetDetail.copyNotesText()`; `NotePins.qml`, `NoteEditor.qml` and `NotesTab.qml`; the plain-text copy through a hidden `TextEdit`, as `OpenedCard.qml` does.
- [ ] **Step 5: Run them**, then `dev-shell ctest --preset grabs -R "^(grab_notes_loupe|grab_inspector_notes)$"` and `^(tst_review_loupe|tst_inspector|tst_browser)$`. Expected: PASS.
- [ ] **Step 6: Gate** (about 5 minutes): the Rust flake guard on `test(/^notes_text::/)` (`-p lil_qt`); the QML flake guard on `^tst_notes$`; lint for `lil_qt`; the report command.
- [ ] **Step 7: Commit** `review: region notes in Review and the Inspector (APP-165)`, then the privacy scan.

### Task 25: Copy and drag-out (APP-068–070, ARCH-043)

**Depends on:** Tasks 14, 16 and 19 (`InspectorActions.qml`). Adversarial review.

**Files:**
- Create:
  - `apps/lil-qt-shim/src/ClipboardBridge.h`
  - `apps/lil-qt-shim/src/ClipboardBridge.cpp` (in `lil-qt-shim-qml`, module `Lilith.Shim`, as `LayoutBridge`)
  - `crates/lil-qt/src/exports.rs`
  - `crates/lil-qt/src/qt/exports_bridge.rs`
  - `apps/lil-ui-kit/tests/tst_clipboard.qml`
- Modify:
  - `apps/lil-qt-shim/CMakeLists.txt` (`target_sources(lil-qt-shim-qml …)`)
  - `crates/lil-qt/src/lib.rs`
  - `crates/lil-qt/src/qt/mod.rs`
  - `crates/lil-qt/build.rs` (`.file("src/qt/exports_bridge.rs")`)
  - `apps/lil-ui-kit/qml/panels/browser/AssetMenu.qml` (Copy and Copy reference)
  - `apps/lil-ui-kit/qml/panels/browser/AssetGrid.qml` (drag)
  - `apps/lil-ui-kit/qml/panels/inspector/InspectorActions.qml`
  - `apps/lil-ui-kit/qml/shell/ShellWindow.qml` (the export cache's clean-up at start)
  - `apps/lil-qt-shim/include/lilshim/StallWatchdog.h` and `apps/lil-qt-shim/src/StallWatchdog.cpp` (a pause and a resume, only if S0.5 says the drag needs them)
  - `crates/lil-qt/tests/desktop_app.rs` (`desktop_copy_pastes_png`, `desktop_drag_copies_file`)

**Scope.** Shim `ClipboardBridge` (C++): it builds the MIME data by the roadmap's recipe (the exact PNG bytes under the Windows "PNG" format, a bitmap, a file URL produced lazily, `application/x-lilith-ref`, no text), sets the clipboard, and runs a Copy-only drag (`QDrag::exec(Qt::CopyAction, Qt::CopyAction)`, deleting the `QDrag`). If Task 0's S0.5 shows the watchdog logging the drag's modal loop as a stall, this task adds `lilshim::pauseStallWatchdog()` and `resumeStallWatchdog()`, with a test that a paused stretch isn't counted, and calls them around `exec`; nothing else pauses the watchdog (P4c-R19). Rust `crates/lil-qt/src/exports.rs`: the ref payload, what each kind of file offers (P4c-R35), and the export cache of P4c-R19 with `materialize`, which the shim's `retrieveData` calls through the bridge when a program asks for the file URL (never a workspace path, not read-only, an eviction that spares what is on the clipboard or in a drag; a file over 64 MiB copied at once, off the GUI thread). **Copy** and drag work for a sealed version's primary file; a take, an asset with nothing sealed, and a cloud-only file say why not. **Copy reference** puts the ref on the clipboard as text. APP-032: the shim handles bytes only; every payload is built in Rust.

**Tests.** Rust: the payload; cache naming, eviction and the in-use guard; the copy isn't read-only and isn't under the workspace. Offscreen: the MIME data's formats, and that no text format is offered. Desktop group, in the Sandbox runner: `desktop_copy_pastes_png` and `desktop_drag_copies_file` check the real clipboard formats, and that a drag to a folder copies and never moves. If the Sandbox can't deliver a synthetic drag, `desktop_drag_copies_file` stays ignored with that reason, the offscreen test carries the Copy-only check (the bridge records the actions it passes to `exec`, read back through `lastDragActions()` from a call that builds the drag without running it, since `exec` would wait on the offscreen platform), and the owner is asked before the protected host set (`crates/lil-cli/src/dev/desktop_tests.rs`) changes.

**Steps**
- [ ] **Step 1: Write the failing Rust tests** in `exports.rs`: `the_ref_payload_is_utf8_json_refs` (`{refs: [{ref, type, version, thumb?}]}`); `export_paths_are_exports_sha256_name`; `entries_older_than_7_days_are_evicted`; `an_entry_in_use_is_never_evicted`; `an_export_is_not_read_only_and_not_under_the_workspace`; `why_not_for_a_take_nothing_sealed_and_cloud_only`; `formats_by_kind_follow_p4c_r35` (a PNG: four; a JPEG: no "PNG" bytes; a model: the ref and the file URL); `materialize_copies_once_and_reuses_the_entry`; `files_over_64_mib_are_copied_eagerly` (`eager(len)`).
- [ ] **Step 2: Write the failing offscreen and desktop tests.** `tst_clipboard.qml`: `test_formats_follow_the_recipe` (the PNG format, a bitmap, the file URL format and `application/x-lilith-ref`, read back from the bridge's `formats()`); `test_no_text_format`; `test_copy_waits_for_the_large_render`; `test_an_icon_answer_offers_no_bitmap`; `test_drag_actions_are_copy_only` (`lastDragActions()`, without running the drag); `test_copy_reference_is_text`; `test_disabled_with_reasons`. `desktop_app.rs`: `desktop_copy_pastes_png` and `desktop_drag_copies_file` (`#[ignore = "desktop"]`, `require_desktop_group` first).
- [ ] **Step 3: Run them.** `cargo nextest run -p lil_qt --retries 0 -E 'test(/^exports::/)'`; build; `dev-shell ctest --preset qml -R "^tst_clipboard$"`. Expected: FAIL.
- [ ] **Step 4: Implement.** `exports.rs`: `pub fn ref_payload(refs: &[RefItem]) -> Vec<u8>`, `pub fn export_path(root: &Path, sha256: &str, name: &str) -> PathBuf`, `pub fn evict(root: &Path, now: SystemTime, in_use: &[PathBuf]) -> io::Result<usize>`, `pub fn materialize(src: &Path, root: &Path, sha256: &str, name: &str) -> io::Result<PathBuf>`, `pub fn offers(media_kind: &str, is_png: bool) -> Offers`, `pub fn eager(len: u64) -> bool`; the `Exports` bridge; `ClipboardBridge` (`Q_INVOKABLE void copy(const QVariantMap &payload)`, `Q_INVOKABLE void drag(const QVariantMap &payload, QObject *source)`, `Q_INVOKABLE QStringList formats() const`, `Q_INVOKABLE int lastDragActions() const`), with the pause around `exec` if S0.5 said so.
- [ ] **Step 5: Run them.** Expected: PASS. Then the desktop group in the Sandbox runner: `cargo run -q -p lil-cli -- dev desktop-tests` (about 8 minutes; announce). Expected: exit 0.
- [ ] **Step 6: Gate** (about 4 minutes, after the Sandbox run): the Rust flake guard on `test(/^exports::/)` (`-p lil_qt`); the QML flake guard on `^tst_clipboard$`; lint for `lil_qt`; the report command.
- [ ] **Step 7: Commit** `app: copy and drag-out of sealed files (APP-068 to APP-070)`, then the privacy scan.

### Task 26: The Libraries panel (APP-078)

**Depends on:** Tasks 9, 10.

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/panels/libraries/LibrariesPanel.qml` (Task 10's placeholder exists at this path; this task writes the real panel over it)
  - `apps/lil-ui-kit/qml/panels/libraries/ResourceList.qml`
  - `apps/lil-ui-kit/qml/panels/libraries/ResourceView.qml`
  - `apps/lil-ui-kit/tests/tst_libraries.qml`
  - `apps/lil-ui-kit/tests/grab_libraries.qml`

**Scope.** `panels/libraries/LibrariesPanel.qml` (P4c-R21): kinds on the left with counts; the kind's resources with scope (workspace or personal), name and updated time; the selected resource's `data` as read-only formatted text; Rename (`resource.save`), Delete (`resource.delete`, a destructive call with its confirmation) and "Show in Explorer". It follows the `resources` topic, and shows personal resources when no workspace is open.

**Tests.** With `FakeCore`: the list by kind and scope; the calls; `resource.ambiguous_scope`; the no-workspace state; events; `A11yWalk`; grab `grab_libraries`.

**Steps**
- [ ] **Step 1: Write the failing tests** in `tst_libraries.qml`: `test_kinds_with_counts`; `test_resources_by_kind_and_scope`; `test_data_is_read_only_formatted_text`; `test_rename_calls_resource_save`; `test_delete_goes_through_its_confirmation`; `test_ambiguous_scope_text`; `test_no_workspace_shows_personal`; `test_resources_events_update_the_list`; `test_hostile_names`; `test_a11y`.
- [ ] **Step 2: Run them.** Build; `dev-shell ctest --preset qml -R "^tst_libraries$"`. Expected: FAIL.
- [ ] **Step 3: Implement** the three files.
- [ ] **Step 4: Run them**, then `dev-shell ctest --preset grabs -R "^grab_libraries$"`. Expected: PASS.
- [ ] **Step 5: Gate** (about 4 minutes): the QML flake guard on `^tst_libraries$`; the report command.
- [ ] **Step 6: Commit** `libraries: the generic Libraries panel (APP-078)`, then the privacy scan.

### Task 27: Jobs — filters, "Clear inactive", batches, energy

**Depends on:** Tasks 1, 9 and 10 (the `stateDir` its panel receives; it also changes `layout.rs`).

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/panels/jobs/JobFilters.qml`
  - `apps/lil-ui-kit/qml/panels/jobs/BatchHeader.qml`
  - `crates/lil-qt/src/jobs_state.rs` (`jobs.json`)
  - `apps/lil-ui-kit/tests/tst_jobs_filters.qml`
  - `apps/lil-ui-kit/tests/grab_jobs_filters.qml`
- Modify:
  - `apps/lil-ui-kit/qml/panels/jobs/JobsPanel.qml`
  - `apps/lil-ui-kit/qml/panels/jobs/JobRow.qml`
  - `crates/lil-qt/src/lib.rs`
  - `crates/lil-qt/src/qt/layout.rs` (`ShellState.clearedBefore(dir, ws)` and `setClearedBefore(dir, ws, utc)`, the state folder first)

**Scope.** In `JobsPanel`: filters for status, kind and who started it (`origin`), sent as `jobs.list` arguments and applied to events in QML; the Finished list through `status: "finished"`, with a line that says when more finished jobs exist than it has loaded (JB-04); **Clear inactive** (P4c-R22), with "Show cleared"; a batch's jobs grouped under one header by `batch_id`, with its count and a cancel for the batch; "Reused from cache" for `all_cached`; and each Finished row's energy from `telemetry.jobs {job_ids}` for the rows in view, beyond the newest five (HW-03c, APP-131).

**Tests.** With `FakeCore`: the arguments each filter sends; an event that doesn't match the filter isn't shown; clear and "Show cleared" survive the panel being reloaded; batch grouping with a job arriving late; energy asked once per visible row; plan 4a's Jobs tests pass unchanged; grab `grab_jobs_filters`.

**Steps**
- [ ] **Step 1: Write the failing tests.** Rust in `jobs_state.rs`: `jobs_json_round_trips_per_workspace`; `an_unknown_version_is_set_aside`. QML `tst_jobs_filters.qml`: `test_filter_arguments` (`status`, `kind`, `origin` in `jobs.list`); `test_finished_uses_status_finished`; `test_finished_says_when_more_exist`; `test_unmatched_event_not_shown`; `test_clear_inactive_and_show_cleared_survive_reload`; `test_batch_grouping_with_a_late_job` and `test_batch_cancel` (`job.cancel {batch_id}`); `test_reused_from_cache`; `test_energy_asked_once_per_visible_row` (`telemetry.jobs {job_ids}`); `test_a11y`.
- [ ] **Step 2: Run them.** `cargo nextest run -p lil_qt --retries 0 -E 'test(/^jobs_state::/)'`; build; `dev-shell ctest --preset qml -R "^tst_jobs_filters$"`. Expected: FAIL.
- [ ] **Step 3: Implement** `jobs_state.rs` (`pub fn cleared_before(dir: &Path, ws: &str) -> Option<String>`, `pub fn set_cleared_before(dir: &Path, ws: &str, utc: &str) -> io::Result<()>`), the two invokables and the panel changes.
- [ ] **Step 4: Run them**, then plan 4a's `^tst_jobs_panel$` unchanged and `dev-shell ctest --preset grabs -R "^(grab_jobs|grab_jobs_filters)$"`. Expected: PASS.
- [ ] **Step 5: Gate** (about 4 minutes): the Rust flake guard on `test(/^jobs_state::/)` (`-p lil_qt`); the QML flake guard on `^tst_jobs_filters$`; lint for `lil_qt`; the report command.
- [ ] **Step 6: Commit** `jobs: filters, Clear inactive, batches and energy`, then the privacy scan.

### Task 28: Hardware and Home carries

**Depends on:** Task 9 (the build lists).

**Files:**
- Create:
  - `apps/lil-ui-kit/qml/panels/hardware/MemoryCard.qml`
  - `apps/lil-ui-kit/qml/panels/hardware/EngineLoadStrip.qml`
  - `apps/lil-ui-kit/tests/grab_hardware_memory.qml`
  - `apps/lil-ui-kit/tests/grab_home_planned.qml`
- Modify:
  - `apps/lil-ui-kit/qml/panels/hardware/HardwarePanel.qml`
  - `apps/lil-ui-kit/qml/panels/hardware/AlertsStrip.qml`
  - `apps/lil-ui-kit/qml/panels/home/StatusCounts.qml` (the `planned` bucket; each bucket a link)
  - `apps/lil-ui-kit/qml/panels/home/HomePanel.qml`
  - `apps/lil-ui-kit/tests/tst_hardware.qml`
  - `apps/lil-ui-kit/tests/tst_home.qml`

**Scope.** Hardware (APP-127, APP-132): dedicated and shared GPU memory; the per-engine load strip with the headline's source ("busiest engine" or "NVML"); and the "Spilling to system RAM" alert with its job and how far above idle it is, hidden when the counters can't be read. Home (APP-111): the `planned` bucket in assets by status; each bucket opens the browser on that status filter.

**Tests.** With `FakeCore`: snapshots with and without `memory` and `engines`; the alert's raise and clear from events; the bucket's count and its link; the existing panel tests pass; grabs `grab_hardware_memory` and `grab_home_planned`.

**Steps**
- [ ] **Step 1: Write the failing tests.** `tst_hardware.qml` gains `test_memory_with_and_without_counters`, `test_engine_strip_and_headline_source`, `test_spill_alert_raise_and_clear` (`gpu_spill` events: job and MiB above idle; hidden when `memory` is null). `tst_home.qml` gains `test_planned_bucket_count` and `test_bucket_opens_the_browser_on_its_status` (`shell.openPanelOn("browser", "setFilter", {field: "status", value}, true)`, checked with a stub `shell` that records the call, so the test needs no browser dock). Grabs: `grab_hardware_memory.qml`, `grab_home_planned.qml`.
- [ ] **Step 2: Run them.** Build; `dev-shell ctest --preset qml -R "^(tst_hardware|tst_home)$"`. Expected: FAIL.
- [ ] **Step 3: Implement** the two Hardware files and the panel changes, and the `planned` bucket with its links.
- [ ] **Step 4: Run them**, then `dev-shell ctest --preset grabs -R "^(grab_hardware|grab_hardware_memory|grab_home|grab_home_planned)$"`. Expected: PASS.
- [ ] **Step 5: Gate** (about 4 minutes): the QML flake guard on `^(tst_hardware|tst_home)$`; the report command.
- [ ] **Step 6: Commit** `hardware and home: memory, engine load, the spill alert and the planned bucket`, then the privacy scan.

### Task 29: Close-out — copy pass, docs, the owner's look

**Depends on:** every task above.

**Files:**
- Create:
  - `apps/lil-ui-kit/tests/tst_copy_terms.qml`
  - `tools/sandbox/browser-check.ps1`
- Modify:
  - QML files the copy pass corrects (under `apps/lil-ui-kit/qml/`)
  - `docs/superpowers/specs/2026-10-12-lilith-design.md` (Appendix H's "Changed after plan 4b" folded in; the two "never replaces" sentences)
  - `docs/superpowers/plans/2026-10-12-roadmap.md` (row 4c done; carries closed or moved)
  - `README.md` (the panel list)

**Scope.** A copy pass over every panel for APP-163 and APP-164 (no "candidate" in anything a user reads; the window title rule) and the glossary's terms, with a test that scans the kit's QML strings for the avoided words. Fold Appendix H's "Changed after plan 4b" bullet into its own bullets and correct the two "never replaces" sentences (P4c-R11). Roadmap: row 4c done, and its carries closed or moved, with reasons. README's panel list. The spec, roadmap and README edits go in their own docs-only PR, first (QA-029); the copy pass and the check follow in a second. `tools/sandbox/browser-check.ps1`: under the hands-off pop-up, start the deployed app on a fixture workspace, open each new panel and save grabs. The grabs go to the owner on one page for a look (taste only). Full `lil dev spec-tests` once.

**Tests.** The copy scan; `lil dev spec-report` with 0 dangling; the sandbox check's grabs exist and aren't one flat colour.

**Steps**
- [ ] **Step 1: Write the failing copy scan** `tst_copy_terms.qml`: every user-facing string in the kit's QML (`text:`, `title:`, `Accessible.name:`, `Accessible.description:`) is free of the glossary's avoided words ("candidate", "approval", "pin" alone for a note pin, "downloads", "staging"), with a short allow list for code identifiers. Run `dev-shell ctest --preset qml -R "^tst_copy_terms$"`. Expected: FAIL where the copy needs work.
- [ ] **Step 2: The docs change first**, as its own PR (QA-029): the spec (P4c-R11), the roadmap and the README, with the report command. Then correct the copy and run the scan. Expected: PASS; 1082 rules, 0 dangling.
- [ ] **Step 3: Write `tools/sandbox/browser-check.ps1`** after `home-check.ps1`'s pattern (`-DryRun`; a test channel under a temporary root; the hands-off pop-up first): open the Asset browser, Inspector, Review and Libraries on a fixture workspace and save one grab each. Run `-DryRun`. Expected: exit 0, nothing started.
- [ ] **Step 4: The real check** (a hands-off stretch, about 5 minutes; announce): `pwsh -NoProfile -File tools/sandbox/browser-check.ps1`. Expected: four grabs, none one flat colour. Put the task grabs and these on one page for the owner's look (taste only).
- [ ] **Step 5: The whole spec tests**: `cargo run -q -p lil-cli -- dev spec-tests` (may take more than 5 minutes; announce). Expected: exit 0.
- [ ] **Step 6: Gate** (about 3 minutes): the QML flake guard on `^tst_copy_terms$`; the report command.
- [ ] **Step 7: Commit** the docs change as `docs: plan 4c close-out (spec, roadmap, README)` on its own branch, and the rest as `plan 4c close-out: copy pass and the owner's look`; the privacy scan after each.

## Not in this plan

- Rename and move (CORE-153): plan 4d, with the items plan 4b parked for it (`check_locks` on a folder renamed outside the suite; pinning tests for the watcher's guard, the doctor's unreadable-`project.yaml` branch and the seal's busy case).
- "Place / use as input" (P4c-R20), "Edit → new working document" (P4c-R26), paste-in, drag-in and live links: plan 5.
- Kind-specific Library editors (P4c-R21), the Assistant panel, recipe search (IMG-163), and Recall and "Use as reference" on a take: plan 6a and the studios.
- Compare's wipe and pixel difference (APP-158), a graph view of uses, a columns view: later.
- Freehand note regions, and notes read directly by repair and partial regeneration: later (CORE-180, APP-165).

## Execution notes

- **Per-task gate**, run at the end of every task before its commit: the task's targeted Rust tests; the flake guard (10 runs, no retry) on its new tests; `cargo clippy -p <crate> --all-targets -- -D warnings` and `cargo fmt -p <crate> --check` for each crate touched; for GUI tasks `cmake --build --preset dev` and the task's `qml` and `grabs` tests; `cargo run -q -p lil-cli -- dev spec-report` (0 dangling); and `cargo run -q -p lil-cli -- dev privacy-scan --tree HEAD` after the commit. `lil dev spec-tests` runs once in each task that adds a spec test or removes `expected-fail.toml` entries, not otherwise.
- **Commits.** Every commit message ends with the trailer `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Commit and rebase with `TZ=UTC`; never set `TZ` for a test run.
- **Worktrees.** One worktree and one branch per task (`p4c-task<N>`), from `main`; no stacked branches; no `git stash` (temporary commits instead); at most four task worktrees at once.
- **Shared files.** After Task 9 the build lists aren't among them (P4c-R33), and after Task 10 `Panels.js` isn't. These are still touched by several tasks; a branch rebased on `main` recomputes them, never merges them by hand: `apps/lil-ui-kit/tests/FakeCore.qml`, `apps/lil-ui-kit/tests/CoreShapes.js`, `apps/lil-ui-kit/qml/shell/ShellWindow.qml`, `crates/lil-qt/build.rs`, `crates/lil-qt/src/lib.rs`, `crates/lil-qt/src/qt/mod.rs`, `crates/lil-qt/src/qt/core_link.h` and `core_link.cpp`, `crates/lil-qt/src/qt/layout.rs`, `crates/lil-core/src/tools/asset_tools.rs`, `crates/lil-core/src/pipeline/signoff.rs`, `crates/lil-core/src/tools/tests.rs`, `crates/lil-spec-tests/expected-fail.toml`, `apps/lil-ui-kit/qml/panels/home/HomePanel.qml`, `crates/lil-qt/tests/desktop_app.rs`.
- **Review on every task:** a task review (spec compliance and code quality) by a fresh reviewer, an independent audit of the PR, and for GUI tasks a look at every grab. Adversarial review where marked (Tasks 3, 5, 7, 12 and 25).
- **Spec tests** (QA-017, QA-018; P4c-R39): Task 2's author reads only the spec (Appendices D, H and J), Global Constraints and the Interfaces blocks, and every test compiles against today's surfaces. Later tasks only remove `expected-fail.toml` entries; none edits a spec test except Task 6's protected one value.
- **Merges** are the owner's (`lil dev merge-flow`); a batch may hold several PRs when they share no file; two PRs that change one file go in different batches, the later one rebased after the first is on `main`. A task adds its own grab file instead of extending another task's, so parallel tasks don't meet in one.
- **Hands-off stretches and the Sandbox:** Task 0's S0.5 and Task 29's sandbox check run only under `tools/sandbox/hands-off.ps1`, announced first. The desktop-group tests of Tasks 20 and 25 run in the Windows Sandbox runner (`lil dev desktop-tests`), announced first for their time.
