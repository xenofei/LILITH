# LILITH glossary

The one home for the suite's settled terms. Each row gives a term one meaning and points to the rules that define the behaviour; it never restates the behaviour. Rule ids are the spec's (`docs/superpowers/specs/2026-10-12-lilith-design.md`).

- **Avoid** lists names that new text must not use for the term, usually because they mean something else here. When the spec uses a word in two senses, each sense has its own row and a qualified name. Older spec text still uses some Avoid names (`run`, `store`, `profile`, `lease` alone); fix them when you edit that rule for another reason, not as a change of their own.
- **Same change (QA-089):** a new term enters this file in the same change that introduces it, and a renamed term keeps its old name under Avoid.
- Terms only, no decisions or implementation detail: decisions are `(decision)` rules in the spec, with context in `docs/decisions/`.

## Suite, apps and processes

| Term | Meaning | Avoid | Defined in |
|---|---|---|---|
| Core (`lil-core`) | The per-user headless Rust service that owns all workspace state and engines; the only writer of workspace files. | server, daemon, backend | ARCH-001, ARCH-002, ARCH-004 |
| App | A Qt/QML process that is a client of the core and is usable on its own (for example `lil-image`). | module (a core part), plugin | APP-001, ARCH-003 |
| Studio | An app that is an asset generator: you describe an asset, get takes and revise them. Each has a proper name: ATHANOR, the Image studio; ALEMBIC, the 2D studio; CRUCIBLE, the 3D studio; AETHER, the Audio studio; MERCURIUS, the Animation studio; TERRA, the World studio; GRIMOIRE, the Narrative studio; SPECULUM, the Video studio; HOMUNCULUS, the Avatar studio. Window titles and splashes use the proper name; launchers and menus lead with the plain name. ATHANOR owns every single picture (adult work, general artwork, concept art and flat textures), animates a picture into a short clip, and gains a seamless-tile mode; ALEMBIC owns game-ready sets that follow rules (sprites, animation frames, pixel art, tilesets and UI kits); CRUCIBLE owns surface materials for 3D. | Prompt Studio (a tab, not a studio), module (for a studio), app (when the asset loop is meant) | APP-161, APP-164, IMG-001 |
| Image studio (ATHANOR) | The first studio, `lil-image`: canvas, ComfyUI graph and embedded ComfyUI web UI. | image app, image editor | IMG-001, IMG-002, APP-164 |
| LILITH (the shell) | The shared shell every studio runs in; it has no other name, and the Asset browser and Review are panels in it. | Hub (the later app), studio | APP-164 |
| Prompt Studio | In M1, a main-area tab of the Image studio, backed by the core module `prompt`, that turns a request into a brief and compiles it; a standalone app is Later. | studio (it is not one) | APP-149, AI-157 |
| Generate panel | The shared panel, id `generate`, where you type a prompt, choose a model, a size and a count, and get quick pictures that open in Review. | Generator, Prompt Studio (the tab that turns a request into a brief) | IMG-085, IMG-185 |
| Hub | The later `lil-hub` app that takes the shared panels over from the Image studio once a second app exists. Also the H in the suite's name, which is not a component. | Home panel, core | ARCH-011, ARCH-010 |
| Shared panels | The suite-wide panels (Home, Asset browser, Inspector, Review, Libraries, Jobs, Confirmations, Usage & spend and others) that the Image studio hosts in M1. | studio panels | ARCH-010, APP-008 |
| Module (core) | One part of `lil-core` with one job, such as `store`, `jobs` or `meter`. | app, service | CORE-014 |
| `lil` | The suite's CLI: debugging, hooks, setup checks and the test harness; caller kind `cli`. | | ARCH-016 |
| `lil-mcp` | The stdio MCP server Claude Code spawns; protocol adaptation only, no policy or state. | MCP plugin | ARCH-012, ARCH-014 |
| Plugin 1.3 | The suite's Claude Code plugin (MCP server plus hooks), shipped with the suite; its id keeps the pre-rename name. | marketplace, extension | ARCH-101, CORE-151 |
| Toast | A Windows notification the core posts under the channel's AUMID; Windows draws it, and a click opens a `lil:` URL in an app. | popup, alert (an alert is a Hardware or cap event, and it opens a finding) | APP-022, ARCH-005 |
| Notification category | One of the toast kinds, each with its own toggle. | notification type | APP-146 |
| Activation scheme | The URL scheme a channel's toasts and links use: `lil`, `lil-dev` or `lil-test-<id>`. | protocol (the pipe protocol is another thing) | APP-020, Appendix G |
| Deploy folder | The trimmed `windeployqt` folder that runs with Qt and MSVC off PATH. | install folder (Velopack's) | ARCH-114, OPS-094 |
| Point and note | Pointing at any part of a running LILITH app window, writing what should change and sending it to Claude Code: a small note runs at once on a branch of its own, a big note goes to the orchestrator's queue. | feedback, bug report, region note (notes on pictures) | QA-091–QA-097, Appendix K |
| Pointed part | A part of an app window, or a rectangle of it, that a note points at; the contract names it a pick (`picks`, `pick-<n>.png`). | pick, picked part (a pick is Review's pick flag) | QA-091, Appendix K |
| Point and note button | The top bar's button that starts pointing; Ctrl+Shift+N does the same. | flag (a flag is Review's pick or reject mark) | QA-091, Appendix K |
| Point and note panel | The panel, id `notes`, that lists every note made with Point and note, with their states, before/afters and actions. | Notes panel, Notes (the Inspector's Notes tab and Review's notes are region notes) | QA-096, Appendix K |
| Note marker | The mark a note shows on its pointed part, coloured by the note's state. | pin, note pin (a region note's circle on a picture) | QA-092, Appendix K |
| Orchestrator | The Claude Code session that plans, reviews and lands work on the suite; it takes big notes from the Point and note queue. | controller, main session | QA-096, QA-097, Appendix K |

