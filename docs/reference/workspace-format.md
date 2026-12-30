---
name: "manifest"
description: "LILITH (Latent Image & Likeness Instrumentality Toolchain Hub) reference I: workspace and project folder layout, lilith.yaml and project.yaml settings, the asset manifest JSON schema, candidate runs, sign-off and sealed versions, link syntax, status and staleness rules, library items, the job queue, the model and provider registries, the collections and redirects files, ComfyUI inbox entries, the usage log (registry/usage.jsonl) and user spending caps (suite.toml). Load when setting up a workspace or project, or writing or reading a manifest, run, link, library item, queue entry, registry entry, inbox entry or usage line."
user-invocable: false
---

# Appendix I — Workspace, projects and schemas

Path bases:
- `registry/`, `library/`, `inbox/` and `queue/` are relative to the workspace root.
- Paths in `project.yaml` and project-level files (such as `assets/`, `recipes/`, `style/`, `exports/`) are relative to `projects/<slug>/`.
- Inside a manifest, paths that start with `v<semver>/`, `candidates/`, `prompts/` or `masks/` are relative to the asset's own folder; all other paths are relative to the project folder.

## I1. Workspace layout

```
<workspace>/
  lilith.yaml                     # workspace settings and defaults (I2)
  .lilith/state.json              # active project, last session; {"active_project": "ember-knight"}
  .lilith/staging/                # scratch space for in-flight work (gitignored)
  .trash/                         # files deleted through the suite land here first (gitignored)
  registry/models.yaml            # models, files, hashes, settings, last_verified, fallbacks (I9)
  registry/providers.yaml         # hosted providers, endpoints, billing basis, balance checks (I9)
  registry/usage.jsonl            # every external or paid API call, one JSON object per line (I10)
  registry/collections.yaml       # saved searches and collections (I9)
  registry/redirects.yaml         # old asset names and where they went (I9)
  library/<kind>/<item_id>/       # promoted reusable items with manifests (I7)
  inbox/<import_id>/              # quarantine for imported files, one directory each; inbox.json (below)
  queue/jobs.jsonl                # asynchronous and long-running jobs (I8)
  projects/gallery/               # default project: a gallery project named "Gallery" (spec CORE-182)
  projects/<slug>/                # one folder per project (I3)
```

A workspace made before the rename to LILITH, with the `worldwright` plugin, has `worldwright.yaml` and `.worldwright/` instead. For one release the core still finds and reads it, writes its own state to `.lilith/`, and never renames or rewrites the old files.

Library kinds: `style-kits`, `palettes`, `characters`, `props`, `materials`, `audio`, `rigs`, `motions`, `fonts`, `ui-kits`, `loras`, `recipes`.

Keep the workspace under git, with LFS (or the configured VCS) for binaries. `.gitignore` covers `.lilith/`, `.trash/`, `inbox/*`, `projects/*/assets/*/candidates/` and `projects/*/assets/*/work/` (spec Appendix E). A project shared with others can be its own repository inside `projects/`.

Outside the workspace, the user-level file `%APPDATA%\LILITH\suite.toml` holds the user's spending caps (I10). It belongs to the user; agents read it and never write it.

**Inbox entries** (plan 4b clarification: spec Appendix H). The suite copies each new file an owned ComfyUI saves in its output folder to `inbox/<import_id>/<name>` (`import_id` is `in_<16 hex>`), and records it in `inbox/<import_id>/inbox.json` (owner decision 2026-12-12, spec CORE-179: from plan 6a an entry refers to the output file in place, where the engine wrote it, and the file is copied into the workspace only when it is kept; until then the copy described here stands):

```json
{"import_id": "in_0123456789abcdef", "source": "comfyui_output", "name": "ComfyUI_00012_.png",
 "original": "<engine root>\\output\\ComfyUI_00012_.png", "untrusted": true,
 "sha256": "…", "size": 1843200, "detected_utc": "2026-11-20T10:15:02Z", "media_kind": "image",
 "metadata": {"prompt": "…", "negative": "…", "model": "…", "seed": 184467, "untrusted": true},
 "metadata_state": "read", "state": "new", "state_utc": "2026-11-20T10:15:02Z"}
```

- `original` is the absolute path the file was found at. `sha256` is the copy's, and `null` for a refused file, which was never copied.
- `metadata` is read only from the PNG's `prompt` text chunk; `seed` is an unsigned 64-bit integer (0 to 2^64−1), and a negative or fractional seed is left out. `metadata_state` is `read`, `none` (not a PNG, or no `prompt` chunk), `too_large` or `unreadable`.
- `state` is `new`, `kept` or `dismissed`; `state_utc` is the time of its last change. `kept_as` (optional) is the ref `inbox.keep` imported it as.
- `refused` (optional) says why the file was listed and not copied: `too_large` (over 1 GiB), `link` (a reparse point, never followed), `path_invalid` or `instruction_surface`.
- A file is new when its output-relative name hasn't been seen, or when the file under a seen name is another one: another file id, or, where either has no file id, another size or last write. A seen name is looked at again only when its listed size or last write differs from its row, so a file re-created under a seen name with a new file id is new, even with the same bytes, once its size or last write differs. Only after a crash between an entry's `inbox.json` and its seen row is the entry adopted without a second listing; an `inbox_seen` row with the key `:taking:<path>`, written before `inbox.json`, records it.
- The output folder is the one ComfyUI saves in: the last `--output-directory <dir>` in the engine's `extra_args`, else `<dir>\output` of the last `--base-directory <dir>`, else `<root>\output`. Both `--flag value` and `--flag=value` are read, and a relative path is under the root; an abbreviation of either flag (such as `--output-dir`) stops an owned start, so write the flag in full. The output folder is resolved to its real location (any link at it or above it followed) when the watch starts, and files are listed and named from there; links below it are refused as `link` and never followed. The seed belongs to one folder, the last one watched: a start in any other folder (the first run, another output folder, or an earlier one chosen again) marks the files already in it seen and lists none of them; a start in the same folder, even one deleted and made again there, keeps the seed. If the output folder is later replaced, or points somewhere else, the watch starts again in the folder it then finds; a file reached through a folder that was swapped for a link is never copied or listed.
- Skipped, never inboxed: the suite's own job outputs (`lil_<16 hex>_*`) and OS metadata files (`Thumbs.db`, `desktop.ini`, `.DS_Store`, any case). A cloud-only placeholder is never read: it waits, unseen and with no entry, until it is on this machine.
- The copy is staged from a handle the inbox opened and checked (`Store::stage_from_file`), never from the path: the open doesn't follow a link at the last component, the file is inside the output folder, it is the file the scan saw, and it isn't a cloud-only placeholder. At most the listed size is staged; a source that grew waits again. A file that keeps changing while it is read is given up after 20 tries in a row, and a file that fails after 5.
- The name, the file and the metadata are untrusted data. `inbox.keep` imports the copy into an asset as untrusted, with trust source kind `inbox` (I5). Kept and dismissed entries go to the trash 30 days after `state_utc`.

