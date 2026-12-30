# Plan FP — First Pictures Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** You type a prompt in a Generate panel, a local model draws some quick pictures, they open in Review, and the one you pick can be finished more slowly and larger.

**Architecture:** A new core module `image` holds the profiles, the adapter, the jobs and the two tools. It uses the ComfyUI client, the job queue and the candidate runs that exist; none of those uses it. One job draws all the pictures of a request, one prompt after another, and records them as one candidate run. The panel is one new entry in the panel list and one folder.

**Tech Stack:** Rust 1.99.0 (MSVC), edition 2024; Qt 6.12.1, cxx-qt 0.10.0; ComfyUI 0.42.1 today, 0.49.3 with frontend 1.61.21 after Task 7.

**Spec:** `docs/superpowers/specs/2026-10-12-lilith-design.md`. Rules built or changed: IMG-189, IMG-097, IMG-099 to IMG-102, IMG-104, IMG-106, IMG-127, IMG-129, IMG-140, IMG-142, IMG-187, AI-257, AI-259, ARCH-065, CORE-130, CORE-146, CORE-164, CORE-174, Appendices F, G and H.

**Execution method:** subagent-driven: a fresh implementer per task, a task review, one integration branch (`plan-fp`), one PR for the plan.

## Global Constraints

- **Not in this plan:** canvas, masks, live mode, judges, `qa.run`, a Download button, a list of add-ons to edit, the cost chip, a pose, a face step, hosted models. `job.estimate` works for the new tools; the panel shows no cost.
- **The comparison ends in a report.** No default changes, and no other model is built, before the owner has read the report and decided (Task 8).
- **A move is only a move** (Tasks 2 and 3), proven as in plan RF: equal sorted test names, equal sorted lines except `use`, `mod`, `pub(super)`, `pub use`, module docs and rustfmt's wraps, equal rule citations, equal counts of `#[ignore]`, `#[allow]` and `#[expect]`.
- **Don't touch `crates/lil-core/src/jobs/runner.rs`.** If a task seems to need it, stop and report.
- **A prompt is private.** It stands in the request, the job's arguments, the graph sent to ComfyUI, the manifest and the recipe, and nowhere else: not in a log line, an event, a finding, an error message, a folder name or the diagnostics bundle.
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

- A second ComfyUI beside the present one, the files to download and copy, and whether the move is part of this plan's PR (Task 7). Without a yes to the last point, Task 7 leaves this plan, and Tasks 8 and 15 run on the ComfyUI in use then.
- The licence of FLUX 3 Image Klein, which its owner's page asks a person to accept (Task 8). Without it, that model is left out of the comparison.
- The time for which the graphics card is needed (Tasks 7, 8 and 15).

## Rulings

- **PFP-R1** One request is one job with one prompt per picture. It gives one run, one Cancel and one line in Jobs. Several jobs in one batch would record a run each.
- **PFP-R2** Pictures that are made are kept. When a later picture fails, or you cancel, the job ends as done with what it has: its result says how many were asked for, how many were made, and why it stopped. With no picture made, it ends as failed or cancelled, as every job does.
- **PFP-R3** A job that starts again (after a core restart, or when it gave way to your own work) starts from its first picture with the same seeds. Its earlier prompt in ComfyUI is cancelled first. Local pictures cost seconds; a half-kept state would cost a second kind of record.
- **PFP-R4** All seeds are fixed when the request is accepted and stand in the job's arguments: `random` draws one for each picture, `fixed` counts up from the given one. A seed is at most 2^53 − 1, because the panel reads numbers as JavaScript does and would change a larger one.
- **PFP-R5** A run is recorded at the end, not picture by picture. The panel shows the progress and ComfyUI's preview until then.
- **PFP-R6** A new asset is named after the moment, `img_<yyyymmdd>_<hhmm>`, with a suffix when that is taken. Words of the prompt never become a folder name.
- **PFP-R7** `image` is a module of its own that registers its tools itself, as `engines` does. `tools`, `jobs`, `engines` and `pipeline` never name it.
- **PFP-R8** There is one adapter, so there is no adapter trait: a function chooses by the profile's `adapter`. The second adapter brings the trait if it needs one.
- **PFP-R9** A shipped profile is compiled into the core and is the lowest layer: a workspace's or a personal profile with the same id wins. It is listed as `shipped` and can't be saved over or deleted.
- **PFP-R10** A shipped profile names no add-ons. A personal profile can carry some, with their strengths; the panel then says how many are on.
- **PFP-R11** A profile's file is found by size first and by hash second, so only files that can match are read. It works before ComfyUI has started.
- **PFP-R12** The recipe keeps the profile's content hash, the adapter's version and every value that went into the graph, so the graph can be built again. The graph isn't kept a second time.
- **PFP-R13** A finish is a new round of the same asset, whose file names the draft in `from`. The draft stays as it is, and both can be compared in Review.
- **PFP-R14** A wrong size is refused with the nearest size that works. The panel corrects it before it sends.
- **PFP-R15** Model folders outside `<root>\models` are read from the file ComfyUI reads (`extra_model_paths.yaml` and `--extra-model-paths-config`), brought forward from plan 6a: the second ComfyUI shares the first one's models that way. ComfyUI's own list of folders is an internal route without a promise.
- **PFP-R16** The tested ComfyUI is written down in `tools/pins/comfyui.toml`, as restic's is. A test compares it with the version of the recorded shapes, so one can't move without the other.
- **PFP-R17** The ComfyUI move is treated as the major lane's (QA-102, QA-103), although nothing the suite uses breaks: this plan is the plan that lane asks for, Task 7 writes its design note, and the PR names the lane.

