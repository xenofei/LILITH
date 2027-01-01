# Plan FP — First Pictures Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** You type a prompt in a Generate panel, a local model draws some quick pictures, they open in Review, and the one you pick can be finished more slowly and larger.

**Architecture:** A new core module `image` holds the profiles, the adapter, the jobs and the three tools. It uses the ComfyUI client, the job queue and the candidate runs that exist; none of those uses it. One job sends one ComfyUI prompt that draws all the pictures of a request, and records them as one candidate run. The panel is one new entry in the panel list and one folder.

**Tech Stack:** Rust 1.99.0 (MSVC), edition 2024; Qt 6.12.1, cxx-qt 0.10.0; ComfyUI 0.42.1 today, 0.49.3 with frontend 1.61.21 after Task 7.

**Spec:** `docs/superpowers/specs/2026-10-12-lilith-design.md`. Rules built or changed: IMG-189, IMG-097, IMG-099 to IMG-102, IMG-104, IMG-106, IMG-127, IMG-129, IMG-140, IMG-142, IMG-187, AI-257, AI-259, ARCH-065, CORE-130, CORE-146, CORE-164, CORE-174, Appendices F, G and H.

**Execution method:** subagent-driven: a fresh implementer per task, a task review, one integration branch (`plan-fp`), one PR for the plan.

## Global Constraints

- **Not in this plan:** canvas, masks, live mode, judges, `qa.run`, a Download button, a list of add-ons to edit, the cost chip, a pose, a face step, hosted models. `job.estimate` works for the new tools; the panel shows no cost.
- **The comparison ends in a report.** No default changes, and no other model is built, before the owner has read the report and decided (Task 8).
- **A move is only a move** (the first commits of Tasks 2 to 4), proven as in plan RF: equal sorted test names, equal sorted lines except `use`, `mod`, `pub(super)`, `pub use`, module docs and rustfmt's wraps, equal rule citations, equal counts of `#[ignore]`, `#[allow]` and `#[expect]`.
- **`crates/lil-core/src/jobs/runner.rs` stays as it is,** but for one word: Task 4 makes `flags` visible to its parent module. If a task seems to need more, stop and report.
- **A prompt is private.** It stands in the request, the job's arguments, the graph sent to ComfyUI, the picture files in the workspace (ComfyUI writes the graph into them, and recall reads it), the manifest and the recipe, and nowhere else: not in a log line, an event, a finding, an error message, a folder name or the diagnostics bundle.
- **Spec before code** (QA-029): Task 1 lands first. A task that finds the spec wrong reports it.
- **Protected paths** are changed only where a task names them. `crates/lil-spec-tests` isn't changed by an implementer.
- **Commands:** `CARGO_BUILD_JOBS=4`, never `--workspace`; only the tests of the files touched, with `cargo nextest run -p <crate> -E 'binary(<file>)'`; CMake and CTest through `tools/dev-shell.ps1`; commits with `TZ=UTC`; no `git stash`.
- **The app's real window and the real ComfyUI** are never started by a task, except in Tasks 7, 8 and 15 at a time agreed with the owner. Every other test uses the fake ComfyUI.
- **Nothing personal and no private label** in any file or commit: no names, emails, local user paths, hardware, UTC offsets, review or ledger ids. The names of add-ons that somebody uses stay out too.
- **File standard:** each report confirms a review of every created and changed file for size, mixed purposes, repetition and place, and justifies any exception. A new file aims at under 400 lines without tests.

## Owner decisions recorded for this plan

- (2026-12-24) One Generate panel first: prompt, size, seed, count and model; the results are a candidate run that opens in Review; the canvas parts join the same panel later.
- (2026-12-24) The best local model for each job is found by a comparison on this PC with a blind pick (AI-259). The ComfyUI move goes with this plan.
- (2026-12-30) Anima is the starting model. If another model does better, the findings are reported before anything changes.
- (2026-12-30) One default model. The model list says which model did best for places and which for objects.
- (2026-12-30) "Finish" belongs to this plan: quick drafts first, a slower finish on the one you pick. The face step comes later.
- (2026-12-30) A large source file is split by the first plan that changes it.

## Waits for the owner

Nothing below starts before a yes. The other tasks don't wait for it.

- How ComfyUI gets to 0.49.3, the files to download and copy, and whether the move is part of this plan's PR (Task 7). Without a yes to the last point, Task 7 leaves this plan, and Tasks 8 and 15 run on the ComfyUI in use then.
- The licence of FLUX 3 Image Klein, which its owner's page asks a person to accept (Task 8). Without it, that model is left out of the comparison.
- The time for which the graphics card is needed (Tasks 7, 8 and 15).

## Rulings