**Local data.** The suite keeps some per-workspace data outside the workspace, in its local data folder; none of it is committed, and spec OPS-071 says which of it is backed up. The pick log, `picks.jsonl`, has one line per pick, reject, clear or sign-off you make in Review (plan 4b clarification: spec Appendix H). A line's `recipe` is a ref, `sha256:<hex>`: the SHA-256 of the run's `recipe` as JSON (`serde_json::to_vec`). The recipe itself is kept once, at `picks\recipes\<hex>.json`; the write is atomic and skipped when the file is already there. A run with no recipe has `recipe: null` and no file. When a deleted asset leaves the trash for good, the small copies and recipes of its lines are removed too, except one that another asset's line still names; the lines stay (owner decision 2026-12-18; spec CORE-176).

## I2. Workspace settings (`lilith.yaml`)

```yaml
name: My LILITH
created: 2026-10-12
id: 0f3a9c2e5b7d4186                # the workspace id; written by the suite, keep it when you move the folder
defaults:                         # inherited by every project unless it overrides them
  vcs: git+lfs
  models: {}                      # default model per task, e.g. {concept: qwen-image-2512, video: seedance-2.5}
hardware: {gpu: "Example GPU 24GB", vram_gb: 24, ram_gb: 64, detected: 2026-10-12}
routing: {litellm_proxy: null}    # e.g. http://127.0.0.1:4000 when configured
comfyui: {url: "http://127.0.0.1:8188"}
tools: {}                         # local install locations (not secrets)
```

`id` is the workspace id: 16 lowercase hex characters, which the suite writes when it creates the workspace, or the first time it opens or registers an existing one without it (spec QA-038). It names the workspace in `lil://<id>/…` refs and keys its local data folder, so a moved workspace keeps both. A missing or malformed `id` stands for the hash of the folder's path. A copy of a registered workspace, registered beside it, is given its own `id`.

`defaults.models` keys are task names from the routing matrix (Appendix A7) or module IDs; values are `registry/models.yaml` IDs. An empty map means "use the routing matrix". The value of `image_generate` is the id of a model profile (spec IMG-102).

## I3. Project layout

```
projects/<slug>/
  project.yaml                    # project settings (I4)
  progress.md                     # work log: done, next, open questions
  style/bible.md                  # art and audio direction, "never" list; versioned
  style/palette.gpl               # locked palette
  style/refs/                     # reference images
  plan/assets.csv                 # asset plan (Appendix F1); reserved; not read by the core
  plan/schedule.md                # reserved; not read by the core
  plan/open-questions.md          # reserved; not read by the core
  assets/<asset_id>/<asset_id>.manifest.json
  assets/<asset_id>/candidates/<run_id>/...   # generation runs (gitignored)
  assets/<asset_id>/v<semver>/...             # sealed signed-off versions, with manifest.snapshot.json
  assets/<asset_id>/prompts/ masks/           # per-asset recipe inputs
  recipes/                        # project-specific ComfyUI API workflows, Blender and engine scripts
  qa/<asset_id>/<version>/        # QA reports, contact sheets, turntables
  exports/<target>/...            # engine-, app- or store-ready files
  release/                        # store kit, trailers, press kit (F2)
  datasets/<name>/                # LoRA training sets plus dataset manifests
  CREDITS.md
```

Every project type uses the same layout; avatars, personal images and videos are assets like any other, with `type` set accordingly (for example `avatar_vrm`, `image`, `video`). Folders a project doesn't need can be left out.

**Default project and the `media` type** (owner decision 2026-12-18; spec CORE-182). A new workspace's default project has type `gallery`, slug `gallery` and name "Gallery" (`projects/gallery/`), where work lands when no project is chosen; that holds already, before plan 6a. The gallery behaviour (keeping a take with one key, no export or release steps) comes with plan 6a. A workspace with only `projects/sketchbook/project.yaml` (an older workspace, with no `projects/gallery/project.yaml`) keeps using `sketchbook` as its default project. The `media` type is withdrawn: `project.create` doesn't accept it for a new project, and a project whose `type` is `media`, and the `projects/sketchbook/` project an older workspace has, is read as a gallery project and keeps its name (before plan 6a the core reads no project type, so it is simply read as it is); nothing on disk is rewritten, and there is no migration step.