## Order of work

1. Task 1. Beside it: 2, 3, 4 and 5, which share no file.
2. Then 6 and 9 beside each other; 10 after both; 11 after 9.
3. Task 7 after 5 and 6, once the owner agrees. Task 8 after 7.
4. Task 12 after 2, 3, 10 and 11. Task 13 after 1, against the agreed tool shapes; its last step after 12.
5. Task 14 after 12 and 13. Task 15 last.

Tasks 9 to 14 don't wait for the comparison: Anima is the starting model, and the next plan builds on it.

## Review Focus

- A request for four pictures, cancelled after two: two pictures in Review, and nothing left waiting in ComfyUI (Task 12).
- The core is closed while a picture is drawn: after the restart there is one run, not two, and no stray files (Task 12).
- A model file with the right name and another content: it counts as missing, not as installed (Task 10).
- A prompt with quotation marks, line breaks, an emoji or a path: it arrives unchanged, and no log holds it (Tasks 11 and 12).
- The draft is deleted or its run rejected between the pick and the finish: a clear refusal before anything is drawn (Task 14).

## Diagnostics this plan adds

- **Finding:** "A picture request stopped early": some pictures were made and one failed (Task 12). Each job is an occurrence; the next request that makes all its pictures verifies it. A cancel gives no finding.
- **Event:** `image.stopped_early {job_id, code, requested, made}`, which that finding is made from.
- **Error codes:** none new. `model.missing` gets its first use, so its row in the allow list goes (Task 10).

---

## Part A — ground

### Task 1: The spec

**Files:** the spec, `docs/superpowers/plans/2026-10-12-roadmap.md`, `docs/GLOSSARY.md`, `docs/reference/workspace-format.md`. No new rule id, so `spec_report.rs` stays.

- [ ] **AI-259, IMG-189:** a comparison's result is reported to you, and you decide, before a default changes or another model is built. Anima is the starting model. The model list may carry a hint, `best_for`, which only a comparison's verdict fills.
- [ ] **IMG-127, IMG-129, the note above the profile table, and the roadmap's row on the frontend scripting:** plan FP re-runs those checks, not 6a, as ARCH-065 already says.
- [ ] **CORE-174 and the roadmap's row 6a:** the licence fields and their copy into the recipe are plan FP's; the export warnings stay with 6a.
- [ ] **IMG-142 and row 6a:** `seed_mode` (`random`, `fixed`) and `batch_count` (1 to 8) come with FP; `increment` stays with 6a.
- [ ] **CORE-144:** until documents exist, `destination` accepts `asset` only and refuses the others.
- [ ] **CORE-146:** `image.generate`'s first form, and a new row `image.finish` (write, M1a). **IMG-187, IMG-140:** plan FP builds the refine pass of a whole picture, with both passes in the recipe; the rest stays with 6a.
- [ ] **CORE-164, CORE-130:** the extra model folders come with FP (PFP-R15). `misplaced` and `same_weights` stay with 6a.
- [ ] **IMG-100:** the shipped layer (PFP-R9). **IMG-099 and Appendix H:** the profile's shape (Task 9), the dialect `anima` (tags, sentences or both; no quality tags on the quick set).
- [ ] **Appendix H:** both tools, the run's rules (PFP-R1 to R6 and R13), the recipe's keys. **Appendix G:** the event and the finding.
- [ ] `lil dev spec-report` is clean.