- **PFP-R1** One request is one job, and one job is one ComfyUI prompt. Its graph holds one branch for each picture, with its own seed, behind shared loaders and texts. ComfyUI finishes and saves a branch before it starts the next (`ux_friendly_pick_node`, the same in 0.42.1 and 0.49.3). Which branch comes first isn't promised, so nothing may depend on it: a picture is matched to its seed by its node. So the queue, the pause, the retries, a lost engine and a restart work as they do for `comfy.prompt`; several prompts in one job would have needed each of them a second time.
- **PFP-R2** Pictures that are made are kept. When you cancel, or the prompt fails for good, after the attempt that is running has saved at least one picture, the job ends as done with what it has: its result says how many were asked for, how many were made, and why it stopped. ComfyUI's history keeps the outputs of a stopped prompt. With no picture made, the job ends as cancelled or failed, as every job does. A failure is retried first as today, and its error is kept among the recent errors like that of a failed job. The exception is a lost engine: the job is interrupted as today, what was saved is listed as orphans, and no run is recorded. Pictures of the last attempt that no run holds are never removed, whatever ended the job: they are orphans, at the latest when the workspace opens next (Task 12b).
- **PFP-R3** A job that only gives way to other work keeps nothing and starts again later from its first picture, with the same seeds. After a restart of the core it is interrupted, as every local job is, and offers Retry. Retry sends the same request again: `random` then draws new seeds, `fixed` gives the same pictures.
- **PFP-R4** All seeds are fixed when the request is accepted and stand in the job's arguments: `random` draws one for each picture, `fixed` counts up from the given one. A seed is at most 2^53 − 1, because the panel reads numbers as JavaScript does and would change a larger one.
- **PFP-R5** A run is recorded at the end, not picture by picture. The panel shows the progress and ComfyUI's preview until then.
- **PFP-R6** A new asset is named after the moment in UTC with four random hex digits, `img_<yyyymmdd>_<hhmm>_<xxxx>`, so two requests in one minute never share a name. Words of the prompt never become a folder name.
- **PFP-R7** `image` is a module of its own that registers its tools itself, as `engines` does. `tools`, `jobs`, `engines`, `pipeline` and `diagnostics` never name it. It may name `resources`, for the profiles: the second module besides `server` that does.
- **PFP-R8** There is one adapter, so there is no adapter trait: a function chooses by the profile's `adapter`. The second adapter brings the trait if it needs one.
- **PFP-R9** A shipped profile is compiled into the core and is the lowest layer: a workspace's profile with the same id wins, then a personal one. It is listed as `shipped` and can't be saved over or deleted.
- **PFP-R10** A shipped profile names no add-ons. A personal profile can carry some, with their strengths; the panel then says how many are on.
- **PFP-R11** A profile's file is found by size first and by hash second. A read call never hashes: a file of the right size whose hash isn't known yet is `unchecked`. The job hashes it before the first picture, and the inventory's cache keeps the result.
- **PFP-R12** The recipe keeps the profile's id and content hash, the adapter's version, the model hashes, the environment and every value that went into the graph (IMG-140), so the graph can be built again. The graph isn't kept a second time. Recipes stand in the manifest until plan 6a moves the runs into files of their own.
- **PFP-R13** A finish is a new round of the same asset. Its recipe names the draft by its candidate ref and hash, for provenance only (CORE-031); it isn't an input that has to exist later, since the recipe holds all that redraws it.
- **PFP-R14** A wrong size is refused with the nearest size that works. The panel corrects it before it sends.
- **PFP-R15** Model folders outside `<root>\models` are read from the file ComfyUI reads (`extra_model_paths.yaml` and `--extra-model-paths-config`), brought forward from plan 6a: several copies of ComfyUI can share one set of models that way. ComfyUI's own list of folders is an internal route without a promise.
- **PFP-R16** The tested ComfyUI is written down in `tools/pins/comfyui.toml`, as restic's is. A test compares it with the version of the recorded shapes, so one can't move without the other.
- **PFP-R17** The ComfyUI move is treated as the major lane's (QA-102, QA-103), although nothing the suite uses breaks: this plan is the plan that lane asks for, Task 7 writes its design note, and the PR names the lane.
- **PFP-R18** The client keeps its present routes. 0.49.3 still serves them all; the change to `/api/` belongs to the move to 0.50 or later, which reports the old ones as outdated.
- **PFP-R19** The panel gets no key of its own. Ctrl+G is the canvas's "group" (IMG-008), and Ctrl+0 to Ctrl+9 are taken.
- **PFP-R20** Two adapters need no trait either: each of the three functions chooses by name, and what both graphs share (a graph as it grows, the add-ons, the files' names) is one helper beside them. Anima's graphs don't change, so its adapter's version stays.
- **PFP-R21** Qwen's adapter draws the graph that was compared: its own text node, its own schedule as numbers, one guider. It leaves out the cache node, whose settings there are what ComfyUI does without it. The schedule is the profile's data, so the recipe holds it.
- **PFP-R22** Qwen has no finish. The comparison's finish is Anima's: it loads another model and lost part of the objects that were good as drafts. Its profile offers the large sizes instead. The panel keeps the shape of the picture when the model changes: a size from the old model's list becomes the new model's size of that shape, and a size typed by hand is only corrected.
- **PFP-R23** (owner decision 2027-01-01: Review shows its pictures larger, and a click opens one) What Review could do with keys alone gets buttons. A click still chooses a take, since the keys act on the chosen one; the double click, Enter and the button on the picture open it.
- **PFP-R24** The picture window borrows everything: the picture from the panel's current one, the zoom from `ZoomView`, the keys from the panel's own handler. So a flag set there is the same call as in the panel, and nothing can differ between the two.
- **PFP-R25** The size of Review's pictures is one setting, not one for each asset: an asset is open for minutes, a screen stays. 256 is the default, since a draft of 832 × 1216 can't be judged at 160.
- **PFP-R26** (after the last review) In the picture window a key acts on the picture shown alone. In the Asset browser's grid the keys act on the selection, which one sees there; whoever looks at the picture window doesn't see it. The selection itself stays as it is until an arrow key moves on.
- **PFP-R27** (owner decision 2027-01-01, after trying full screen: not the whole screen, but a window of its own on a double click) An ordinary window instead, and a double click opens it, also in the Asset browser. Full screen goes with its key `F` (now `W`), and with the core's rule that a suite window which fills the screen is no game: a maximised window was never one. One window, which follows the panel, so that going through many pictures leaves no pile of windows. (the owner chose one window over one for each picture)
- **PFP-R28** (owner decision 2027-01-01: Grid and Survey can't be told apart, so Survey gets a clear name) Survey stays and is called "Narrow down" in the window, with a line that says what X does there. Code, spec ids and stored values (`survey`) keep their name.
- **PFP-R29** (after the second look at the window) The picture window doesn't close by itself when its picture goes. Closing gave the keyboard to the panel in the middle of the user's typing, so a second X in Narrow down rejected a take nobody had looked at, and in the Inbox dismissed the rest of the selection. It stays and says that the picture is no longer here; only a move of the user's shows the next one. For the same reason a click on another asset doesn't close it: it follows.

## Order of work

1. Task 1. Beside it: 2, then 3, one after another, since each divides rows of `dev/diagnostics-allow.toml` and lists in `report_texts.rs`. Beside those: 5 and 9. Task 4 after 3 and 5: its tests stop a prompt after its first picture.
2. Task 6 after 4. Task 10 after 6 and 9. Task 11 after 10.
3. Task 12 after 2, 3, 4, 5 and 11. Task 13 after 1, against the agreed tool shapes; its last step after 12.
4. Task 14 after 12 and 13. Task 15 last; Task 16, added after the first try, before the PR.
5. Task 7 after 5, 6 and 11, once the owner agrees. Task 8 after 7.

Tasks 9 to 14 don't wait for the comparison: Anima is the starting model, and the next plan builds on it.

## Review Focus

- A request for four pictures, cancelled after two: two pictures in Review, and nothing left waiting in ComfyUI (Task 12).
- An agent's request that gives way to yours after two pictures: nothing is recorded, and it later makes all four with the same seeds (Task 12).
- A model file with the right name and another content: it counts as missing, not as installed (Task 10).
- Another program's ComfyUI answers on the port, also one that starts after the request: the job ends with a sentence that says so, before anything is drawn (Task 10).
- A prompt with quotation marks, line breaks, an emoji or a path: it arrives unchanged, and no log holds it (Tasks 11 and 12).

## Diagnostics this plan adds

- **Events:** none new.
- **Recent errors:** a job that ends as done but stopped on a failure is kept there with that failure's own code, as a failed job is, and doesn't count as a run that worked (Task 12).
- **Findings and error codes:** `model.unreadable` is new: a file that lists model folders, a model folder or a model file can't be read (Task 6). `model.missing` gets its first use, so its row in the allow list is brought up to date (Task 10).

---

## Part A — ground

### Task 1: The spec

**Files:** the spec, `docs/superpowers/plans/2026-10-12-roadmap.md`, `docs/GLOSSARY.md`, `docs/reference/workspace-format.md`. No new rule id, so `spec_report.rs` stays.

- [ ] **AI-259, IMG-189:** a comparison's result is reported to you, and you decide, before a default changes or another model is built. Anima is the starting model. The model list may carry a hint, `best_for`, which only a comparison's verdict fills.
- [ ] **IMG-127, IMG-129, the note above the profile table, and the roadmap's row on the frontend scripting:** plan FP re-runs those checks, not 6a, as ARCH-065 already says.
- [ ] **CORE-174 and the roadmap's row 6a:** the licence fields and their copy into the recipe are plan FP's; the export warnings stay with 6a.
- [ ] **IMG-142 and row 6a:** `seed_mode` (`random`, `fixed`) and `batch_count` (1 to 8) come with FP; `increment` stays with 6a.
- [ ] **CORE-144, IMG-142:** until documents exist, `project` and `asset_id` stand for `target`, the result's `files` are the paths of the recorded pictures, and `destination` accepts `asset` only and refuses the others. `compile_id` comes with Prompt Studio.
- [ ] **CORE-146:** `image.generate`'s first form (write), and two new rows, `image.profiles` (read) and `image.finish` (write), all M1a. **IMG-187, IMG-140:** plan FP builds the refine pass of a whole picture, with both passes in the recipe; the rest stays with 6a.
- [ ] **CORE-023:** its note about files beside the manifest says "before plan 6a writes real recipes". Plan FP's recipes stand in the manifest, and 6a moves them (PFP-R12).
- [ ] **CORE-163:** the second memory retry stays a plain one until 6a, which gives a profile its fallback.
- [ ] **CORE-164, CORE-130:** the extra model folders come with FP (PFP-R15). `misplaced` and `same_weights` stay with 6a.
- [ ] **IMG-100:** the shipped layer (PFP-R9). **IMG-099 and Appendix H:** the profile's shape (Tasks 9 and 14), the dialect `anima` (tags, sentences or both; no quality tags on the quick set).
- [ ] **Appendix H:** the three tools as Tasks 10, 12 and 14 give them, the run's rules (PFP-R1 to R6 and R13), the recipe's keys.
- [ ] `lil dev spec-report` is clean.

### Task 2: Split `asset_tools.rs`

**Files:** `crates/lil-core/src/tools/asset_tools.rs` (4,003 lines); create `tools/asset_tools/{args,shared,import,signoff,restore,marks,links,trash}.rs` and `crates/lil-core/src/pipeline/candidate.rs`. `dev/diagnostics-allow.toml` (protected): divide the file's row, the total stays. `crates/lil-testkit/tests/report_texts.rs` where it names the file.

**Produces:**
```rust
// pipeline/candidate.rs — names no `tools` type and copies nothing
pub struct StagedFile { pub from: PathBuf, pub name: String, pub sha256: String,
    pub entry: Map<String, Value>,            // further keys of files[]: seed, take, primary, from, role
    pub trust: Option<TrustRecord> }
pub struct NewRun { pub project: String, pub asset_id: String, pub asset_type: String,
    pub files: Vec<StagedFile>, pub recipe: Option<Value>,
    pub also: Option<ManifestEdit>,           // a further change in the same manifest edit
    pub by: String, pub actor: Value, pub who: Writer, pub progress: String }
pub struct Opened { /* the version lock, the run id, the asset's uuid, the time */ }
pub async fn open_run(store: &Arc<Store>, project: &str, asset_id: &str) -> Result<Opened, StoreError>;
pub fn plan_run(ws_id: &str, opened: Opened, run: NewRun) -> Result<(RecordPlan, Vec<String>), StoreError>;  // and the refs
```

- [ ] First commit, the move: along the file's own headings. Public names keep their paths by `pub use`. Prove the split.
- [ ] Second commit: `stage_candidate_run` keeps the copying, the expected hashes, the trust records and its errors; `open_run` replaces its first part and `plan_run` its last. `open_run` takes the asset's version lock, and the plan holds it until it is applied, as today. `asset.collect` removes `external` through `also`. Adjust `by` and `actor` to the types the existing helpers return.
- [ ] Run `assets`, `inbox`, `trash`, `module_deps`, `report_texts`, and the other source-reading tests of `lil-testkit` that name the file.

### Task 3: Split the wiring in `server/mod.rs`

**Files:** `crates/lil-core/src/server/mod.rs` (2,606 lines); create `server/{asset_use,register,outputs,watch,thread}.rs` and what the start needs. `dev/diagnostics-allow.toml` (protected): divide the file's row. `crates/lil-testkit/tests/report_texts.rs`: its lists that name the file.

- [ ] First commit, moves only: `ServerAssetUse` with its helpers (161-401), the output folders, the watchers and sweeps, `CoreThread`. A doc comment moves with the item it describes: 402-417 belongs to `RunningCore`, and `CoreThread`'s begins at 2255.
- [ ] Second commit: the 990 lines of `start_serving_unboxed` become one function per phase, and the tools and job handlers are registered in `register.rs`. No function over 300 lines.
- [ ] The order of side effects stays. Proof: write the start's phases down from the old code first, then show in the report the same list from the new code, with the line of each.
- [ ] Run `lifecycle`, `engines`, `event_registry`, `module_deps`, `route_passes`, `report_texts`.

### Task 4: One prompt, for any job kind

**Files:** `crates/lil-core/src/engines/comfyui/handler.rs` (2,760 lines); create `engines/comfyui/handler/{args,live,withdraw,attempt,ingest}.rs`; `jobs/mod.rs` (one method) and `jobs/runner.rs` (`fn flags` becomes `pub(super)`); `diagnostics/envrecord.rs`. `dev/diagnostics-allow.toml` (protected) and `report_texts.rs`: divide what names the file. Test `crates/lil-core/tests/comfy_kept.rs`.

**Produces:**
```rust
// jobs/mod.rs
impl JobCtx { pub fn cancelling(&self) -> bool; }   // a cancel; false while the job only gives way
// engines/comfyui
pub struct StagedOutput { pub node: String, pub path: PathBuf, pub sha256: String }
pub struct PromptRun { pub done: JobDone, pub files: Vec<StagedOutput>, pub stopped: Option<JobFailure> }
pub enum Keep { Nothing, WhatWasMade }
pub async fn run_prompt(engines: &Weak<Engines>, job: &JobCtx, args: PromptArgs, keep: Keep) -> Result<PromptRun, JobFailure>;
pub async fn cancel_prompt(engines: &Weak<Engines>, job: &JobCtx);
```

- [ ] First commit, the split: along the file's own headings. Prove it.
- [ ] Second commit: `ComfyPromptHandler::run` and `cancel_in_engine` call the two functions, with `Keep::Nothing`. `comfy.prompt` behaves as before, and its tests don't change.
- [ ] `Keep::WhatWasMade`: when the prompt ends because the job is `cancelling`, or because ComfyUI stopped it with an error that is `Final`, its outputs are taken from the history as those of a prompt that worked. With at least one, the result is `Ok` with `stopped`; with none, the error as before. Giving way, a pause, a retryable failure and a lost engine are never kept.
- [ ] Both ways to a cancel do this: `cancel_wait`, and `ended` with an interrupted prompt. ComfyUI writes the history after its event, so `wait_history` reads it. A prompt that was cancelled before it ran has none: the job ends as cancelled at once. A cancel that comes after the last picture leaves a prompt that worked, without `stopped`. A failure while the outputs are read or staged is `Final` as today and starts no second reading.
- [ ] When a job with `Keep::WhatWasMade` ends, files with its prefix that earlier attempts left in ComfyUI's output folder are removed through `fsops::remove_engine_file`. Not when it gives way: ComfyUI may serve the next attempt from its cache, which names the old file.
- [ ] An error in `stopped` carries no Retry fix: a job that ended as done can't be retried.
- [ ] Each output knows the node it came from.
- [ ] The environment record names the models of every job that runs a prompt: from `graph` in its arguments, and where there is none from `models`, a list of file names that the job's tool fills in. One function of `engines::comfyui` reads both; `envrecord.rs` no longer compares with one kind.
- [ ] Tests with a job kind made for them, on the fake: cancelled after the first of three outputs; an execution error after the first; out of memory after the first on every attempt; giving way after the first, which then runs again whole; paused while it waits.

---

## Part B — ComfyUI

### Task 5: Tests that can prove it

**Files:** `crates/lil-testkit/src/{fake_comfy,comfy_shapes}.rs`, `crates/lil-testkit/tests/fake_comfy.rs`; `crates/lil-core/tests/picks.rs`, `crates/lil-core/src/tools/pick_log.rs`; a new test file `crates/lil-core/tests/comfy_versions.rs`.

- [ ] The fake draws a small PNG whose bytes depend on what leads to the output (seed, text, size), so a test can tell which picture belongs to which seed. Today every output is the same 1×1 picture.
- [ ] The fake runs the branches of a prompt one after another, each one whole, in an order that a test can give (ComfyUI promises none), can be stopped after the n-th output by a cancel, an error or an out-of-memory error, and keeps the outputs made in the history, as ComfyUI does.
- [ ] The fake knows, through one helper, the classes of the drafts and of the finish: `UNETLoader`, `CLIPLoader`, `VAELoader`, `LoraLoaderModelOnly`, `CLIPTextEncode`, `EmptyLatentImage`, `EmptySD3LatentImage`, `KSampler`, `VAEDecode`, `VAEEncode`, `SaveImage`, `LoadImage`, `UpscaleModelLoader`, `ImageUpscaleWithModel`, `ImageScale`. Task 11 or 14 adds one that is missing.
- [ ] Regression tests for 0.49.3: the message `execution_meta` and an unannounced feature flag are ignored; a node that is called `running` before it is called `pending` (`progress_state` since 0.48.0) never takes the job back to waiting. They pass today, and the report says so.
- [ ] `a_held_log_delays_a_mark_by_its_short_budget_only` failed on a slow machine because the mark took over 3 s. It must prove two things without a stopwatch: the mark answers while the log is still held, and the append was given `APPEND_BUDGET` and not the store's 10 s. The report of `pick_log.append_failed` gets `budget_ms` in its data for that, only where an append was tried. By hand: give the append the store's budget, and see the test fail.

### Task 6: Models outside the models folder

**Files:** create `crates/lil-core/src/engines/comfyui/model_folders.rs`; modify `inventory.rs`, `handler/attempt.rs` (the model check only), `graph.rs` (its rule about other folders); test `crates/lil-core/tests/model_folders.rs`.

**Produces:**
```rust
pub struct ModelFolder { pub kind: String, pub dir: PathBuf }        // kind: "checkpoints", "loras", …
pub struct ModelFolders { pub folders: Vec<ModelFolder>, pub unread: Vec<PathBuf> }   // in ComfyUI's order
pub fn model_folders(root: &Path, args: &[String]) -> ModelFolders;
```
`ModelFile::path` of an extra file is `<kind>\<path below the folder>`, as if it stood below `models`; `ModelFile` gains `dir: Option<PathBuf>`, the folder it is really in.

- [ ] Tests first: the file in the root is read, and each one that `--extra-model-paths-config` names, in both spellings of the flag; `base_path` with `~`, with an environment variable, with a relative path and left out; several folders under one key, one per line; `custom_nodes` is ignored; a folder that is listed twice, or is a link to another one, gives each file once.
- [ ] The order is ComfyUI's, `is_default` included, since ComfyUI loads the first file of a name. A later file of the same kind and name is listed as hidden by the first.
- [ ] `unet` is `diffusion_models` and `clip` is `text_encoders`, below the root and in the extra file, as in ComfyUI.
- [ ] A YAML file that can't be read, or a folder that doesn't exist, goes to `unread`: the inventory carries on, and the model check doesn't refuse a model on such an engine, as today.
- [ ] The model check no longer steps aside only because an extra file exists. `--base-directory` and `--models-directory` still make it step aside.
- [ ] `args` are those of the running engine; before an owned one has started, those it will be started with; for another one, the last known.
- [ ] Cached hashes of files in a folder that can't be read just now are kept.
- [ ] Run `comfy_observe`, `engines`, `model_folders`.

### Task 7: The move to ComfyUI 0.49.3

Needs the owner's yes, and time on the graphics card. The controller does the steps on the PC; an implementer does the files.

**Files:** create `tools/pins/comfyui.toml`, `docs/research/2026-12-comfyui-0.49.md` and `crates/lil-testkit/fixtures/comfyui/0.49.3/`; modify `comfy_shapes.rs`, `fake_comfy.rs`, `spikes/webengine/`, and the spec's lines that name the tested version.

- [ ] Version 0.49.3, commit `a75193d3fb7218b5bc53d8be6f2542a6cbcc5def`, with PyTorch 2.14.1+cu130, is set up the way the owner chooses: first in a test copy that shares the models by an extra-paths file and listens on 127.0.0.1:8189, or directly in the ComfyUI in use. With a test copy, the one in use is updated only after the checks have passed and the owner has agreed, and the copy goes afterwards. The versions in use before are written down first.
- [ ] The frontend checks of `spikes/webengine/` pass on frontend 1.61.21: load a graph in a new tab, read it back, compare. `loadGraphData` queues its loads since 1.58.5; the script waits for the result, not for a time.
- [ ] Seven checks on the new version, each written into the note with its result: (1) image to image at denoise 0.65 differs from its input, for each model in use; (2) a picture after a run that changed the sampling schedule equals the one after a fresh start; (3) ten runs in a row of the largest model, timed, without a stall; (4) the desktop stays smooth, or the note says which flag cures it; (5) a cancel in the middle, then a good run; (6) every node class in Task 11's list exists; (7) a prompt with three branches finishes and saves each picture before it starts the next, in whatever order, and its history keeps the finished ones after a cancel. If the move is put off, the seventh runs on 0.42.1.
- [ ] `lil test --real --record` records the new shapes. The drift from 0.42.1 is listed in the note, and the fake serves the new shapes.
- [ ] The pin file holds the version, the commit, the frontend, PyTorch and the date. A test in `lil-testkit` fails when the pin and the newest recorded folder differ.
- [ ] If a check fails: report it. 0.42.1 stays the tested version, and the move leaves the plan.

---

## Part C — which model

### Task 8: The comparison

Needs the owner's yes to the downloads and the time. No product code. Prompts, pictures, scripts and single votes stay out of this repository.

- [ ] Candidates: Anima Turbo 1.2, MOSS-Image SFT with its 8-step add-on, Krea 2 Turbo, FLUX 3 Image Klein, Qwen-Image 2.1 Turbo and Z-Image Turbo. Every file is checked against its published SHA-256 before the first picture.
- [ ] Each idea is written once and then put into each model's own prompt form, with the settings its maker names. Prompts and seeds are fixed before the first picture and the same for all. ComfyUI restarts between models.
- [ ] Drafts are compared with drafts, and finished pictures with finished ones, or the finish decides instead of the model.
- [ ] Characters, places and objects are counted apart. The question for each picture is "keep or throw away" (AI-259), without a model name beside it.
- [ ] Measured for each model: seconds for the first and for a later picture, the highest use of graphics memory, and what spilled into main memory.
- [ ] **The report** goes to the owner: what was kept, per kind and model, times, memory, licences with the date read, and what each possible change would cost. Then nothing happens until they decide.
- [ ] After the decision: `docs/research/2026-12-local-image-models.md` with the result, without hardware names or personal remarks; the profile's `best_for`; a further adapter as a task of its own, if the owner wants one (Task 8b).

### Task 8b: Qwen as a second model

(owner decision 2027-01-01) Qwen-Image 2.1 Turbo was kept most often. It joins the list, and Anima stays the one a new workspace starts with.

**Files:** `crates/lil-schema/src/model_profile.rs`; `crates/lil-core/src/image/adapters/` (create `graph.rs`, `qwen_image_2_1.rs`); `crates/lil-core/src/image/recipe.rs`; create `crates/lil-core/profiles/qwen_image_2_1_turbo.json`; `crates/lil-core/src/resources/shipped.rs`; `crates/lil-testkit/src/fake_comfy/node_classes.rs`; `apps/lil-ui-kit/qml/panels/generate/SizeField.qml`; their tests.

| Role | Folder | File (`.safetensors`) | Bytes | SHA-256 |
|---|---|---|---|---|
| model | `diffusion_models` | `qwen_image_2.1_turbo_int8_convrot` | 7,256,787,829 | `8144a0182964aa8403ad6dbc011db837304167d235161b9aabaa8532e967314c` |
| text encoder | `text_encoders` | `qwen3vl_8b_int8_convrot` | 9,350,798,360 | `8bfd0f6e12abf2d2d697ecc888e5e90b0d6741d6708f05799f53afa560452e8f` |
| VAE | `vae` | `qwen_image_2.1_vae_bf16` | 675,509,688 | `bb21f7473051e1ac368515dd3f2e15cd44d7a11748ee8823e1ddca3e4876b7c9` |

- [ ] The profile: 8 steps, CFG 1.0, `euler`, `scheduler: "manual"`, `sigmas` 1.0, 0.978453, 0.95418, 0.926626, 0.89508, 0.845148, 0.704534, 0.414568, 0; the dialect `natural_sentences`; `best_for: ["objects"]`; no finish; `loras: false`, since no add-on was tried on it. Sizes: multiples of 32 from 512 to 2048; 1536×1536, 1248×1824, 1824×1248, 2016×1152.
- [ ] The adapter `qwen_image_2_1` (PFP-R20, PFP-R21). Shared: `UNETLoader`, `CLIPLoader` with the type `qwen_image`, `VAELoader`, the profile's add-ons, `TextEncodeQwenImage21`, `ManualSigmas`, `KSamplerSelect`, `CFGGuider`. For each picture: `EmptyLatentImage`, `RandomNoise`, `SamplerCustomAdvanced`, `VAEDecode`, `SaveImage`. Its graphs are committed as Anima's are.
- [ ] `sigmas` in the profile's shape and in the recipe; a `finish` or `sigmas` that doesn't go with the adapter is refused.
- [ ] The panel: a list of two models with the hint, and the size that follows the shape (PFP-R22).
- [ ] On the real engine, once: with the seed, the size and the text of a compared picture, LILITH draws the same picture; a request for two draws two; one of 2048×2048 fits into the memory.

---

## Part D — the pictures

### Task 9: What is known about a model

**Files:** `crates/lil-schema/src/engine_files.rs`; create `crates/lil-schema/src/model_profile.rs`; `docs/reference/workspace-format.md`.

**Produces:**
```rust
// engine_files.rs, new optional fields of RegistryModel
status: Option<ModelStatus>,        // current | preview | deprecated | shut_down
source: Option<String>, last_verified: Option<String>, shutdown_date: Option<String>,
replacement: Option<String>, licence: Option<LicenceNote>,
// model_profile.rs
pub struct LicenceNote { pub name: String, pub url: Option<String>, pub note: String, pub flags: Vec<String>, pub read: String }
pub struct ProfileFile { pub role: FileRole, pub folder: String, pub name: String, pub size: u64, pub sha256: String }
pub enum FileRole { Model, TextEncoder, Vae }                      // Task 14 adds its two
pub struct PassSettings { pub steps: u32, pub cfg: f64, pub sampler: String, pub scheduler: String,
    pub prefix: String, pub negative: String }
pub struct SizeRules { pub multiple: u32, pub min_side: u32, pub max_side: u32, pub presets: Vec<(u32, u32)> }
pub struct AddOn { pub sha256: String, pub size: u64, pub name: String, pub strength: f64 }
pub struct ModelProfile { pub adapter: String, pub dialect: String, pub best_for: Vec<String>,
    pub files: Vec<ProfileFile>, pub draft: PassSettings, pub size: SizeRules,
    pub loras: bool, pub add_ons: Vec<AddOn>, pub licence: LicenceNote }
impl ModelProfile { pub fn parse(data: &Value) -> Result<ModelProfile, ProfileError>; }
```

- [ ] An old `models.yaml` reads as before. An unknown status, or a date that isn't one, drops that field with a warning and keeps the entry. `workspace-format.md` says that an entry's `source` is a text, unlike a file's `source`, which is a mapping.
- [ ] `parse` refuses, each with a sentence that names the field: an unknown adapter, a missing `Model`, `TextEncoder` or `Vae`, a hash that isn't one, a preset that breaks the size rules, a number that isn't finite, a folder or file name that leaves its folder. Unknown keys are kept in the resource and don't fail.

### Task 10: Which profile, and is it there

**Files:** create `crates/lil-core/src/image/{mod,profiles,tools}.rs` and `crates/lil-core/profiles/anima.json`; modify `resources/{mod,tools}.rs`, `lib.rs`, `server/register.rs`, `crates/lil-core/tests/module_deps.rs` (`MODULES` 32 to 33, and the exception of PFP-R7), `dev/diagnostics-allow.toml` (protected); test `crates/lil-core/tests/image_profiles.rs`.

**The tool:**
```
image.profiles {project?} → {profiles: [{id, name, scope, is_default, best_for, presets, multiple, min_side, max_side,
    uses_negative, add_ons, licence, state: "installed"|"unchecked"|"missing"|"unknown", why?, missing: [{name, size, folder}]}]}
```

**Produces:**
```rust
pub struct Chosen { pub id: String, pub name: String, pub scope: ResourceScope, pub hash: String, pub profile: ModelProfile }
pub struct Installed { pub files: Vec<(FileRole, String)>, pub add_ons: Vec<(String, f64)> }   // names as ComfyUI's loaders take them
pub enum State { Installed(Installed), Unchecked, Missing(Vec<MissingFile>), Unknown(String) }
pub struct MissingFile { pub name: String, pub size: u64, pub folder: String }
pub async fn choose(ctx: &CallCtx, wanted: Option<&str>) -> Result<Chosen, ErrorBody>;
pub async fn state(engines: &Engines, files: &[ProfileFile], add_ons: &[AddOn]) -> State;                      // reads no file's content
pub async fn check(job: &JobCtx, engines: &Engines, files: &[ProfileFile], add_ons: &[AddOn]) -> Result<Installed, JobFailure>;   // hashes what is unchecked
pub fn profile_hash(data: &Value) -> String;   // SHA-256 of the canonical JSON
```

- [ ] `anima.json` names these files. Before the merge, each hash is compared once more with its publisher's page.

| Role | Folder | File (`.safetensors`) | Bytes | SHA-256 |
|---|---|---|---|---|
| model | `diffusion_models` | `anima-turbo-v1.2` | 4,182,230,656 | `61399914175858db09b03f329a93193277a8e682077695b5ee006c12fb22be21` |
| text encoder | `text_encoders` | `qwen_3_06b_base` | 1,192,135,096 | `cd2a512003e2f9f3cd3c32a9c3573f820bb28c940f73c57b1ddaa983d9223eba` |
| VAE | `vae` | `qwen_image_vae` | 253,806,246 | `a70580f0213e67967ee9c95f05bb400e8fb08307e017a924bf3441223e023d1f` |

- [ ] Its settings: 8 steps, CFG 1.0, `euler`, `simple`. Sizes: multiples of 16; 1024×1024, 832×1216, 1216×832, 1344×768. The licence note says that the model is for non-commercial use and the pictures for any (IMG-189), and its flags hold `non_commercial` (CORE-174).
- [ ] `choose`: the one asked for, else `models.image_generate` of the project and then the workspace, else `anima`. An id that names no profile is `resource.unknown` and lists the ids there are; it never falls back in silence. An id in several scopes: the workspace's, then the personal one, then the shipped one.
- [ ] `ResourceScope` gets `Shipped`. `resource.list` and `resource.get` show it. It counts only when no other scope has the id, so a personal copy never makes the id ambiguous. `resource.save` and `resource.delete` with that scope are `params.invalid`, with a sentence that says to save a copy of one's own.
- [ ] `state`: `missing` when no file of the profile's size stands in the right folder, when a known hash differs, or when another file of the same name hides it; `unchecked` when the hash isn't known yet; `unknown`, with the reason, when no engine is configured or its folders can't be read.
- [ ] **Another program's ComfyUI.** The core uses whatever answers on the port. An engine is *elsewhere* when the folder its models come from (`--base-directory`, else the folder of its script) is an absolute path that, made canonical, isn't `root`. A relative path, as the portable package has, says nothing.
  - `state` uses what is known of the running engine: *elsewhere* is `unknown`, with a sentence that names the port and that folder.
  - `check` makes the engine ready first and asks it itself, since another one can answer by now. *Elsewhere* ends the job, and so does an engine whose own lists for the loaders (`/object_info`) don't hold the profile's file names. Both are `comfyui.unreachable` with that sentence, and nothing has been sent.
  - Tests: an absolute path elsewhere; a relative path with other models; an engine that appears only after the request; the own engine under another spelling of its path and through a link.
- [ ] `model.missing` names each file with its size and folder, and says where to put it. A missing add-on gives the same error; it is never left out in silence. The allow list's row says what is left for plan 6b.

### Task 11: The Anima adapter

**Files:** create `crates/lil-core/src/image/adapters/{mod,anima}.rs`; the test `crates/lil-core/tests/image_adapters.rs` with its golden files `tests/image_adapters/anima_{one,three,add_ons}.json`.

**Produces:**
```rust
pub const ANIMA_VERSION: u32 = 1;
pub struct Draft<'a> { pub prompt: &'a str, pub negative: &'a str, pub width: u32, pub height: u32, pub seeds: &'a [u64] }
pub fn draft_graph(p: &ModelProfile, files: &Installed, d: &Draft<'_>) -> Result<Value, ErrorBody>;
pub fn picture_of(node: &str) -> Option<u32>;    // 1 for the first picture; None for a shared node
```

- [ ] Shared nodes have the ids 1 to 99: the three loaders, the add-ons in their order, both texts. Picture k has the ids k·100 to k·100 + 99: an empty latent, one sampler with its seed, decode, `SaveImage`. Only node classes that ComfyUI itself brings.
- [ ] Golden files with invented file names. A test lists every node class the graphs use, for Tasks 5 and 7.
- [ ] A property test: any text (quotation marks, line breaks, emoji, `<`, `\`, 20,000 characters) comes back out of the graph unchanged; no text becomes a node or a reference.
- [ ] At CFG 1 the negative text has no effect; the graph then uses an empty one, and the recipe says so.

### Task 12: `image.generate`

**Files:** create `crates/lil-core/src/image/{generate,recipe}.rs`; modify `image/tools.rs`, `server/register.rs`, `diagnostics/mod.rs` (a job that stopped), `crates/lil-protocol/src/words.rs` and `JobsPanel.qml`'s list of kinds; tests `crates/lil-core/tests/image_generate.rs` and `image_generate_stops.rs`.

**The tool:**
```
image.generate {prompt, negative?, width, height, seed_mode?: "random"|"fixed", seed?, batch_count?: 1..8,
                profile?, project?, asset_id?, destination?: "asset"} → {job_id, project, asset_id, profile, seeds}
```
The job's kind is `image.generate`. Its result: `{run_id, ref, files, requested, made, stopped?: {why: "cancelled"|"failed", error?}, warnings?, handoff}`; `files` are the pictures' paths in the workspace. Its artifacts stay empty, since the staged files are moved when the run is recorded. Nothing of `run_prompt`'s own result is passed on: it holds the graph.

- [ ] Refused before a job exists: an empty prompt, a size that breaks the rules (PFP-R14), `fixed` without a seed, a seed over the limit, a count outside 1 to 8, another destination, no open workspace or a read-only one, an unknown project, an asset of another type than `image` or one that is blocked or deprecated, a damaged manifest, a missing model.
- [ ] The job's arguments hold the graph's inputs, the seeds, the chosen profile with its hash, `models` (Task 4), and `by` and `actor` as the call gives them. The job runs `profiles::check`, builds the graph and calls `run_prompt` with `Keep::WhatWasMade`; then it calls `open_run` and `plan_run` with the staged files. Nothing is copied twice, and the version lock isn't held while it draws. Every failure after `run_prompt` is `Final`: ComfyUI's copies are gone by then. A file gets no trust record: the suite made it.
- [ ] `files[]`: `<run_id>_<take>.png`, `seed`, `take` from 1 in the order of the branch numbers, `primary: true`, `role: "candidate"`. The recipe uses the keys the Inspector shows (`tool`, `source`, `model`, `seed`, `prompt`, `negative`, `steps`, `cfg`, `sampler`, `scheduler`, `width`, `height`), `pass` (`draft` or `finish`), and those of PFP-R12.
- [ ] Tests on the fake, with a profile of small files: count 3 gives one run with three takes, and each picture's bytes fit its seed, also when the branches run in another order; `fixed` 7 gives 7, 8 and 9; an existing asset gets a new round; no project given means the default project; two requests in the same minute give two assets; the recipe builds the same graph again.
- [ ] The same call with the same idempotency key gives the same job (CORE-016), although new seeds would have been drawn.
- [ ] Stopping (PFP-R2, R3): cancelled before the first picture and after the first of three; an error at the first and at the second; out of memory at the second on every attempt; giving way after the first; the lane paused while it waits; the engine lost at the second. In each: what is in the run, what the job says, that ComfyUI holds nothing of the job, and what stands in the recent errors.
- [ ] A crash of the core at each fail point of the job: afterwards there is at most one run, the job is interrupted or done, Retry works, and files left in staging are listed as orphans, as for every job. The asset turning blocked while the job draws ends like any failed record step.
- [ ] Diagnostics: a job that ends as done with `stopped.error` is kept in the recent errors with that error, and its run is closed as one that didn't work.
- [ ] A request of an agent waits behind yours, by `Priority::for_caller`. The estimate key covers the profile, size and count, not the prompt or the seeds; the handler and the tool both give it.
- [ ] A test searches every log line, event, finding and the diagnostics bundle of a run for a marked prompt and finds none.
- [ ] Somebody who hasn't seen the code writes the scenarios for stopping from the spec (QA-017, point 2).

### Task 12b: Pictures that a stopped core left in ComfyUI's folder

After Task 12. A core that crashes, or stops before ComfyUI has answered, leaves finished pictures in ComfyUI's output folder. The inbox skips them because of their names, so nobody hears of them.

**Files:** create `crates/lil-core/src/image/rescue.rs`; modify `engines/comfyui/salvage.rs` and the place where a workspace's jobs are recovered; test `crates/lil-core/tests/image_rescue.rs`.

- [ ] When a workspace opens, once its jobs are recovered: files in ComfyUI's output folder whose prefix is that of a picture job of this workspace, and whose job has ended, are copied into a staging handle, verified, removed from ComfyUI's folder and listed as orphans. The start doesn't wait for it.
- [ ] A ComfyUI that still holds the prompt is left alone, and so is one that doesn't answer while its process runs: looked at again when the prompt is gone, or at the next start. No file is taken that may still be written.
- [ ] Files of another workspace's job, of a job nobody knows and without the prefix are never touched. Without a known `root` nothing happens.
- [ ] A job whose pictures are in a run already isn't touched. Doing it twice, or crashing in the middle of it, loses nothing and lists nothing twice.
- [ ] A failure is a finding with its code (QA-106), and the files stay where they are.

### Task 13: The Generate panel

**Files:** create `apps/lil-ui-kit/qml/panels/generate/{GeneratePanel,SizeField,SeedField,ModelField,RunStatus}.qml` and `generateCall.js`; modify `qml/shell/Panels.js` (one entry at the end), `qml/panels/review/{ReviewPanel,RoundGrid}.qml`, `apps/lil-ui-kit/tests/CoreShapes.js`; tests `tst_generate.qml`, `grab_generate.qml`, `tst_review.qml`, and `tst_layout.qml` where it lists the panels.

- [ ] The entry: `{id: "generate", title: "Generate", …, area: "right", action: "panel.generate", wantsStateDir: true, sharedState: true, wantsShown: true}`. It isn't the front tab, and it has no key (PFP-R19).
- [ ] The fields, from `image.profiles`: prompt (several lines; Ctrl+Enter sends), negative only when `uses_negative`, size (the presets and two numbers, corrected on leaving the field), seed (random or fixed; after a run "use this seed"), count (1 to 8, starts at 4), model (name, the hint, its state).
- [ ] After the first run: "Add to the last picture as a new round", off at first.
- [ ] States: no ComfyUI set up; another program's ComfyUI on the port; a file missing (its name, size and folder); a model checked for the first time; starting; waiting behind other work; "Picture 2 of 4" with the preview; done, with "Open in Review"; stopped early, with the count and the reason; ComfyUI stopped, with Retry; failed. Cancel is there from the click on. A second request while one runs is allowed and waits.
- [ ] "Picture 2 of 4" counts the different pictures (`picture_of`, the hundreds of the node) that the job's progress has named so far, out of the number of seeds in the answer. The core sends nothing new for it. Without such progress, because the panel was opened in the middle or ComfyUI serves everything from its cache, it says "Drawing" without a number.
- [ ] When the panel or the app closes, the job goes on; the panel finds its last job again when it opens.
- [ ] The prompt and the settings come back after a restart from the panel's state file, not from a log.
- [ ] "Open in Review" shows the new run: `showView` takes an optional `run`, and the grid scrolls to that round and makes its first take current. Without it, Review behaves as before.
- [ ] Keyboard order, names for screen readers, and pictures of every state in both themes with 30 % longer texts.

### Task 14: Finish this one

All of the finish is in this task: without it, Tasks 1 to 13 stand as they are, but for its lines in the spec.

**Files:** create `crates/lil-core/src/image/finish.rs`; modify `crates/lil-schema/src/model_profile.rs`, `profiles/anima.json`, `image/{profiles,tools,recipe}.rs`, `image/adapters/anima.rs`, `server/register.rs`, `crates/lil-qt/src/qt/asset_detail.rs`; the button in `apps/lil-ui-kit/qml/panels/review/{ReviewPanel,SignoffBar}.qml` and in `generate/RunStatus.qml`; tests `crates/lil-core/tests/image_finish.rs`, `image_adapters.rs`, `image_profiles.rs`, `tst_generate.qml`, `tst_review.qml`.

**The tool:** `image.finish {ref} → {job_id, project, asset_id, profile}`, where `ref` is one take of a run that `image.generate` made. `image.profiles` gets `finish: {state, why?, missing}` or `null`.

**Produces:**
```rust
pub struct FinishSettings { pub files: Vec<ProfileFile>, pub pass: PassSettings, pub scale: f64, pub denoise: f64 }   // roles FinishModel, Upscaler
// ModelProfile gains `finish: Option<FinishSettings>`
pub fn finish_graph(p: &ModelProfile, files: &Installed, d: &Draft<'_>, picture: PathBuf) -> Result<(Value, Vec<PromptInput>), ErrorBody>;
```

| Role | Folder | File (`.safetensors`) | Bytes | SHA-256 |
|---|---|---|---|---|
| finish model | `diffusion_models` | `GleamPaletteANIMA_v3` | 4,182,230,672 | `db66dc386319a6dbb203ecfa3c15c832e695105a15d47054580d37bcc24431a7` |
| upscaler | `upscale_models` | `2x-AnimeSharpV4_RCAN` | 31,053,198 | `6470bb91d6622d6acdff81132c1a8615b961b919ce2b9a01ce993378500cfbe1` |

- [ ] The settings: 12 steps, CFG 4.5, `euler`, `simple`, denoise 0.35, scale 1.5. The text encoder and the VAE are the draft's.
- [ ] The graph: load the picture, the upscaler, scale by Lanczos to `scale` times the draft and to the size rule, encode, sample at `denoise` with the finish model, decode, save. A golden file, and its node classes join Task 11's list.
- [ ] The finish uses the prompt, the seed and the profile of the draft's recipe. When the profile has changed since, the present one is used and a warning says so.
- [ ] Refused before a job exists: a take from elsewhere (it has no such recipe), a finished picture, a rejected or trashed run, a file that no longer matches its hash, a profile without a finish, a missing finish model or upscaler. A draft that disappears while the job waits ends it with a clear error.
- [ ] The result is a new round with one file: role `derived`, `take: 1`, `primary: true`, `from` the draft's path below the asset, and the name `<run_id>_1.png`, never the draft's, since `from` is matched by the bare name. The recipe holds both passes (IMG-140) and names the draft (PFP-R13). The handler and the tool both give the estimate key.
- [ ] The button says "Finish this one". In Review it works on the one take that is current, whatever is picked; `asset_detail.rs` gives the run's recipe keys `tool` and `pass` for that. It shows only for a take that can be finished; when a file is missing, its tip names the file. The panel stays usable meanwhile.

---

## Part E — the end

### Task 16: Large pictures

(owner decision 2027-01-01, after the first try of the panel) The spec says what is built: APP-112, APP-143, Appendix J "Large pictures" and "App state", the shortcut map (PFP-R23 to PFP-R29).

**Files:** in `apps/lil-ui-kit/qml`: create `panels/review/ReviewBar.qml` and `core/PictureWindow.qml`; change `panels/review/{ReviewPanel,RoundGrid,TakeCell,LoupeView}.qml`, `panels/browser/{BrowserPanel,BrowserToolbar,AssetGrid,AssetTile,TakeStack}.qml`, `panels/settings/LoupeQuality.qml`; `crates/lil-qt/src/{browser_state,shortcuts}.rs` and `qt/layout.rs`; their tests.

- [ ] Review's bar with the four views, the size of the pictures (kept) and "Own window".
- [ ] A picture opens in a window of its own with a double click, Enter, `W` and the button on it; Large and `E` show it large in the panel.
- [ ] The Asset browser opens an asset, a take of a stack and an Inbox item with a double click.
- [ ] Survey is called "Narrow down" and says what it is for.
- [ ] The window keeps its place and size, follows the panel, and has the keys of the panel that opened it, which act on the picture shown.
- [ ] When its picture goes, the window stays and says so, and no key meant for it meets another picture.

### Task 15: The whole way, once for real

- [ ] `crates/lil-core/tests/real_generate.rs`, run by `lil test --real`: a neutral prompt gives a picture with its recipe; the same seed gives the same pixels on the same engine (the files differ, since the graph in them names the job); a request for three, cancelled after the first, keeps one; a finish gives a larger one that differs from the draft.
- [ ] Mutation tests (`cargo-mutants`) of `image/{generate,finish,profiles}.rs`, `pipeline/candidate.rs` and what Task 4 added for `Keep`. Every survivor gets a test or a reason in the report.
- [ ] The owner tries the panel once: is it clear, and are the defaults right?
- [ ] The roadmap's row for this plan, the pins, and what later plans take over: the Download button, the add-on list, the canvas parts of the panel and the runs' own files (6a); the client's `/api/` routes (the next ComfyUI move); the face step (BR).
- [ ] A review of the whole branch, the targeted tests of every changed file, `lil dev spec-report`, the private-label check over the tree, then one PR that names its update lane.