**Reserved names** (CORE-178; plan 4b clarification: spec Appendix H). `plan/assets.csv`, `plan/schedule.md` and `plan/open-questions.md` are reserved; not read by the core. The asset type names `feature`, `level` and `system` are reserved too.

**Legacy folders.** Asset folders created before the candidates layout may keep candidates, derived files and the chosen file together in `v1.0.0/`, with no `candidate_runs` in the manifest, and may have extra folders from older layouts. Read them as they are. Don't move or restructure their files unless the user asks; new work on such an asset starts a new run in `candidates/`.

## I4. Project settings (`project.yaml`)

```yaml
name: Ember Knight
slug: ember-knight
type: game               # game | asset-pack | vtuber | animation | audio | gallery | custom  (gallery: already the default project's type; its behaviour from plan 6a, spec CORE-182)
status: active           # active | paused | archived
engine: godot-4.7        # godot-4.x | unity-6.x | unreal-5.x | bevy | defold | web | none
engine_project_path: ../../../ember-knight-godot   # engine repository Engine Bridge copies exports into (relative to this folder, or absolute); null if none
platforms: [pc]          # pc, console, mobile, handheld, vr, web
style_bible: style/bible.md
style_version: 2         # raise when the bible changes in a way that affects existing assets
modules: [direction, style, concept, 2d, world, 3d, materials, rig-animation, type-ui,
          audio, voice, narrative-localization, engine-bridge, release]
pipeline:
  skip_stages: []        # stage IDs: intake, plan, generate, repair, check, review, export, record, report
                         # e.g. [export] for a project with nothing to export; check and record can't be skipped
  extra_reviews: []      # optional extra reviews in the review stage, e.g. [{by: user, types: [character_3d]}]
  auto_approve: []       # asset types the gates may sign off on their own
links: [lib:pal_ember, proj:ember-knight]   # sources this project may draw on; a new lib: or proj: source
                         # needs the user's OK the first time, and is then added here
vcs: git+lfs             # git+lfs | perforce | unity-vc | diversion | none
hardware: inherit        # or a profile like the workspace's, e.g. to plan a project for a smaller GPU than this PC's
created: 2026-10-12
```

**Reserved keys** (CORE-178; plan 4b clarification: spec Appendix H). `engine`, `engine_project_path`, `platforms` and `vcs` are reserved; not read by the core. No plan has chosen their values yet. `pipeline.extra_reviews`, and stage IDs the core has no stage for (CORE-054), are reserved; not read by the core.

Keys that are left out inherit the workspace `defaults`; a project can override any of them, including `models`. Module IDs: `direction`, `style`, `concept`, `2d`, `world`, `3d`, `materials`, `rig-animation`, `type-ui`, `audio`, `voice`, `narrative-localization`, `video`, `avatar`, `hub-imports`, `training`, `engine-bridge`, `release`. `hub-imports` and `training` are workspace-wide and always available.

## I5. Asset manifest (`<asset_id>.manifest.json`)

```json
{
  "asset_id": "chr_knight",
  "project": "ember-knight",
  "module": "3d",
  "version": "1.4.0",
  "approved_version": "1.3.2",
  "parent_version": "1.3.2",
  "type": "character_3d",
  "status": "in_review",
  "status_reason": null,
  "style_bible": "style/bible.md#knights",
  "inputs": [
    {"ref": "chr_knight_concept@1.2.0", "role": "concept"},
    {"ref": "lib:pal_ember@2.0.0", "role": "palette"},
    {"ref": "style@2", "role": "style"}
  ],
  "pinned_inputs": [],
  "recipe": [
    {"step": "concept", "tool": "comfyui", "model": "Qwen-Image-Edit-2511",
     "model_sha256": "…", "seed": 184467, "prompt_ref": "prompts/knight.txt",
     "references": ["style/refs/knight_front.png"], "graph": "recipes/concept_v2.api.json",
     "ran_on": "local"},
    {"step": "mesh", "tool": "trellis2", "model": "microsoft/TRELLIS.2-4B",
     "seed": 9921, "input": "chr_knight_concept@1.2.0", "notes": "geometry only; texture baked in Blender"},
    {"step": "retopo_lod", "tool": "blender", "version": "5.2",
     "script": "recipes/retopo_lod.py", "params": {"tri_budget": [12000, 4000, 1200]}},
    {"step": "rig", "tool": "unirig", "human_review": true}
  ],
  "candidate_runs": [
    {"run_id": "r_20261012_0931", "path": "candidates/r_20261012_0931/", "status": "open",
     "created": "2026-10-12T09:31:00Z", "target_version": "1.4.0",
     "recipe": {"step": "material:helmet.roughness", "tool": "comfyui",
                "graph": "recipes/roughness_inpaint.api.json", "mask": "masks/helmet_uv.png"},
     "files": [
       {"path": "candidates/r_20261012_0931/helmet_rough_a.png", "seed": 77, "role": "candidate"},
       {"path": "candidates/r_20261012_0931/helmet_rough_b.png", "seed": 78, "role": "candidate"},
       {"path": "candidates/r_20261012_0931/helmet_rough_b_fix.png", "seed": 78, "role": "repair",
        "from": "helmet_rough_b.png"},
       {"path": "candidates/r_20261012_0931/chr_knight.glb", "role": "derived",
        "from": "helmet_rough_b_fix.png"}
     ],
     "qa": {"chr_knight.glb": {"gltf_validator": "pass", "vision_score": 0.9}},
     "usage": {"job_ids": [], "est_cost": 0, "cost": 0, "currency": "USD"},
     "selected": null, "signed_off": null}
  ],
  "routing": [
    {"step": "concept_escalation", "via": "openrouter", "model": "…", "provider": "…",
     "job_id": "j_20261010_0003", "cost": 0.04, "currency": "USD"}
  ],
  "environment": {"gpu": "Example GPU 24GB", "driver": "…", "cuda": "…", "torch": "2.x",
                  "comfyui": "v0.39.2", "custom_nodes": {"<id>": "<commit>"}},
  "partial_edits": [
    {"version": "1.4.0", "scope": "material:helmet.roughness", "mask": "masks/helmet_uv.png", "seed": 77}
  ],
  "repairs": [
    {"version": "1.3.1", "defect": "non_manifold_edges", "detector": "trimesh",
     "fix": "manifold3d union", "result": "pass"}
  ],
  "human_edits": [
    {"path": "v1.3.2/knight_albedo.png", "sha256": "…", "author": "alex",
     "date": "2026-10-09", "note": "hand-painted crest"}
  ],
  "locks": ["v1.3.2/knight_albedo.png"],
  "budgets": {"tris_lod0": 12000, "texture_px": 2048, "materials": 1, "bones": 54},
  "qa": {"mesh_manifold": "pass", "uv_overlap_pct": 0.0, "texel_density_ok": true,
         "gltf_validator": "pass",
         "vision_review": {"model": "claude-haiku-5-5", "score": 0.91, "notes": "…"}},
  "hashes": {"v1.3.2/chr_knight.glb": "sha256:…"},
  "exports": [{"engine": "godot-4.7", "format": "glb", "path": "exports/godot/chr_knight.glb",
               "placed_path": "<engine_project_path>/assets/characters/chr_knight.glb",
               "axis_conversion": "Z-up→Y-up", "scale": 1.0}],
  "cost_usd": 0.42,
  "created": "2026-10-11T12:00:00Z",
  "updated": "2026-10-12T09:40:00Z",
  "unverified_fields": []
}
```