### Task 2: Split `asset_tools.rs`

**Files:** `crates/lil-core/src/tools/asset_tools.rs` (4,003 lines); create `tools/asset_tools/{args,shared,import,signoff,restore,marks,links,trash}.rs` and `crates/lil-core/src/pipeline/candidate.rs`. `dev/diagnostics-allow.toml` (protected): divide the file's row, the total stays.

**Produces:**
```rust
// pipeline/candidate.rs — takes no `tools` type
pub struct NewFile { pub source: PathBuf, pub name: String, pub entry: Map<String, Value>, pub trust: Option<TrustRecord> }
pub struct NewRun<'a> { pub project: &'a str, pub asset_id: &'a str, pub asset_type: &'a str,
    pub files: Vec<NewFile>, pub recipe: Option<Value>, pub inputs: Vec<Value>,
    pub by: String, pub actor: Value, pub who: Writer, pub progress: String }
pub struct Staged { pub plan: RecordPlan, pub run_id: String, pub refs: Vec<String> }
pub async fn stage_run(store: &Arc<Store>, ws_id: &str, run: NewRun<'_>) -> Result<Staged, StoreError>;
```

- [ ] First commit, the move: along the file's own headings. Public names keep their paths by `pub use`. Prove the split.
- [ ] Second commit: `stage_candidate_run` keeps its checks for imports, collects and the inbox and calls `stage_run` for the rest. `stage_run` holds the asset's version lock from the run id until the plan is applied, as today. Adjust `by` and `actor` to the types the existing helpers return.
- [ ] Run `assets`, `inbox`, `trash`, `module_deps`, and the source-reading tests of `lil-testkit` that name the file.

### Task 3: Split the wiring in `server/mod.rs`

**Files:** `crates/lil-core/src/server/mod.rs` (2,606 lines); create `server/{asset_use,register,outputs,watch,thread}.rs` and what the start needs.

- [ ] First commit, moves only: `ServerAssetUse` with its helpers (161-417), the output folders (1884-1940), the watchers and sweeps (2167-2260), `CoreThread` (2264-2391).
- [ ] Second commit: the 980 lines of `start_serving_unboxed` become one function per phase, and the tools and job handlers are registered in `register.rs`. No function over 300 lines.
- [ ] The order of side effects stays. Proof: write the start's phases down from the old code first, then show in the report the same list from the new code, with the line of each.
- [ ] Run `lifecycle`, `engines`, `event_registry`, `module_deps`, `route_passes`.

### Task 4: A test that measured the clock

**Files:** `crates/lil-core/tests/picks.rs`, `crates/lil-core/src/tools/pick_log.rs`.

- [ ] `a_held_log_delays_a_mark_by_its_short_budget_only` failed on a slow machine because the mark took over 3 s. It must prove two things without a stopwatch: the mark answers while the log is still held, and the append was given `APPEND_BUDGET` and not the store's 10 s. `pick_log.append_failed` gets `budget_ms` for that; the event registry's row follows.
- [ ] By hand: give the append the store's budget, and see the test fail.

---

## Part B — ComfyUI

### Task 5: A client that suits both versions

**Files:** `crates/lil-core/src/engines/comfyui/{client,ws}.rs`; `crates/lil-testkit/src/{fake_comfy,comfy_shapes}.rs`; a new test file `crates/lil-core/tests/comfy_versions.rs`.

- [ ] Every HTTP route is called below `/api/`; both versions serve them there, and from 0.50.0 the bare ones are reported as outdated. The fake refuses a bare route, so a forgotten one fails a test. The websocket stays at `/ws`.
- [ ] Unknown message types and unknown keys are ignored: the fake sends `execution_meta` and a feature flag it never announced, and a prompt still ends well.
- [ ] From 0.48.0 `progress_state` calls a node `running` before it calls it `pending`. Progress never goes back, and the substatus never leaves "executing" for "queued".
- [ ] Run `comfy_client`, `comfy_observe`, `engines`, `comfy_versions`.