## Workspace, assets and documents

| Term | Meaning | Avoid | Defined in |
|---|---|---|---|
| Workspace | A folder holding projects, assets, registries and logs, versioned with git and LFS; `suite.toml` lists the known ones, and in M1 the core serves one. | project (one level down), repo | Appendix E (workspace format I1), ARCH-090, ARCH-123 |
| Project | A folder of assets inside a workspace, with its own `project.yaml` settings; the active project is per client session. | workspace | ARCH-088, CORE-057 |
| Gallery project | A project of type `gallery`, for pictures with no game attached: the same machinery as every project, with keeping a take as one key and no export or release steps. A new workspace's default project, "Gallery", is one; an older workspace's `sketchbook` project, its default, is read as one. | sketchbook, media project | CORE-182 |
| Local-only project | A project set to "Everything stays here", so the core refuses every hosted route for its calls, helper calls included. The other two settings are "Words only" and "Ask each time". | adult project, private project, NSFW | AI-256 |
| Project module | One value of a project's `modules` list (`direction`, `style`, `concept`, `2d` and so on), which turns that part of the suite on for the project; tool suggestions are filtered by it. | module (alone: a core part), feature flag | CORE-057, CORE-058, workspace format I4 |
| Style bible | A project's versioned art and audio direction file (`style/bible.md`, at its `style_version`); every run records it as a `style@<n>` input. | style guide, style preset (a Library resource) | CORE-025, workspace format I4 |
| Workspace format | The on-disk schemas for workspace, project, asset manifests, registries and job records. | manifest format (only one part) | CORE-178, CORE-148, Appendix E |
| Asset | A tracked deliverable in a project, with a manifest, a status and sealed versions. | file, item (a library item is different) | CORE-023, CORE-048 |
| Manifest | An asset's `<asset_id>.manifest.json`: its id, status, versions, runs and marks, written only by the core. | metadata file, sidecar | CORE-023, Appendix E (workspace format I5) |
| Stale (asset) | An asset's side state, derived by the index, when one of its inputs names an older version of another asset than that asset's approved one and doesn't pin it. | outdated, dirty, stale (alone: a probe result can be stale too) | CORE-048 |
| Version (sealed version) | An immutable `v<semver>/` folder of an asset, made by sign-off; in copy, "version" means only this. | revision, take, snapshot (a snapshot is an autosave) | CORE-026, CORE-027, APP-163 |
| Candidate | The spec's and the code's word for one output of a candidate run, waiting for review; user-facing copy calls it a take. | draft, proposal (a proposal belongs to a document) | CORE-023, APP-057 |
| Take | One output of a run, its primary file plus any companions; Take 1, Take 2… | version, candidate (in copy) | APP-163, CORE-023 |
| Round | One revision round of the asset loop: a new candidate run and its takes (for a document, a new proposal run); Round 1, Round 2… | iteration, batch (a batch groups jobs), version | APP-161, APP-163, Appendix J |
| Candidate run | One generation for an asset, writing its outputs to `candidates/<run_id>/` and going through QA and repair. | job (the work that makes it), run (alone) | CORE-023, CORE-025 |
| Discard run | Moving a candidate run's files to the trash by your own action. | reject, delete, Discard (alone: the staging bar's Discard drops a proposal) | CORE-032 |
| Sign-off | Choosing a candidate and sealing it as a new version; ungated for you, gated for agents by failed technical QA. | approve, accept, publish | CORE-026, CORE-051, CORE-132 |
| Seal | The step of sign-off that moves the chosen files into a read-only version folder with a frozen manifest snapshot. | lock, freeze, commit | CORE-026 |
| Human edit | An outside change to a candidate or sealed file, recorded and offered as a new version. | manual edit, drift | CORE-034, ARCH-079 |
| Agent edit | A change an AI agent made, reported with its `by`; recorded in `human_edits[]` with its actor, never counted as yours. | human edit, hand edit | CORE-034 |
| Claim | Your hold on an asset or document you opened to edit: the director doesn't write to it, and it lasts until you hand it back. | lock, lease (a checkout lease is another thing), hold (a document hold is APP-103's) | AI-253 |
| Hand back | Your action that ends a claim, so the director may work on that asset again. | release, unlock | AI-253 |
| Redirect | A record that an asset's old name now lives elsewhere; refs to the old name follow it. | alias, symlink | ARCH-125 |
| Recipe | What a candidate records about how it was made: profile, model hashes, seed, prompt and settings. | provenance (the dropped C2PA sense), workflow | IMG-140, CORE-018 |
| QA gate | A technical, data-driven check per asset type; it blocks only automatic and agent sign-off. | licence gate, content filter (neither exists) | CORE-132, CORE-172 |
| QA profile | A project's data that sets the QA gates for each asset type, keyed by the type string. | QA preset, rule set | CORE-132, CORE-057 |
| Repair | A logged deterministic or model-driven fix applied to a candidate, always with a reason. | auto-fix | CORE-172, CORE-025 |
| Document | A hand-edited working file in the LILITH document format: a folder in a workspace, or a `.lildoc` outside one. | asset (a document is not versioned by sign-off), canvas file | APP-083, APP-085, CORE-137 |
| Proposal | A staged change to a document, such as an inpaint result, that you accept or discard. | candidate | CORE-043, APP-057 |
| Proposal run | One generation for a document, kept under the document's `proposals/<run_id>/`, separate from candidate runs. | candidate run | CORE-043 |
| Region detail pass | Redrawing small detected regions of a picture, such as faces and hands, each in its own frame, pasted back exactly. | detailer, face fix, ADetailer | IMG-186 |
| Refine pass | A second, low-denoise image-to-image pass over an upscaled generation, recorded as part of the same recipe. | hires fix, upscale (an upscale alone redraws nothing) | IMG-187 |
| Draft (picture) | A picture made with a model profile's quick settings, which you can finish. | sketch, rough | IMG-189, IMG-187 |
| Finish | The slower, larger second pass over one draft you pick, recorded as a new round of the same asset. | upscale (an upscale alone redraws nothing) | IMG-187, IMG-189 |
| Staging bar | The Image studio's bar where a document's proposals wait for you to accept, keep as a hidden layer or discard. | staging (alone: `.lilith\staging\` is another thing), inbox, tray | IMG-086 |
| Library resource | A typed reusable resource (swatch, palette, preset, model profile, workflow) in the workspace or personal scope; model profiles also come shipped with the suite. | library item, asset | APP-078, APP-079, APP-080 |
| Library item | A promoted asset in `library/<kind>/`, referenced with `lib:` links (Later). | library resource | Appendix E, workspace format I7 |
| Inbox | Where new ComfyUI outputs wait, untrusted, until you keep or dismiss them. | downloads, staging (`.lilith\staging\` is another thing) | CORE-179 |
| Organising marks | Tags, a 0–5 rating and a colour label on an asset, and a pick or reject flag and rating on a take. | metadata (alone), stars | CORE-152 |
| Saved search | A named `assets.query` filter set in `registry/collections.yaml`. | smart folder, view | CORE-155 |
| Collection | A named, hand-picked list of assets in `registry/collections.yaml`. | album, folder | CORE-155 |
| Quick collection | The built-in collection the B key adds to and removes from. | clipboard, basket | CORE-155, APP-143 |
| Browser source | A place the Asset browser lists assets from: a project, a collection, a saved search, every project or the Inbox; the panel's heading reads "Sources". | source (alone: a run's `source/` folder, a trust record's `sources` and an Inbox entry's `source` are other things), location, folder | APP-157, CORE-179, Appendix J |
| Status log | An asset's newest 50 status changes, with who made each. | history (alone: version history is another thing) | CORE-156 |
| Trust record | Whether a file brought in from outside is still untrusted, and where it came from. | taint (alone), quarantine | ARCH-060 |
| Pick log | The machine-local record of your picks, rejects and sign-offs in Review. | history, ratings log | CORE-176 |
| Region note | A short text about a point or a rectangle on a picture, or about the whole file; open or resolved. | comment, annotation | CORE-180, APP-165 |
| Note pin | The numbered circle a region note shows on the picture. | pin (alone: a pinned candidate is another thing), marker | APP-165 |
| Renderer | The core's drawer of thumbnails for one media kind, with an id and version. | decoder, previewer | APP-038 |

## Tools, callers and safety

| Term | Meaning | Avoid | Defined in |
|---|---|---|---|
| Tool | A typed core operation (for example `image.generate`) that apps, `lil`, MCP clients and the assistant call through one dispatcher. | command, endpoint, action | ARCH-003, ARCH-037 |
| Tool module | The LILITH module a tool declares (for example `engines` or `desktop`; `workspace`, `desktop` and `diagnostics` are always suggested), matched against the project's modules to filter tool suggestions. | module (alone: a core part) | CORE-058, Appendix E |
| Path guard | The core's one check of every path argument from an agent session: canonicalised first, then allowed only inside the session's workspace, the suite's scratch and attachment folders, or a path you picked. | sandbox, path filter | CORE-181 |
| Taint | The mark a conversation or task gets once untrusted-tagged content enters it. | untrusted (a file's trust record says that), quarantine | AI-220 |
| Caller kind | Who is calling: exactly one of `ui:<app>`, `assistant`, `mcp` or `cli`, decided by the core; it decides confirmations and permissions. | client type, role | ARCH-045, ARCH-047 |
| Agent caller | A caller of kind `assistant`, `mcp` or `cli`, as opposed to your own actions in an app (`ui:*`). | bot, AI user | ARCH-052, CORE-109 |
| Effect class | A tool's `read`, `write`, `destructive` or `exec` class, which decides whether an agent's call needs your confirmation. | permission level, risk level | CORE-108 |
| Egress class | A tool's `none`, `own_provider`, `allowlisted_host` or `arbitrary` class: where its data may go. | effect class | AI-219 |
| Confirmation | Your yes or no to an agent's `destructive` or `exec` call (or an egress or large-expansion call), answered only in an app, never in Claude Code's own prompt. | approval, permission prompt (Claude Code's own), sign-off | ARCH-052, ARCH-053, ARCH-055, CORE-109, CORE-112 |
| Cap confirmation | A confirmation that lets a call go over a spending cap. | cap override | ARCH-053, ARCH-055, APP-054 |
| Confirm window | The minimal `lil-image --confirm` window that answers confirmations without the shell. | dialog (alone), popup | APP-048, APP-049 |
| Retry token | The token a `pending_confirmation` result carries; a retry with it re-evaluates the stored confirmation, and it is the call's idempotency key (through `lil-mcp`, prefixed with that process's session id). | confirmation id | CORE-017, CORE-016 |
| Idempotency key | The key that makes the same call with the same arguments give the same job, result or confirmation. | request id | CORE-016 |

## Jobs, engines and the GPU

| Term | Meaning | Avoid | Defined in |
|---|---|---|---|
| Job | A unit of asynchronous work the core records, schedules and recovers, with a kind, status and substatus. | task (unless it is a director task), run | CORE-117, ARCH-020 |
| Director task | A job of kind `assistant_task` that MAGI Core plans and runs, started only from your click on the Start dialog. | task (alone), mode, session | CORE-118, AI-041, AI-213 |
| Owner stop | A point in a director task where it waits for your decision; a game has one per feature, where you play what was built and approve the next. | gate (alone), approval gate, QA gate (a technical check) | AI-254 |
| Outside job | A job in ComfyUI's queue that the suite didn't submit (from its web UI, the comfy MCP or scripts); observed, never cancelled. | foreign job | ARCH-069 |
| Lane | A scheduling queue for jobs: `gpu-heavy` (holds the GPU lease) or `cpu`. | queue, channel | CORE-121 |
| Priority class | The order across lanes: interactive operations, then your generations, then agent and director batches. | priority (alone) | CORE-124 |
| Pause GPU work | Holding every queued job of a lane, yours and agents', without stopping the running prompt. | suspend, stop | CORE-160 |
| Pause reason | A named cause that holds queued jobs, such as your own pause or the fullscreen auto-pause, each with the classes it covers. | pause type, pause flag | CORE-160 |
| Restart hold | Keeping a queued job that never reached an engine waiting after a core restart, instead of failing it, until you release it. | hold (alone: a document hold is APP-103's), pause | ARCH-022, CORE-160 |
| GPU lease | What a `gpu-heavy` job holds while it runs: one heavy GPU job at a time. | lease (alone), lock | ARCH-071, CORE-121 |
| Power request | What the core holds so the PC doesn't sleep while a GPU job runs. | wake lock, keep-awake lock | ARCH-127 |
| Checkout lease | A later record (holder, purpose, expiry) that checks a file out to an editor or tool, persisted in the manifest's `leases` field. | lease (alone), lock, hold | ARCH-092, CORE-036, ARCH-020 |
| Engine | An external program the core drives (ComfyUI, the Claude Code CLI, a local LLM server); for the assistant, also Engines B and C, the core's own turn loop over a provider's API. | backend | §1.4, ARCH-008, AI-199 |
| Owned engine | An engine the core started, and may health-check, restart and idle down. | managed engine | ARCH-064, ARCH-065, ARCH-126 |
| Attached engine | An engine someone else started; the core uses and observes it but never stops it. | external engine | ARCH-064, ARCH-065 |
| Engine A / B / C | The assistant's engines: A is the unmodified `claude` CLI on your own sign-in, B is Claude through the Anthropic API, C is any `openai_chat` route, hosted or local. | backend, model | AI-003, AI-047, AI-199 |
| Game engine | A program that builds and runs games, such as Unity or Godot, which the suite exports to. | engine (alone: the suite's engines are ComfyUI and the like) | APP-162, roadmap N38 |
| Engine target | One game engine and version, with its settings, that a project exports to. | platform, build target | APP-162, roadmap N38 |
| Engine adapter | The suite's code and capability table for one game engine and version, which writes and checks its exports. | plugin, bridge, exporter (alone) | (not yet specified; roadmap N38) |

## AI, providers and money

| Term | Meaning | Avoid | Defined in |
|---|---|---|---|
| Provider | A hosted service the suite calls and meters, described by a provider profile. | engine, vendor | AI-007, AI-001 |
| Route | One way to reach a model: a provider profile plus a model id (direct, OpenRouter, NanoGPT, or local). | provider (one provider has many routes), path | AI-034 |
| Task key | A key of the settings cascade's per-task model defaults, such as `image_generate` or `judge`; new keys are `<kind>_<operation>`. | task (alone: a director task) | AI-036, CORE-057 |
| Helper call, helper model | An AI call around a generation (judge, critique or prompt help), and the model chosen for it per project. The assistant surfaces aren't helpers. | assistant (the assistant surfaces aren't helpers), utility model | AI-036, CORE-057 |
| Declined | The result when a provider refuses a request: a result of its own, never retried or rerouted silently, listing the other routes you could use. | failed, blocked, QA failure, `declined` (the protocol's error category means denied by you or a preset) | AI-010, QA-005 |
| Tool test (tool probe) | The suite's scripted test of a route's tool use; its result gives the route its capability tier. | benchmark, eval | AI-209, AI-208 |
| Stale probe result | A route's tool-test result after a part of its key changed; the route needs a new probe. | stale (alone: an asset can be stale too) | AI-209 |
| Included route | A route that costs nothing per call: Claude Code on a Pro/Max sign-in, or models a NanoGPT subscription covers. | free route | CORE-171 |
| Capability tier | A route's tool level, `chat`, `safe_tools` or `planner`, which decides which surfaces it can serve. | tier (alone; service tiers and CI tiers differ) | AI-208 |
| Account | Your account with a provider: key, billing basis, balances and quotas. | profile | APP-122, §4.3 |
| Usage record | One metered call or job's line in the usage logs: tokens, cost, caller, route and energy. | ledger entry, billing line | CORE-069, CORE-071 |
| Spending cap | An optional suite-level limit on spend, per month, per provider or per call, that agents can't change. | budget, quota, limit (provider-side limits differ) | ARCH-056, CORE-085 |
| Reservation | The upper-bound cost a call holds against the caps until it settles to the actual cost. | hold, charge | CORE-086, CORE-088 |
| Cost and time chip | The estimate shown before an action that spends GPU time or money. | price tag, quote | APP-140, CORE-161 |
| Price ceiling | A per-million-token price you set for a route whose price is unknown or zero; the route runs only under it, and it is used as the price. | ceiling (alone: a task ceiling limits child tasks), cap | AI-217 |
| Model status check | The read-only daily and weekly checks that flag model entries whose status, price or shutdown date changed; they never change a default. | add-on check (the hubs'), dependency check (`lil dev deps-check`), update check | AI-257 |
| Assistant | The suite's built-in AI with its three surfaces, ORACLE, TETHER and MAGI Core, which share one conversation store, the engines and the tool registry. | helper (a helper call isn't the assistant), co-pilot, mode | AI-003 |
| ORACLE | The general chat surface, which never acts and makes no tool calls. | co-pilot, assistant mode | AI-200, AI-003 |
| TETHER | The tool-using assistant inside a studio, a level of its Assistant panel. | co-pilot (its former name) | AI-039, AI-003 |
| MAGI Core | The director: a separate runner and surface that turns a goal into a director task. | director mode, agent mode | AI-041, AI-212 |
| Surface / level | ORACLE, TETHER and MAGI Core are surfaces; ORACLE and TETHER are also the fixed levels a conversation has. | mode | AI-003, AI-054 |
| Conversation store | The suite's record of assistant conversations, the source of truth over Claude Code's own transcripts. | chat history, session log | AI-069, AI-087 |
| Memory file | A workspace's one plain-text notes file, `assistant\memory.md`, that conversations get as wrapped data; you edit it, and nothing writes it automatically. | memory (alone), notes (a project note is another thing) | AI-249 |
| Context pin | A file you pin to a conversation, sent once as wrapped data and again only when it changes. | attachment (sent with one message), pin (alone: a note pin or a pinned candidate) | AI-250 |
| Brief | Prompt Studio's model-neutral, versioned record of what a prompt should achieve: a `prompt_brief` asset. | spec, prompt | AI-159, AI-157 |
| Hand-off brief | The summary of a proposal's goal, outline and refs that a director task starts from (never the raw transcript). | brief (alone), transcript | AI-041, AI-213 |
| Compile | Rendering a brief into one target model's prompt, negative and settings hints. | generate, translate | AI-174, AI-157 |
| Prompt dialect | The form a model wants its prompt in (sentences, tags or an edit instruction), declared by its model profile. | prompt style, syntax | IMG-173, §5.6a |
| "Can't run" card | The one card a task or chat shows in `waiting_engine` when its engine can't run, with the cause and your choices. | error dialog, failure page | AI-235 |

## The director (MAGI Core)

| Term | Meaning | Avoid | Defined in |
|---|---|---|---|
| Who may direct | Which routes may run director tasks: any route that passes the tool test at the `planner` tier. | director model (the director isn't one model) | AI-152 |
| Council | MAGI Core's reviewers, whose vote at a task's gates is a quality check; it can't answer a confirmation, widen the policy, sign off or start a task. | committee, jury, wardens (deterministic code, not reviewers) | AI-212, AI-237 |
| Seat | One place on the council: a tool-less reviewer call that returns a structured verdict. | agent, member (alone) | AI-212 |
| MELCHIOR, BALTHASAR, CASPER | The council's three roles: the planner, the quality judge, and your taste and the style bible. | | AI-212 |
| Hands (director) | MAGI Core's named tool groups (ATTUNE, CONDUIT, REACTOR and the rest) that carry out a task's steps; a hand is a label on the task's allowlist, not an agent. | hand (alone: Hand back ends a claim, and on an item you claimed TETHER and your own Claude Code are "your hands"), worker, subagent | AI-212 |
| Work limits | The sealed task policy's limits besides money: GPU-seconds, child jobs and, for Engine A, a quota share. | budget (the money limit), cap | AI-214 |
| Task slot | A workspace's place for the director task it runs; by default there is one, and other tasks wait for it in `waiting_for_slot`. | queue position, lane (a lane schedules jobs) | AI-045, AI-251 |
| Parent task, child task | A director task that leads others (one per feature or level, for example), and the tasks under it. | subtask (a job's `subtasks` are its phases), subagent | AI-045 |
| Task ceiling | The limit on how many child tasks of a parent run at once. | ceiling (alone: a price ceiling is a route's), cap | AI-045 |
| Takeover toast | A notification that offers you an item to take over by hand; it opens the studio on that item's project. | claim toast, handover | AI-253 |
| Secured work | A signed-off version or a path in the manifest's `locks`: the director changes it only when you ask, and then as a new take. | locked work (a lock is one kind), protected | AI-253, CORE-035 |
| `waiting_claim` | A director task's substatus while its next step would write to an item you claimed, or to an asset built from it. | blocked | AI-251, AI-253 |
| `waiting_stop` | A director task's substatus while it waits at an owner stop for your answer. | paused (you or the core paused it) | AI-251, AI-254 |
| Stop record | The record of an owner stop waiting for you, with no expiry. | stop request, gate record | AI-254 |
| End stop | An owner stop at the end of a task, where you pick the results and sign them off; the task waits in `waiting_review`. | result gate (the council's gate before `succeeded`) | AI-254, AI-251 |
| At rest | A director task in any state other than `planning` and `running`: it keeps its substatus, choices and pending confirmations across restarts, updates and sleep. | idle, paused (one state at rest) | AI-251 |
| Planned stop | A drain, the end of your Windows session or a suspend, at which a working task finishes its step and parks. | shutdown, interruption (`interrupted` follows an unplanned stop) | AI-251, ARCH-127 |
| Parked (`parked`) | A director task's substatus after a planned stop; it continues by itself when the core next runs. | paused, interrupted | AI-251 |
| Step ledger | The core's write-ahead record of each step of a director task: kind, inputs with their hashes, child jobs, status, attempts and outputs. No model writes it. | journal (the task's history), task notes (model text), log | AI-255 |
| Step kind | The kind of a director task's step, which its attempt budget is set by. | step type | AI-255 |
| Journal (task journal) | A director task's typed, append-only record of what the core and you did, with no model text. | step ledger, task notes (model text), log | AI-255 |
| Reconciliation (task) | The core's comparison of a task's step ledger with the workspace and its child jobs before any resume. | reconciliation (alone: cost reconciliation settles usage records), replay | AI-255, AI-251 |
| Attempt budget | How many times a step of one kind may be tried, set in the sealed policy; a step that has used it up pauses the task. | retries (engine and job retries are other things), budget (alone: money) | AI-255, AI-214 |
| Wait for the next period | A limit prompt's choice that keeps a task in `waiting_budget` until the limit's period starts again. | snooze, retry later | AI-234 |

## Profiles and presets

| Term | Meaning | Avoid | Defined in |
|---|---|---|---|
| Claude Code profile | One Claude Code account's config folder (`CLAUDE_CONFIG_DIR`), chosen by you per conversation or task, never by the suite. | profile (alone), account | AI-088, AI-089, AI-105 |
| Engine A launch profile | The fixed flags, system prompt file and permission rules one kind of Claude Code run starts with (TETHER, director, ORACLE's `chat`, interview). | launch profile (alone) | AI-050, AI-221 |
| ComfyUI launch profile | The recorded flags an owned ComfyUI starts with (`--reserve-vram`, previews and others). | launch profile (alone) | ARCH-126 |
| Model profile | Data on top of a model adapter: model files by hash, defaults, capabilities, required nodes and the prompt dialect; a Library resource. | preset, model card | IMG-099, AI-035 |
| Shipped profile | A model profile that the suite brings: the lowest layer, which a workspace's or a personal profile with the same id replaces. | built-in profile, default profile (the default is a setting) | IMG-100 |
| Extra model folder | A folder outside ComfyUI's own `models` folder that ComfyUI's extra paths file names. | external folder, shared folder | CORE-130 |
| Target profile | The model profile a brief is compiled for. | model profile (when the compile target is meant) | AI-174, AI-177 |
| Provider profile | A provider's declared endpoints, auth style, capability and quirk flags and usage-field mapping. | profile (alone), account | AI-007 |
| Hardware profile | The machine's measured hardware, compared with the workspace's `hardware` settings on core start. | profile (alone) | CORE-067 |
| Style preset / prompt preset | Library resources holding a reusable style (prompt, LoRAs and settings) or prompt. | preset (alone), template | APP-079 |
| Layout preset | An app-level file holding a window and dock layout. | preset (alone), workspace | APP-002, APP-004 |
| Permission preset | The Claude Code allow and deny rules an Engine A run gets (director or TETHER). | preset (alone), mode | AI-058, AI-059, AI-060 |
| Destination preset | A ready-made backup or S3 destination entry (endpoint and defaults) offered by "Add destination". | preset (alone), template | OPS-058, OPS-086 |
| Export preset | A Later Library resource kind holding export settings. | preset (alone) | APP-081 |
| Task preset | An owner-editable set of policy defaults for a director task's Start dialog, such as "Overnight image batch". | preset (alone), template | AI-240 |

## Add-on library

| Term | Meaning | Avoid | Defined in |
|---|---|---|---|
| Add-on | A file used on top of a base model (a LoRA or slider, an embedding, an upscaler, a ControlNet, a detailer model, a VAE or a wildcard list, which is stored as the Libraries `wildcard` resource), with one or more kinds and one base family. | LoRA (one kind of add-on), extension, plugin | IMG-162 (wildcard lists); otherwise not yet specified (roadmap N55) |
| Character | A saved character for pictures: body traits as plain values mapped per base family to add-ons and strengths, pinned add-ons, trigger words and optional reference pictures. | avatar (the Avatar studio's), persona | (not yet specified; roadmap N55, N57) |
| Pose picture | A picture you choose whose pose the next generation follows. | pose library, reference image (IMG-019) | IMG-190 |
| Clip | A short moving picture made from one picture and kept with it. | video (longer scenes, the Video studio's), animation frames (the 2D studio's), clip to below (a layer flag) | IMG-194 |
| Template | A saved picture setup: characters by link, scene, look, effects, the add-on stack with strengths, prompt, model settings and a seed rule. | preset (a style or prompt preset is a Library resource), recipe (the exact record of one run) | (not yet specified; roadmap N55) |
| Add-on check | The opt-in weekly look, or "Check now", for updates, new add-ons and better replacements on the hubs; it suggests and never installs without your tick. | auto-update, update check | (not yet specified; roadmap N56) |
| Architecture (model) | The hard part of a model file's base family: what it loads with, read from its header. A file of another architecture won't load or does nothing. | family (alone), base model | IMG-183 |
| Lineage (model) | The soft part of a model file's base family: the fine-tune line it was made for, such as Pony, Illustrious or NoobAI on SDXL. | family (alone), architecture | IMG-183 |
| Weights hash | The SHA-256 of a safetensors file's tensor bytes with the header excluded, so files with the same weights match whatever their metadata. | model hash, file hash (the whole file's SHA-256) | CORE-183 |
| Strength (add-on) | How strongly an add-on acts on a generation; a LoRA has two, one on the model and one on the text encoder. | weight (that word is for prompt weighting, such as `(text:1.2)`) | IMG-107, IMG-184 |
| Family fit | How an add-on matches the current model: by architecture (hard), lineage (soft), or unknown. | compatibility, base match | IMG-109 |

## Storage and backup

| Term | Meaning | Avoid | Defined in |
|---|---|---|---|
| `store` (module) | The one core module that writes workspace files. | storage, the large-file store | ARCH-002, ARCH-112 |
| Large-file store | Where Git LFS objects live besides this PC: none ("This PC only"), an external or second drive, or S3-compatible cloud (M1.5). | store (alone), destination | §7.2, OPS-008 |
| Destination | A backup target, a restic repository: the local primary drive plus optional cloud destinations. | store, remote | OPS-001, OPS-058 |
| Repository | The encrypted, deduplicated restic folder at a destination that holds its backups. | repo (alone: the suite's git repository), store, archive | OPS-050, OPS-051, Appendix L |
| Backup | One kept copy of the workspace, the settings and the local data as they were at one moment, in a repository; the UI names it by its time ("Backup of 12 December, 14:03"). restic calls it a snapshot, a word only code that maps restic's output uses. | snapshot (an autosave's), version, checkpoint | OPS-071, OPS-074, Appendix L |
| Restore (from a backup) | Bringing a backup's files back, always into a side folder of its own; what you want then comes back into the workspace through the usual import paths. | restore (alone, where a trash or version restore could be meant), rollback | OPS-075, OPS-087, Appendix L |
| Recovery sheet | The backup password, shown once when it is made so you can print it or save it off this PC; without it no backup can be restored. | recovery key, backup key | OPS-050, Appendix L |
| Snapshot store | The per-workspace content-addressed store of a document's rolling autosave snapshots. | version, backup | APP-090, CORE-005 |
| Chunk store | Where a document's layers live: content-addressed chunks of tiles. | tile cache | IMG-024, IMG-028 |
| Sync | The button that commits the workspace on this PC and, with a drive store, pushes to that drive. A workspace lives on one PC, so Sync never means a second PC or a git host. | sync between machines (withdrawn), push to GitHub | OPS-037, §7.3 |

## Diagnostics

| Term | Meaning | Avoid | Defined in |
|---|---|---|---|
| Finding | A problem the suite noticed by itself and keeps until it is fixed or you dismiss it. An alert opens one; an error stays the answer to one failed call. One finding is one code at one place; a repeat is an occurrence of it. | error (it answers one call), alert (it opens a finding), issue | QA-098, QA-105, QA-113 |
| Finding id | A finding's short id, `F-` and 6 hex digits, the same on every channel. | issue number, ticket | QA-113, QA-114 |
| Occurrence | One time a finding's problem happened, kept with its time and details. | event (an event is one message on a topic), error (it answers one call) | QA-105, QA-113 |
| Finding states | New (not yet seen by you), ongoing (seen and still open), came back (it happened again after it was closed) and snoozed (by you, for a time). | open/closed (alone), resolved (a known issue's state), regressed | QA-113 |
| Needs you | Said of a finding the suite can't recover from by itself, so something must be done. | urgent, critical, alert | QA-113, QA-115 |
| Fix lifecycle | A finding's fix states: fix claimed, verifying, verified fixed, and came back after a named fix. | resolved (a known issue's state), closed, auto-resolved | QA-114 |
| Detector | The rule that raises a finding. | monitor, watchdog (ARCH-072's job flag), check (a diagnostics check tests the setup) | QA-098, QA-109 |
| Detector heartbeat | When a detector or a diagnostics check last ran. | watchdog, health ping | QA-117 |
| Diagnostics check | A test of the setup that runs on request or by itself. | check (alone: the spec's checks are QA checks, CORE-172), health check | QA-098, QA-108 |
| Environment record | What the suite recorded about itself and this PC at a core start or a job (versions, driver, engine and node packs, model hashes, a hash per setting); its difference from the last run that worked is "what changed". | snapshot (an autosave's), system info | QA-110 |
| Explanation page | A code's short page in plain words: what happened, why it matters, what to do. | error page, help article, runbook | QA-111 |
| Event registry | The one checked-in list of every event kind, with its topic, fields and owning rule. | event schema (alone), catalogue | QA-107, QA-122 |
| Build check (diagnostics) | One of the seven checks that fail the build when diagnostics fall behind the code. | gate, check (alone) | QA-122 |
| Known issue | An entry in a shipped list of problems that can still happen on a machine, with the fix, and a state: Confirmed, Mitigated or Resolved. | bug, finding, known issues (alone: a milestone test report's, QA-080) | QA-098, QA-119 |
| Event viewer | The live timeline in Diagnostics of every event, with per-job traces. | debugger, event log (APP-134's, which it grows from) | QA-098, QA-123 |
| Shareable bundle, full bundle | The diagnostics bundle without, and with, prompts; the shareable one, the default, also removes the names and paths LILITH can recognise (best effort: check the preview before you share it), and the full one keeps them. | redacted bundle, debug dump | QA-084, QA-098, QA-120, ARCH-121 |
| Redaction preview | What you see before a bundle is saved: every file, what was removed from each, and where the bundle is going. | sanitizer, scrub report | QA-120, QA-121 |

## Planning and records

| Term | Meaning | Avoid | Defined in |
|---|---|---|---|
| Rule id | A spec requirement's stable id (`CORE-042`), never renumbered or reused. | requirement number | §0.3 |
| Milestone | A delivery stage: `[M0]` spikes, then `[M1]` (with `[M1a]` and `[M1b]`), `[M1.5]` and `[Later]`. | release, phase | §0.3, Appendix A |
| M0 spike | A pass/fail experiment that must pass before the M1 work that depends on it. | prototype, POC | Appendix B |
| Plan | A numbered implementation plan in `docs/superpowers/plans/`, written only when it is next. | sprint, milestone | roadmap |
| Ruling | A decision made while a plan runs. | decision (a `(decision)` rule is binding spec text) | QA-090 |
| Decision record | A short file in `docs/decisions/` about one cross-cutting decision. | decision log, ledger | §0.3, `docs/decisions/README.md` |
| Reference-products register | `docs/reference/reference-products.md`: for each task the suite does, the two or three best products it is compared with. | competitor list, benchmark (a measured test) | QA-104 |
| Dependency list | `dev/dependencies.toml`: everything the suite depends on, each with its pinned version, the file that holds the pin, and where its releases and security notices are read. | lockfile (`Cargo.lock` is one source of it), SBOM | QA-099 |
| Dependency check | `lil dev deps-check`: the developer command that reads the dependency list's sources and writes an update report. | update check, add-on check (the hubs' check), audit (`cargo-audit`'s) | QA-100 |
| Update report | The dated report of the dependency check: newer releases with links to their notes, and security notices. | changelog, release notes (a product's own) | QA-100 |
| Update lane | One of the three ways an update report's item is handled: the security lane, the major lane and the routine lane. | update channel (a channel is a build's, OPS-092), hotfix | QA-102, QA-103 |