`budgets` here are performance budgets (triangles, texture size), not money.

**Version fields**
- `approved_version`: the last sealed version, or `null` if nothing has been signed off yet.
- `version`: the version the next sign-off will create. When new work starts on an asset, set it by the bump rules; right after a sign-off it equals `approved_version` until new work starts.
- `parent_version`: the sealed version the current work builds on.

**Version numbers**
- Major: silhouette or style change.
- Minor: partial regeneration.
- Patch: export or QA fix.

**Candidate runs**
- Each generation run gets its own folder, `candidates/<run_id>/` (gitignored), and one entry in `candidate_runs[]`. Run IDs look like `r_<yyyymmdd>_<hhmm>`; add a suffix if two runs start in the same minute.
- A run records: `run_id`, `path`, `created`, `target_version`, the `recipe` (or the recipe step it runs), `files[]` (each with `path`, `seed` where one applies, `role` and, for `derived`, `repair` and `preview` files, `from`), `qa` results, `usage` (the run's `job_ids`, `est_cost`, `cost`, `currency`) and `status`.
- A run may also record (plan 4b clarification: spec Appendix H): `actor` (who made it, below); `inputs`, `[{ref, role, sections?}]`, the run's own inputs; and `restored_from`, the version a restore copied (`"1.3.2"`). A run in a project with a `style_bible` gets `{"ref": "style@<current>", "role": "style"}` in its `inputs`, unless it already has a `style@<n>` input.
- File roles: `candidate` (straight from the generator), `derived` (made from another file in the run: cutouts, upscales, conversions, exports), `repair` (a fixed version of another file) and `preview` (an image that stands for its take's primary when that file has no thumbnail of its own).
- Run status: `open` (still in play), `selected` (a file from it was signed off) or `rejected`. A run with no `status` is read as open.
- Runs are never edited after sign-off, apart from their status and `trashed_utc`, which the suite sets when it moves a rejected run's folder to trash (plan 2b clarification: spec Appendix E).
- From plan 6a (design review 2026-12, spec CORE-023), a run's heavy parts, its `recipe`, `qa` and `usage`, go in one tracked file per run beside the manifest, `runs/<run_id>.json`, and the manifest keeps `run_id`, `status`, `signed_off` and `files[]` with their marks. A manifest that still holds them inline is read as before.
- (plan FP, 2026-12-30) A run the suite generates holds its recipe inline in the manifest until then. Its keys, and those of its `files[]`, are in spec Appendix H ("Picture recipes", "Picture jobs"). An asset it creates for such a run is named `img_<yyyymmdd>_<hhmm>_<xxxx>`: the moment in UTC and four random hex digits.

**Takes** (plan 4b clarification: spec Appendix H)
- A take is one output of a run: its primary file plus optional companions. A file's `take` (1-based) groups it, and `primary: true` marks one file per take.
- A take's marks live on its primary file's entry: `flag` (`"pick"` or `"reject"`) and `rating` (0–5). They change only while the run is `open`.
- A run in which no file has `take` reads as: each `candidate` file is its own take, numbered in file order, and a `derived`, `repair` or `preview` file joins the take of its `from` file as a companion.
- A take whose primary has no thumbnail of its own takes its thumbnail from its `preview` file.

**Sign-off**
- The user, the suite's assistant or Claude Code may sign off. There's no approval gate; record who did it.
- Steps:
  1. Move the chosen file or files from the run into a new `v<version>/` folder. Copy instead of moving when other files in the run were derived from them.
  2. Record their hashes under `hashes`.
  3. Set `approved_version` to `version`, set `status: approved`, set the run's `status: selected`, `selected` (the chosen file names) and `signed_off: {"by": "user" | "assistant" | "claude-code" | "cli" | "auto", "date": "…", "version": "1.4.0"}`. Mark other open runs for that version `rejected` unless the user wants to keep them open. A restore as a new version is the exception: its sign-off leaves the other open runs as they are, neither rejected nor pinned (plan 4c clarification: spec Appendix J).
  4. Write `v<version>/manifest.snapshot.json`: a copy of the manifest as it stands after step 3, without `notes` and `notes_seq` (plan 4c clarification: spec Appendix J).
- From then on the `v<version>/` folder is sealed: never write into it again. Fixes and changes go into a new run and a new version.
- `signed_off` may also hold (plan 4b clarification: spec Appendix H):
  - `by: "auto"` for a sign-off the gates made on their own (`pipeline.auto_approve`);
  - `via: {task_id?, conversation_id?, rule?}`;
  - `takes: [n]`, the takes signed off, and `companions: [name]`, the chosen takes' other files; `selected` then lists the takes' primaries first, in take order;
  - `auto_pick: {picked, reason: "vision_score" | "lowest_seed", candidates: [{file, gates: {<name>: "pass" | "fail"}, vision_score?, vision_reason?}]}`, why an automatic sign-off picked that file;
  - `overrides_auto_pick: {version, picked}`, on your sign-off that replaced an automatic pick.

**Marks and the status log** (plan 4b clarification: spec Appendix H). All optional:
- `tags: [string]`: trimmed, 1–64 characters each, at most 64; compared case-insensitively, and a duplicate in another case is dropped on write.
- `rating`: 0–5; absent is 0 (unrated).
- `label`: `red`, `yellow`, `green`, `blue` or `purple`; absent is none.
- `status_log: [{from, to, by, utc, via?, reason?}]`, newest last, at most 50 (the oldest drops). `by` is `user`, `assistant`, `claude-code`, `cli`, `auto` or `core`; `via` is `{task_id?, conversation_id?, rule?}`; `reason` is `{code, ref?, note?}`. Every status change appends one entry in the same manifest edit. `reason` is required when `to` is `blocked` (`{code: "blocked", note}`), filled when the suite sets `stale` (`{code: "input_changed", ref}`), and a restore as a new version writes `{code: "restored", ref: "<asset_id>@<version>"}`.
- `status_before_deprecated`: the status to return to when the asset is no longer deprecated, beside `status_before_stale` and `status_before_blocked`.

**Attribution** (plan 4b clarification: spec Appendix H)
- `actor` is `{kind, task_id?, conversation_id?, session_id?}`, with `kind` one of `owner`, `tether`, `director`, `claude_code`, `cli` or `core`. Runs, takes (their files), `human_edits[]` entries and redirects (I9) record the `actor` that made them.
- A `human_edits[]` entry with an agent's `actor` is an agent edit, not a hand edit. `relabelled: {utc}` records when you marked an older entry as an AI edit.

**Trust** (plan 4b clarification: spec Appendix H)
- `trust: {<asset-relative path>: {state, sources, sha256?, marked_trusted?}}`: `state` is `trusted` or `untrusted`; `sources` is `[{kind, ref}]` with `kind` one of `import`, `collect`, `inbox` or `derived`; `marked_trusted` is `{utc}`. The `ref` of an `import` or `collect` source is the file name it came in under, never a path, and `sha256` is the hash of the file brought in; an `inbox` record has no `sha256`, and a record without it still reads (spec Appendix H).
- Imported, collected and inbox files are recorded `untrusted` with their source. Sign-off, restore, copy and derived files carry the record with them. Only your own "Mark as trusted" in the app makes a file trusted.
- A file with no entry was made by the suite and counts as trusted; so do files imported before plan 4b.

**Region notes** (CORE-180; plan 4c clarification: spec Appendix J)
- `notes: [{id, target, region?, text, state, by, utc, resolved?}]`, optional. `id` is `n_` and 8 lowercase hex digits; `target` is `{version}` (a sealed version's display file), `{version, file}` (another file that version holds, by its path in the version folder) or `{run_id, file}` (a file of a candidate run, by its path in the run folder); `region` is `{kind: "point", x, y}` or `{kind: "rect", x, y, w, h}`, fractions of the picture from 0 to 1 from its top left (`x + w` and `y + h` at most 1), absent for a note on the whole file; `text` is 1–2,000 characters, stored trimmed; `state` is `open` or `resolved`; `by` is the `actor` that wrote the note (Attribution); `resolved` is `{by, utc, in_version?}`, where `in_version` is the approved version when that is later than the note's version.
- `notes_seq`: the highest note number ever given out. The next note's number is one more than the larger of `notes_seq` and the highest stored id, so a removed note's id never returns. Only a stored id of exactly that shape feeds the next number; when the next number would pass `n_ffffffff` the asset takes no new note (`manifest.needs_repair`). An absent `notes_seq` is 0; a present one that is not a whole number from 0 (a JSON `u64`: not a float, a string, a negative, `null` or `1e20`) also takes no new note (`manifest.needs_repair`), while the notes stay readable, updatable and removable.
- A note counts while its target is a sealed version or a file of an open run; a note on a file of a closed run stays readable and doesn't count. An asset holds at most 500 counted notes.
- Sign-off moves the notes on every file it seals into the new version (the chosen files and the derived files the seal takes along with them, whether it names files or takes) in the same manifest edit: `{version}` for its display file, `{version, file}` for the others. Notes on the run's files it doesn't seal keep their target. The maintenance that moves a rejected run's files to the trash removes that run's notes in the same edit. A version's `manifest.snapshot.json` holds no `notes` and no `notes_seq`.
- An older `notes` value that is not a list (free text) is no region notes; the first note written moves it, unchanged, to `notes_text`, which the text search reads as it read a string `notes`. A note's own text is not searched.
- Each note change, and a sign-off that moves notes or changes the count, publishes `{kind: "notes_changed", id?, change, open_notes}` on the asset's topic and, with `asset_id`, on `project:<slug>`; a `note.update` that changes nothing publishes nothing. `open_notes` in an event is the count as that change left it; events of different calls on one asset can arrive out of the order of their writes, so a reader that shows the count re-reads it (the asset's summary or `asset.get`) rather than keeping the last event's number.

**Schema version.** The fields plan 4b added are all optional, and an older reader keeps unknown fields in place, so `schema_version` stays 1 (plan 4b ruling P4b-R2; ARCH-076).

**Reserved names** (CORE-178; plan 4b clarification: spec Appendix H). The manifest extension name `leases` and the field name `code_ref` are reserved; not read by the core.

**Secrets**
- Never store API keys, tokens or personal data in a manifest.

## I6. Links, status and staleness

**Link syntax** (used in `inputs`, `pinned_inputs`, recipe steps and `links`):

| Form | Points to |
|---|---|
| `<asset_id>@<version>` | An asset in the same project |
| `lib:<item_id>@<version>` | A library item |
| `proj:<slug>/<asset_id>@<version>` | An asset in another project |
| `style@<n>` | The project's style bible at version n |

In `project.yaml` `links`, list sources without versions: `lib:<item_id>` or `proj:<slug>`. `links` only declares which sources a project may use; dependencies are always found from the manifests' `inputs`.

**Status values:** `planned`, `in_progress`, `candidate`, `in_review`, `approved` (signed off), `exported`, `released`, plus the side states `stale`, `blocked` and `deprecated`. `candidate` is for an asset with no `approved_version` whose runs await review; once an asset has an `approved_version`, a new or open run leaves its status as it is, and the suite's index counts its waiting runs instead (design review 2026-12, spec CORE-023). For `blocked` and `stale`, set `status_reason` (for example `"input chr_knight_concept 1.3.0 signed off"` or `"waiting for the user to pick a palette"`).

**Staleness rule.** An asset is stale when an input's `approved_version` is now higher than the version in its ref, and that input isn't listed in `pinned_inputs`. A raised `style_version` makes nothing stale (owner decision 2026-12-18; spec CORE-048): a picture shows the style version it was made under, its `style@N` input, and a prompt compiled under an older version offers "recompile available".

The index derives this from the manifests' `inputs` and `pinned_inputs`, for inputs that name an asset it holds, by its own name or by an old name through `registry/redirects.yaml` (a pin counts by any of the asset's names), and reports it as `stale` on each asset in `assets.query` and `asset.get`, beside the stored `stale` status.

To find dependents, scan manifests for refs to the changed asset: in its own project for a plain ref; in every project for `lib:` refs to a library item and for `proj:<slug>/` refs to an asset in another project. Archived projects are skipped until restored. Process updates in topological order of the graph; a cycle is an error to report, not to resolve silently.

**Pinning.** `"pinned_inputs": [{"ref": "chr_knight_concept@1.2.0", "reason": "keeps the original silhouette", "by": "user", "date": "2026-10-12"}]`.

**Detached transfers** record their source in `origin` instead of `inputs`, so they never go stale: `"origin": {"project": "gallery", "asset_id": "img_lighthouse", "version": "1.0.0", "transferred": "2026-10-12"}`.

## I7. Library items

Each item lives at `library/<kind>/<item_id>/` with its versioned files and a manifest in the I5 schema plus:

```json
"origin": {"project": "ember-knight", "asset_id": "chr_knight", "version": "1.4.0", "promoted": "2026-10-12"},
"library": {"kind": "characters", "tags": ["knight", "stylized"]}
```

Who uses an item isn't stored on the item; find it by scanning manifests for `lib:` refs (I6). Item IDs are unique across the library; if a promoted asset's ID is already taken by an item from another project, prefix it with the project slug (`ember-knight_chr_knight`). Promoting a later version of the same asset adds that version to the existing item.

Promotion copies a sealed version; it never moves it. The manifest, recipe and inputs are carried over unchanged. Candidate runs aren't promoted.

## I8. Job queue (`queue/jobs.jsonl`)

One JSON object per line; append a new line for every state change, and read the latest line per `job_id`.

```json
{"job_id": "j_20261012_0007", "project": "ember-knight", "asset_id": "vid_teaser", "module": "video",
 "run_id": "r_20261012_0120", "step": "generate", "provider": "fal", "model": "…", "external_id": "…",
 "status": "running", "substatus": "rendering", "est_cost_usd": 3.20,
 "submitted": "2026-10-12T01:20:00Z", "updated": "2026-10-12T01:24:00Z",
 "outputs": [], "error": null}
```

Status values: `queued`, `running`, `succeeded`, `failed`, `cancelled`, `downloaded`. The optional `substatus` is free text that adds detail without changing the status, for example `waiting_for_gpu`, `rendering`, `polling`, `downloading` or `retry_2`. Before resubmitting a job, check its status with the provider using `external_id`. Download outputs into the job's run folder as soon as it succeeds, since many hosts expire output URLs. Every paid job also gets a line in the usage log (I10) with the same `job_id`.

**Lines the suite writes** (plan 3 clarification: spec Appendix F). The suite's core writes one line per job state change to `queue/jobs.<machine>.<yyyy-mm>.jsonl` (plan 6a replaces `<machine>` with the per-folder id, spec CORE-009), with `machine` and `seq` first, then `job_id`, `kind`, `lane`, `priority`, `project`, `asset_id`, `module`, `run_id`, `doc_id`, `status`, `substatus`, `attempt`, `submitted`, `updated`, `outputs`, `error`, `idempotency_key`, `trace_id`, `usage` and `hardware`. Its job ids are `j_<16 hex>`, its lanes `gpu-heavy` and `cpu`, and its priorities `interactive`, `user` and `agent`. Its `status` is one of `queued`, `running`, `succeeded`, `failed` and `cancelled`, and each `substatus` belongs to one status:

| `substatus` | `status` |
|---|---|
| `waiting`, `waiting_for_vram`, `submitting`, `queued_in_engine` | `queued` |
| `executing`, `ingesting`, `retrying_<n>_of_<m>`, `cancelling`, `interrupted_unknown` | `running` |
| `interrupted` | `failed` |

Jobs that run without a workspace write no line.

## I9. Registry entries

`registry/models.yaml`:

```yaml
- id: qwen-image-2512
  kind: image
  status: current                 # current | preview | deprecated | shut_down
  source: hf:Qwen/Qwen-Image-2512
  files:
    - {path: ComfyUI/models/diffusion_models/qwen_image_2512.safetensors, sha256: "…", source: {hub: huggingface, repo: Qwen/Qwen-Image-2512, revision: main}}
  base_family: qwen-image
  license: Apache-2.0             # for reference only
  licence: {name: Apache-2.0, url: "https://www.apache.org/licenses/LICENSE-2.0", note: "…", read: 2026-10-11}
  recommended: {steps: "…", cfg: "…", sampler: "…"}
  trigger_words: []
  vram_gb_min: "…"
  price: null                     # hosted models: e.g. {per_image: 0.03, currency: USD} or {input_per_mtok: 1, output_per_mtok: 4}
  last_verified: 2026-10-11
  shutdown_date: null             # hosted models: the day the model stops, YYYY-MM-DD
  replacement: null               # the id of the model that takes its place
  fallbacks: [z-image, flux2-klein-4b]
```

- An entry's `source` is a text that says where the model came from. A file's `source` is a mapping, as described below.
- `status`, `source`, `last_verified`, `shutdown_date`, `replacement` and `licence` are optional. `licence` is the licence note (spec CORE-174): `{name, url?, note, flags?, read}`, where `flags` is a list of words such as `non_commercial` and `read` is the day the licence was read; or the word `unknown` in place of the note. An unknown `status`, a date the calendar doesn't have, or a `licence` not of this shape is left out with a warning, and the entry stays.
- A file's optional `source` records the hub it came from: `{hub: civitai, version_id: <the model version's id>}` or `{hub: huggingface, repo: <owner>/<name>, revision?: <a branch, tag or commit>}`. Any other, or one not of these shapes, counts as none. The shareable diagnostics bundle keeps a model file's name in its records only when its SHA-256 matches a file with a hub `source`, and in free text only a name that is wholly such a file's name (spec Appendix M); the suite never looks a hash up on a hub.

`registry/providers.yaml`:

```yaml
- id: openrouter
  base_url: https://openrouter.ai/api/v1
  key_env: OPENROUTER_API_KEY     # name of the environment variable, never the key
  billing_basis: prepaid_credits  # payg | prepaid_credits | subscription_quota | free_tier | byok | local
  reports_cost: true              # responses include the call's cost
  balance_check: "GET /api/v1/key"
  last_verified: 2026-10-11