### Task 6: Models outside the models folder

**Files:** create `crates/lil-core/src/engines/comfyui/model_folders.rs`; modify `inventory.rs`, `handler.rs` (the model check only), `graph.rs` (its rule about other folders); test `crates/lil-core/tests/model_folders.rs`.

**Produces:**
```rust
pub struct ModelFolder { pub kind: String, pub dir: PathBuf }        // kind: "checkpoints", "loras", …
pub struct ModelFolders { pub main: PathBuf, pub extra: Vec<ModelFolder>, pub unread: Vec<PathBuf> }
pub fn model_folders(root: &Path, args: &[String]) -> ModelFolders;
```
`ModelFile::path` of an extra file is `<kind>\<path below the folder>`, as if it stood below `models`; `ModelFile` gains `dir: Option<PathBuf>`, the folder it is really in.

- [ ] Tests first: the file in the root is read, and each one that `--extra-model-paths-config` names, in both spellings of the flag; `base_path` with `~`, with a relative path and left out; several folders under one key, one per line; `is_default` and `custom_nodes` are ignored; a folder that is listed twice, or is a link to another one, gives each file once.
- [ ] A YAML file that can't be read, or a folder that doesn't exist, goes to `unread`: the inventory carries on, and the model check doesn't refuse a model on such an engine, as today.
- [ ] The model check no longer steps aside only because an extra file exists. `--base-directory` and `--models-directory` still make it step aside.
- [ ] Cached hashes of files in a folder that can't be read just now are kept.
- [ ] Run `comfy_observe`, `engines`, `model_folders`.

### Task 7: The move to ComfyUI 0.49.3

Needs the owner's yes, and time on the graphics card. The controller does the steps on the PC; an implementer does the files.

**Files:** create `tools/pins/comfyui.toml`, `docs/research/2026-12-comfyui-0.49.md` and `crates/lil-testkit/fixtures/comfyui/0.49.3/`; modify `comfy_shapes.rs`, `fake_comfy.rs`, `spikes/webengine/`, and the spec's lines that name the tested version.

- [ ] The second ComfyUI stands beside the first, in its own folder with its own Python, at commit `a75193d3fb7218b5bc53d8be6f2542a6cbcc5def`, with PyTorch 2.14.1+cu130. It listens on 127.0.0.1:8189, with `--disable-assets`, and shares the models by an extra-paths file. The first one isn't changed.
- [ ] The frontend checks of `spikes/webengine/` pass on frontend 1.61.21: load a graph in a new tab, read it back, compare. `loadGraphData` queues its loads since 1.58.5; the script waits for the result, not for a time.
- [ ] Six checks on the new version, each written into the note with its result: (1) image to image at denoise 0.65 differs from its input, for each model in use; (2) a picture after a run that changed the sampling schedule equals the one after a fresh start; (3) ten runs in a row of the largest model, timed, without a stall; (4) the desktop stays smooth, or the note says which flag cures it; (5) a cancel in the middle, then a good run; (6) every node class that the adapter uses exists.
- [ ] `lil test --real --record` records the new shapes. The drift from 0.42.1 is listed in the note, and the fake serves the new shapes.
- [ ] The pin file holds the version, the commit, the frontend, PyTorch and the date. A test in `lil-testkit` fails when the pin and the newest recorded folder differ.
- [ ] If a check fails: report it. The first ComfyUI stays the tested one, and the move leaves the plan.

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
- [ ] After the decision: `docs/research/2026-12-local-image-models.md` with the result, without hardware names or personal remarks; the profile's `best_for`; a further adapter as a task of its own, if the owner wants one.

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
pub struct LicenceNote { pub name: String, pub url: Option<String>, pub note: String, pub read: String }
pub struct ProfileFile { pub role: FileRole, pub folder: String, pub name: String, pub size: u64, pub sha256: String }
pub enum FileRole { Model, TextEncoder, Vae, FinishModel, Upscaler }
pub struct PassSettings { pub steps: u32, pub cfg: f64, pub sampler: String, pub scheduler: String,
    pub prefix: String, pub negative: String }
pub struct FinishSettings { pub pass: PassSettings, pub scale: f64, pub denoise: f64 }
pub struct SizeRules { pub multiple: u32, pub min_side: u32, pub max_side: u32, pub presets: Vec<(u32, u32)> }
pub struct AddOn { pub sha256: String, pub size: u64, pub name: String, pub strength: f64 }
pub struct ModelProfile { pub schema_version: u32, pub adapter: String, pub dialect: String, pub best_for: Vec<String>,
    pub files: Vec<ProfileFile>, pub draft: PassSettings, pub finish: Option<FinishSettings>,
    pub size: SizeRules, pub loras: bool, pub add_ons: Vec<AddOn>, pub licence: LicenceNote }
impl ModelProfile { pub fn parse(data: &Value) -> Result<ModelProfile, ProfileError>; }
pub fn profile_hash(data: &Value) -> String;
```

- [ ] An old `models.yaml` reads as before. An unknown status, or a date that isn't one, drops that field with a warning and keeps the entry.
- [ ] `parse` refuses, each with a sentence that names the field: an unknown adapter, a missing `Model`, `TextEncoder` or `Vae`, a hash that isn't one, a `finish` without `FinishModel` and `Upscaler`, a preset that breaks the size rules, a number that isn't finite, a folder or file name that leaves its folder. Unknown keys are kept in the resource and don't fail.
- [ ] `profile_hash` is the SHA-256 of the canonical JSON: it changes with any value and not with the order of the keys.

### Task 10: Which profile, and is it there

**Files:** create `crates/lil-core/src/image/{mod,profiles}.rs` and `crates/lil-core/profiles/anima.json`; modify `resources/{mod,tools}.rs`, `lib.rs`, `crates/lil-core/tests/module_deps.rs`, `dev/diagnostics-allow.toml` (protected); test `crates/lil-core/tests/image_profiles.rs`.

**Produces:**
```rust
pub struct Chosen { pub id: String, pub name: String, pub scope: ResourceScope, pub hash: String, pub profile: ModelProfile }
pub struct Installed { pub files: Vec<(FileRole, String)>, pub add_ons: Vec<(String, f64)> }   // names as ComfyUI's loaders take them
pub enum State { Installed(Installed), Missing(Vec<MissingFile>), Unknown }
pub struct MissingFile { pub name: String, pub size: u64, pub folder: String }
pub async fn choose(ctx: &…, wanted: Option<&str>) -> Result<Chosen, ErrorBody>;
pub async fn state(comfy: &Comfy, profile: &ModelProfile, pass: Pass) -> Result<State, ErrorBody>;   // Pass::Draft | Pass::Finish
```

- [ ] `anima.json` names these files. Before the merge, each hash is compared once more with its publisher's page.

| Role | Folder | File (`.safetensors`) | Bytes | SHA-256 |
|---|---|---|---|---|
| model | `diffusion_models` | `anima-turbo-v1.2` | 4,182,230,656 | `61399914175858db09b03f329a93193277a8e682077695b5ee006c12fb22be21` |
| text encoder | `text_encoders` | `qwen_3_06b_base` | 1,192,135,096 | `cd2a512003e2f9f3cd3c32a9c3573f820bb28c940f73c57b1ddaa983d9223eba` |
| VAE | `vae` | `qwen_image_vae` | 253,806,246 | `a70580f0213e67967ee9c95f05bb400e8fb08307e017a924bf3441223e023d1f` |
| finish model | `diffusion_models` | `GleamPaletteANIMA_v3` | 4,182,230,672 | `db66dc386319a6dbb203ecfa3c15c832e695105a15d47054580d37bcc24431a7` |
| upscaler | `upscale_models` | `2x-AnimeSharpV4_RCAN` | 31,053,198 | `6470bb91d6622d6acdff81132c1a8615b961b919ce2b9a01ce993378500cfbe1` |

- [ ] Its settings. Draft: 8 steps, CFG 1.0, `euler`, `simple`. Finish: 12 steps, CFG 4.5, `euler`, `simple`, denoise 0.35, scale 1.5. Sizes: multiples of 16; 1024×1024, 832×1216, 1216×832, 1344×768. The licence note says that the model is for non-commercial use and the pictures for any (IMG-189).
- [ ] `choose`: the one asked for, else `models.image_generate` of the project and then the workspace, else `anima`. An id that names no profile is `resource.unknown` and lists the ids there are; it never falls back in silence.
- [ ] `ResourceScope` gets `Shipped`. `resource.list` and `resource.get` show it; `resource.save` makes a personal one of the same id; `resource.delete` refuses it. The wire type changes, so `PROTOCOL` goes up by a minor step with its golden hash.
- [ ] `state`: a file is installed when one of its size in the right folder has its hash. Size first; the cached hash next; reading the file last (PFP-R11). A file with the right name and another content is missing. An engine that isn't configured, or folders that can't be read, is `Unknown`.
- [ ] `model.missing` names each file with its size and folder, and says where to put it. The row of the allow list goes down by one.
- [ ] An add-on that is missing gives the same error; it is never left out in silence.

### Task 11: The Anima adapter

**Files:** create `crates/lil-core/src/image/adapters/{mod,anima}.rs`, the test `crates/lil-core/tests/image_adapters.rs` with its golden files `tests/image_adapters/anima_{draft,draft_add_ons,finish}.json`.

**Produces:**
```rust
pub const ANIMA_VERSION: u32 = 1;
pub struct Draft<'a> { pub prompt: &'a str, pub negative: &'a str, pub width: u32, pub height: u32, pub seed: u64 }
pub struct Finish<'a> { pub draft: Draft<'a>, pub picture: PathBuf }
pub fn draft_graph(p: &ModelProfile, files: &Installed, d: &Draft<'_>) -> Result<Value, ErrorBody>;
pub fn finish_graph(p: &ModelProfile, files: &Installed, f: &Finish<'_>) -> Result<(Value, Vec<PromptInput>), ErrorBody>;
```

- [ ] The draft: the three loaders, the add-ons in their order, both texts, an empty latent, one sampler, decode, `SaveImage`. Only node classes that ComfyUI itself brings.
- [ ] The finish: load the picture, the upscaler, scale by Lanczos to `scale` times the draft and to the size rule, encode, sample at `denoise` with the finish model, decode, save.
- [ ] Golden files with invented file names; a test lists every node class the graphs use, for Task 7's check.
- [ ] A property test: any text (quotation marks, line breaks, emoji, `<`, `\`, 20,000 characters) comes back out of the graph unchanged; no text becomes a node or a reference.
- [ ] At CFG 1 the negative text has no effect; the graph then uses an empty one, and the recipe says so.

### Task 12: `image.generate`

**Files:** create `crates/lil-core/src/image/{generate,recipe,tools}.rs` and `crates/lil-core/src/engines/comfyui/one_prompt.rs`; modify `handler.rs` (move only), `server/register.rs`, `events/` for the new event, `diagnostics/` for its detector; tests `crates/lil-core/tests/image_generate.rs` and `image_generate_restart.rs`.

**The tool:**
```
image.generate {prompt, negative?, width, height, seed_mode?: "random"|"fixed", seed?, batch_count?: 1..8,
                profile?, project?, asset_id?, destination?: "asset"} → {job_id, project, asset_id, profile, seeds}
```
The job's result: `{run_id, ref, requested, made, stopped?: {why: "cancelled"|"failed", code?}, warnings?, handoff}`.

- [ ] The move: what `Attempt` does for one prompt (check, upload, post, follow, take the outputs) goes to `one_prompt.rs` and serves both handlers. `comfy.prompt` behaves as before; its tests don't change. `handler.rs` gets shorter.
- [ ] Refused before a job exists: an empty prompt, a size that breaks the rules (PFP-R14), `fixed` without a seed, a seed over the limit, a count outside 1 to 8, another destination, an unknown project, an asset of another type than `image`, a damaged manifest, a missing model.
- [ ] Tests on the fake: count 3 gives one run with three takes and three seeds; `fixed` 7 gives 7, 8 and 9; an existing asset gets a new round; no project given means the default project; the recipe builds the same graph again.
- [ ] Stopping (PFP-R2): cancelled before the first picture; after the first of three; out of memory at the second after the ladder of CORE-163; the engine lost at the second; ComfyUI answering with a graph error at the first. In each: what is in the run, what the job says, that nothing of the job is left in ComfyUI or in staging, and the finding only where a picture failed.
- [ ] Restart (PFP-R3) at each fail point of the job: exactly one run at the end, with the seeds of the request.
- [ ] A request of an agent waits behind yours, by `Priority::for_caller`. The estimate key covers the profile, size and count, not the prompt or the seeds.
- [ ] A test searches every log line, event, finding and the diagnostics bundle of a run for a marked prompt and finds none.
- [ ] Somebody who hasn't seen the code writes the scenarios for stopping and restarting from the spec (QA-022).

### Task 13: The Generate panel

**Files:** create `apps/lil-ui-kit/qml/panels/generate/{GeneratePanel,SizeField,SeedField,ModelField,RunStatus}.qml` and `generateCall.js`; modify `qml/shell/Panels.js` (one entry at the end), `crates/lil-qt/src/shortcuts.rs` (`Ctrl+G`, `panel.generate`), `apps/lil-ui-kit/tests/CoreShapes.js`; tests `tst_generate.qml`, `grab_generate.qml`.

- [ ] The entry: `{id: "generate", title: "Generate", …, area: "right", action: "panel.generate", wantsStateDir: true, sharedState: true, wantsShown: true}`. It isn't the front tab.
- [ ] The fields: prompt (several lines; Ctrl+Enter sends), negative only when the profile's CFG is above 1, size (the presets and two numbers, corrected on leaving the field), seed (random or fixed; after a run "use this seed"), count (1 to 8, starts at 4), model (name, the hint, installed or missing).
- [ ] After the first run: "Add to the last picture as a new round", off at first.
- [ ] States: no ComfyUI set up; a file missing (its name, size and folder); starting; waiting behind other work; "Picture 2 of 4" with the preview; done, with "Open in Review"; stopped early, with the count and the reason; failed. Cancel is there from the click on. A second request while one runs is allowed and waits.
- [ ] When the panel or the app closes, the job goes on; the panel finds its last job again when it opens.
- [ ] The prompt and the settings come back after a restart from the panel's state file, not from a log.
- [ ] "Open in Review" shows the new run: `shell.openPanelOn("review", "showView", {ref, view: "grid"}, true)`.
- [ ] Keyboard order, names for screen readers, and pictures of every state in both themes with 30 % longer texts.

### Task 14: Finish this one

**Files:** create `crates/lil-core/src/image/finish.rs`; modify `image/tools.rs`, `recipe.rs`, `server/register.rs`; the button in `apps/lil-ui-kit/qml/panels/review/SignoffBar.qml` and in `generate/RunStatus.qml`; tests `crates/lil-core/tests/image_finish.rs`, `tst_generate.qml`, `tst_review.qml`.

**The tool:** `image.finish {ref} → {job_id, project, asset_id, profile}`, where `ref` is one take of a run that `image.generate` made.

- [ ] The finish uses the prompt, the seed and the profile of the draft's recipe. When the profile has changed since, the present one is used and a warning says so.
- [ ] Refused before a job exists: a take from elsewhere (it has no such recipe), a rejected or trashed run, a file that no longer matches its hash, a profile without a finish, a missing finish model or upscaler.
- [ ] The result is a new round with one take, `from` the draft, `inputs: [{ref, role: "draft"}]`, and both passes in the recipe (IMG-140).
- [ ] The button says "Finish this one". It is there only for a take that can be finished; when a file is missing, its tip names the file. The panel stays usable meanwhile.
- [ ] This task can leave the plan without a change to the others.

---

## Part E — the end

### Task 15: The whole way, once for real

- [ ] `crates/lil-core/tests/real_generate.rs`, run by `lil test --real`: a neutral prompt gives a picture with its recipe; the same seed gives the same picture on the same engine; a finish gives a larger one that differs from the draft.
- [ ] Mutation tests (`cargo-mutants`) of `image/generate.rs`, `image/finish.rs`, `one_prompt.rs` and `pipeline/candidate.rs`. Every survivor gets a test or a reason in the report.
- [ ] The owner tries the panel once: is it clear, and are the defaults right?
- [ ] The roadmap's row for this plan, the pins, and what later plans take over: the Download button, the add-on list, the canvas parts of the panel and the runs' own files (6a); the face step (BR).
- [ ] A review of the whole branch, the targeted tests of every changed file, `lil dev spec-report`, the private-label check over the tree, then one PR that names its update lane.