```

`registry/collections.yaml` (plan 4b clarification: spec Appendix H): saved searches and collections, changed with targeted YAML edits.

```yaml
collections:
  - id: 00000000-0000-0000-0000-000000000000   # the quick collection: listed even before its first save, never deleted
    name: Quick collection
    builtin: quick
    refs: [ember-knight/chr_knight]
  - id: 6f1c2a4e-8d3b-4f7a-9c21-5b0e7d9a1f34
    name: Knights to redo
    rule: {project: ember-knight, tags: [knight], rating_min: 3}
```

- An entry has exactly one of `rule` (a saved search: an `assets.query` filter set without `sort`, `limit`, `cursor` and `facets`) and `refs` (a collection: `<project>/<asset_id>` names).
- `id` is a lowercase UUID; names are unique, compared case-insensitively.
- A deleted entry goes to the trash on its own and can be restored.

`registry/redirects.yaml` (plan 4b clarification: spec Appendix H): one entry per asset name that moved, changed with targeted YAML edits.

```yaml
redirects:
  - from: ember-knight/chr_knight_old
    to: ember-knight/chr_knight
    moved_utc: 2026-11-20T10:15:02Z
    by: user
    actor: {kind: owner}
```

- Names are `<project>/<asset_id>`; `by` is as in `signed_off.by` (I5) and `actor` as in I5's attribution.
- A ref resolves to the live asset folder at its name first; only a name with no live folder follows the newest entry whose `from` is that name, for at most 64 hops. A chain that returns to a name it has seen, or that ends with no live folder, is an error to report and repair, never resolved silently.
- No redirect ever blocks a trash or a removal.

## I10. Usage log (`registry/usage.jsonl`) and spending caps

**Usage log.** Append one JSON object per line for every external or paid API call; local runs may be logged with `billing_basis: local`. Never rewrite earlier lines. To correct a cost, append a new line with the same `job_id` and `cost_source: reconciled`; the latest line per `job_id` wins.

| Field | Meaning |
|---|---|
| `ts` | ISO 8601 UTC timestamp of the call |
| `workspace` | `name` from `lilith.yaml` |
| `project`, `asset` | Project slug and asset ID; `null` for calls outside an asset (for example registry refreshes) |
| `job_id` | The queue job ID, or a generated ID for synchronous calls (`c_<yyyymmdd>_<hhmmss>_<n>`) |
| `tool` | What made the call: `claude-code`, `comfyui`, `litellm`, `curl`, an MCP tool name, a script path |
| `provider` | Who billed it: `anthropic`, `openrouter`, `nanogpt`, `fal`, `replicate`, `hf`, `openai`, … |
| `model` | Model ID as sent to the provider |
| `route` | How it was reached: `direct`, `openrouter`, `nanogpt`, `litellm`, `hf-inference`, `comfy-partner`, `local` |
| `billing_basis` | `payg`, `prepaid_credits`, `subscription_quota`, `free_tier`, `byok` or `local` |
| Usage units | Whichever apply: `input_tokens`, `output_tokens`, `cached_tokens`, `reasoning_tokens`, `images`, `seconds`, `characters`; omit the rest |
| `est_cost` | Estimate made before the call |
| `cost` | Actual cost, or `null` until known |
| `cost_source` | `provider_reported`, `computed_from_usage`, `estimated` or `reconciled` |
| `currency` | Usually `USD` |
| `latency_ms` | Wall-clock time from request to final result |
| `status` | `succeeded`, `failed`, `cancelled` or `pending` |

Examples:

```json
{"ts": "2026-10-12T14:03:11Z", "workspace": "LILITH", "project": "ember-knight", "asset": "itm_descriptions", "job_id": "c_20261012_140311_1", "tool": "litellm", "provider": "openrouter", "model": "deepseek/deepseek-v4.1-flash", "route": "openrouter", "billing_basis": "prepaid_credits", "input_tokens": 18240, "output_tokens": 6120, "cached_tokens": 0, "reasoning_tokens": 0, "est_cost": 0.01, "cost": 0.0087, "cost_source": "provider_reported", "currency": "USD", "latency_ms": 9400, "status": "succeeded"}
{"ts": "2026-10-12T15:20:42Z", "workspace": "LILITH", "project": "gallery", "asset": "vid_lighthouse", "job_id": "j_20261012_0007", "tool": "curl", "provider": "fal", "model": "bytedance/seedance-2.5/text-to-video", "route": "direct", "billing_basis": "prepaid_credits", "seconds": 15, "est_cost": 1.80, "cost": 1.80, "cost_source": "computed_from_usage", "currency": "USD", "latency_ms": 184000, "status": "succeeded"}
```

**Lines the suite writes** (plan 3 clarification: spec Appendix F). The suite's core writes one line per call to `registry/usage.<machine>.<yyyy-mm>.jsonl` (plan 6a replaces `<machine>` with the per-folder id, spec CORE-009; or to its own `usage-loose.jsonl` for a call without a workspace), with `machine` and `seq` first, then:
- context: `ts`, `workspace` (the workspace id, or `"loose"`), `project`, `asset`, `job_id`, `tool`, `caller_kind`, `account` (an opaque id, never a label or an e-mail address);
- `provider`, `model`, `route`, `service_tier`, `region` and `billing_basis` (`payg`, `prepaid_credits`, `subscription_quota`, `free_tier`, `byok` or `local`);
- the usage units that apply: `input_tokens`, `cache_read_tokens`, `cache_write_tokens`, `cache_ttl`, `output_tokens`, `reasoning_tokens`, `images`, `seconds`, `characters`, `requests`, `gpu_seconds`, `energy_wh_gross`, `energy_wh_above_idle`, and `idle_unknown: true` when no idle baseline existed;
- `raw_usage`, `est_cost`, `cost`, `energy_cost`, `cost_source`, `price_version`, `currency`, `latency_ms`, `status` (`pending`, `succeeded`, `failed` or `cancelled`) and `attribution` (`suite` or `unattributed`).

In these lines money (`est_cost`, `cost`, `energy_cost`) is a **decimal string** of the exact value, such as `"0.0087"`, never a JSON number. Local work has `billing_basis: "local"` and `cost: "0"`, with its energy cost in `energy_cost`.

**Month-to-date spend** = the sum of `cost` (or `est_cost` where `cost` is `null`) over the latest line per `job_id` with a `ts` in the current calendar month, grouped by project and provider as needed.

**Spending caps (`%APPDATA%\LILITH\suite.toml`).** Optional and set by the user only. Agents read the file and never create, edit or work around it. Before caps are first set in the app (`app/caps.set`), no file, or no `[caps]` table, means no caps. From then on the caps last set in the app are also kept in the suite `state.db`, so they stay in force if this file is deleted or loosened: a value here counts only when it is tighter (spec CORE-008). Format:

```toml
[caps]
monthly_usd = 50              # all providers together, per calendar month
per_call_max_usd = 2          # optional: any single call or job

[caps.provider_monthly_usd]   # optional per-provider monthly caps
openrouter = 20
fal = 15
```

Before a paid call or batch: if month-to-date plus the estimate would exceed `monthly_usd` or that provider's monthly cap, or a single call's estimate exceeds `per_call_max_usd`, stop and ask the user. Their yes covers that call or batch only and doesn't change the file.

**Keys the suite reads** (plan 3 clarification: spec Appendix F). The suite sets caps in a display currency and reads these keys; amounts are decimal strings or integers:

```toml
[money]
display_currency = "USD"

[[money.rates]]               # 1 unit of `currency` = `in_display` display units
currency = "EUR"
in_display = "1.08"
date = "2026-10-18"           # the day the rate was taken, YYYY-MM-DD

[caps]
monthly = "50"                # all providers together, per local calendar month
per_call_max = "2"            # optional: any single call or job

[caps.provider_monthly]       # optional per-provider monthly caps
openrouter = "20"

[[fixed_costs]]               # shown beside usage, never counted against caps
name = "…"
amount = "20"
currency = "USD"
period = "monthly"
account = "…"                 # optional, an opaque id
```

The `*_usd` keys above are read only when `display_currency` is `USD` and the matching new key is absent. A cap value that doesn't parse counts as exceeded, so calls stop and ask, naming the bad key. Caps count only `payg`, `prepaid_credits` and `byok` money.
