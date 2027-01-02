// What the core really answers and publishes, for the top bar's and the banners' tests and grabs,
// each shape checked against the type or code that makes it. A fixture a test needs that isn't
// here would be guessing, and these tests once proved a core that doesn't exist.
.pragma library

// A tool's answer (lil_protocol::outcome::ToolOutput).
function tool(structured) {
    return {status: "ok", structured: structured, artifacts: [], summary_text: ""}
}

// An `app/*` answer: the result itself (runtime.rs, Core.appCall).
function app(result) {
    return Object.assign({status: "ok"}, result)
}

// ErrorBody, with each code's category and retry as lil_protocol::codes has them.
const codes = {
    "workspace.unsupported": ["user_fixable", "after_resolve"],
    "workspace.unknown": ["user_fixable", "after_resolve"],
    "workspace.path_invalid": ["user_fixable", "after_resolve"],
    "project.unknown": ["user_fixable", "after_resolve"],
    "core.unreachable": ["transient", "same_idempotency_key"],
    "store.io": ["transient", "same_idempotency_key"],
    "caller.not_allowed": ["declined", "never"],
    "params.invalid": ["user_fixable", "after_resolve"],
    "core.bug": ["bug", "never"],
    "asset.unknown": ["user_fixable", "after_resolve"],
    "asset.trashed": ["user_fixable", "after_resolve"],
    "collection.unknown": ["user_fixable", "after_resolve"],
    "collection.name_taken": ["data_conflict", "after_resolve"],
    "trash.unknown": ["user_fixable", "after_resolve"],
    "trash.restore_conflict": ["data_conflict", "after_resolve"],
    "status.invalid_transition": ["user_fixable", "after_resolve"],
    "asset.in_use": ["data_conflict", "after_resolve"],
    "inbox.unknown": ["user_fixable", "after_resolve"],
    "store.hash_conflict": ["data_conflict", "after_resolve"],
    "version.exists": ["data_conflict", "after_resolve"],
    "repair.not_needed": ["user_fixable", "never"],
    "manifest.needs_repair": ["user_fixable", "after_resolve"],
    "confirm.denied": ["declined", "never"],
    "confirm.unknown": ["user_fixable", "never"],
    "confirm.expired": ["cancelled", "after_resolve"],
    "model.missing": ["user_fixable", "after_resolve"],
    "comfyui.unreachable": ["external_down", "auto"],
    "comfyui.execution_failed": ["user_fixable", "after_resolve"],
    "job.unknown": ["user_fixable", "after_resolve"],
    "job.not_retryable": ["user_fixable", "never"],
}

function errorBody(code, message) {
    const c = codes[code]
    return {code: code, category: c[0], message: message, trace_id: "t_0123456789abcdef", retry: c[1]}
}

function refusal(code, message) {
    return {status: "error", error: errorBody(code, message)}
}

// The bridge's three `core.unreachable` bodies (crates/lil-qt/src/requests.rs, client_error), by
// kind: `closed` (the connection closed while the call was out), `workspaceChanged` and
// `notConnected` (nothing was sent), each with its `data: {sent, reason}`.
const unreachableBodies = {
    closed: ["The connection to the core closed while the call was under way. It may have run.", true, "closed"],
    workspaceChanged: ["The workspace changed before this was sent, so nothing was sent.", false, "workspace_changed"],
    notConnected: ["The core isn't connected, so nothing was sent. Try again once it is.", false, "not_connected"],
}

function unreachable(kind) {
    if (!(kind in unreachableBodies))
        throw new Error("unreachable: no such kind " + kind)
    const b = unreachableBodies[kind]
    return Object.assign(errorBody("core.unreachable", b[0]), {data: {sent: b[1], reason: b[2]}})
}

// crates/lil-core/src/jobs/mod.rs JobSummary: its required fields, and the origin a panel's job has.
function job(id, status, over) {
    const iso = new Date(Date.now()).toISOString().replace(/\.\d+Z$/, "Z")
    return Object.assign({job_id: id, kind: "comfy.prompt", lane: "gpu-heavy", priority: "user", status: status,
                          substatus: status === "running" ? "executing" : status === "queued" ? "waiting" : null,
                          created: "2026-10-30T12:00:00Z", updated: iso, attempt: 1, trace_id: "t_" + id,
                          batch_id: "b_" + id, index: 0, origin: {surface: "panel", id: "image"}}, over || {})
}

// lil_protocol::app::QueueState.
function lane(over) {
    return Object.assign({lane: "gpu-heavy", paused: false, reasons: [], held: 0, restart_held: 0, withdrawn: 0},
                         over || {})
}

// `jobs.list`'s structured result (job_tools.rs).
function jobsPage(jobs, lanes, cursor) {
    return tool({jobs: jobs, next_cursor: cursor || null, lanes: lanes || [lane(), lane({lane: "cpu"})]})
}

// telemetry::GpuView.
function gpu(over) {
    return Object.assign({name: "GPU", driver: "1.0", util_pct: 63, power_mw: 120000, temp_c: 71, sm_clock_mhz: 2100,
                          mem_clock_mhz: 7000, throttle: [], vram_total_mib: 16384, vram_used_mib: 9728, measured: true},
                         over || {})
}

// The telemetry topic's sample (telemetry/mod.rs Snapshot): `gpu` is left out when there is none.
function sample(gpuView, ts) {
    const snapshot = {ts: ts || new Date(Date.now()).toISOString(), processes: [],
                      cpu: {util_permille: 100, per_core_permille: [], package_power_mw: 0, measured: false},
                      ram: {total_mib: 32768, used_mib: 8192}, disks: [], sizes: {}, net: [], system_power_mw: 0,
                      system_parts: [], alerts: [], gpu_users: []}
    if (gpuView)
        snapshot.gpu = gpuView
    return {kind: "sample", snapshot: snapshot}
}

// lil_protocol::app::CapRow and CapsView.
function capRow(cap, permille, over) {
    return Object.assign({cap: cap, limit: "100", settled: "1", held: "0", ratio_permille: permille}, over || {})
}

function capsView(rows) {
    return {display_currency: "USD", caps: rows || [], period: "2026-10"}
}

// The `caps` topic (meter/caps.rs) and the `usage` topic (meter/mod.rs).
function capsChanged(rows) {
    return {kind: "changed", caps: capsView(rows)}
}

function capsInvalid(names) {
    return {kind: "invalid", caps: names}
}

function capsAlert() {
    return {kind: "alert", cap: "monthly", threshold_pct: 80, spent_pct: 81, spent: "81", currency: "USD", period: "2026-10"}
}

function usageRecord() {
    return {kind: "record", record: {machine: "m", seq: 1}}
}

// lil_protocol::session::HelloResult, Core.setWorkspace's answer.
function hello(workspace) {
    return app({session_id: "s_1", instance_id: "i_1", protocol: "1.2", build_id: "0.0.0+test",
                schema_hash: "0123456789abcdef", capabilities: [], caller_kind: "ui:image", workspace: workspace,
                core: {pid: 1, channel: "test", pipe: "p"}})
}

// lil_protocol::app::SetContextResult.
function context(workspace, project, effective) {
    return app({workspace: workspace, project: project, effective_project: effective})
}

// The `workspace` topic (workspace_tools.rs).
function defaultChanged(id, path) {
    return {kind: "default_changed", id: id, path: path}
}

// An open's volume check (workspace.rs, WorkspaceHub::open): the workspace opened, and its warnings.
function volumeWarning(workspace, warnings) {
    return {kind: "volume_warning", id: workspace.id, path: workspace.path, warnings: warnings}
}

// The core's own words for a session whose workspace isn't the default any more (workspace.rs).
function notServed(served, requested) {
    return refusal("workspace.unsupported", "This core serves only the default workspace, \"" + served
                   + "\". To use \"" + requested + "\" instead, make it the default with `lil workspace use \"" + requested + "\"`.")
}

// `projects.list` (Appendix G).
function projectRows() {
    return [{project: "sketchbook", name: "Sketchbook", status: "active", assets: 3},
            {project: "harbor", name: "Harbor", status: "active", assets: 1234}]
}

// `workspaces.list` in M1 (workspace_tools.rs): only the default is `served`.
function workspaceRows() {
    return [{id: "ws1", path: "D:/art/harbor", name: "Harbor", default: true, served: true, missing: false},
            {id: "ws2", path: "D:/art/quay", name: "Quay", default: false, served: false, missing: false},
            {id: "ws3", path: "D:/art/other", name: "Other", default: false, served: false, missing: false},
            {id: "ws4", path: "D:/art/gone", default: false, served: false, missing: true},
            {id: "ws5", path: "D:/art/file.txt", default: false, served: false, missing: false, problem: "not_a_folder"},
            {id: "ws6", path: "D:/art/locked", default: false, served: false, missing: false, problem: "unreadable"}]
}

// Core.unavailable (runtime.rs `unavailable_json`): a hello refused over its workspace, whose message
// is the core's (workspace.rs), and any other cause. `label` (the bar's) and `lead` (the banner's)
// are the core's constants: REFUSED_WORKSPACE_* for a refusal with a `workspace.*` code, else
// UNAVAILABLE_*.
function refusedHello(code, message) {
    const ws = code.startsWith("workspace.")
    return {reason: message, cause: "refused", code: code, retry: "after_resolve",
            label: ws ? "Workspace refused" : "Core unavailable",
            lead: ws ? "The core refused this workspace" : "The core isn't available"}
}

function otherCause(cause, reason) {
    return {reason: reason, cause: cause, label: "Core unavailable", lead: "The core isn't available"}
}

// `project.status` (projects/mod.rs ProjectStatus): only the statuses that have assets are listed.
function projectStatus(project, byStatus) {
    return tool({project: project, status: "active", assets_by_status: byStatus, orphans: [], needs_repair: [],
                 missing: []})
}

// pipeline/detail.rs AssetSummary, in `assets.query`'s page (asset_read_tools.rs).
function asset(project, id, status, updated) {
    return {ref: "lil://0123456789abcdef/" + project + "/" + id, project: project, asset_id: id, type: "image",
            status: status, version: null, approved_version: null, updated: updated, needs_repair: false}
}

function assetsPage(rows) {
    return tool({assets: rows, next_cursor: null, total: rows.length})
}

// pipeline/detail.rs AssetSummary with every field, as `assets.query` lists it and `asset.get`
// flattens it into its detail (`open_notes` is left out until the core gives it; `stale` is the
// index's derived flag, CORE-048): `display` is
// {path (workspace-relative), sha256, media_kind}, `last_change` the newest status-log entry
// {to, by (lil_schema StatusBy), utc}, `repair` {kind, from?, to?, other?}.
function assetSummary(project, id, over) {
    return Object.assign({ref: "lil://0123456789abcdef/" + project + "/" + id, project: project, asset_id: id,
                          type: "image", status: "draft", version: null, approved_version: null,
                          updated: "2026-12-01T00:00:00Z", needs_repair: false, stale: false, tags: [], rating: 0,
                          label: null, runs_waiting: 0, external: false, working_doc: false,
                          display: {path: "projects/" + project + "/assets/" + id + "/" + id + ".png",
                                    sha256: "a".repeat(64), media_kind: "image"},
                          last_change: {to: "draft", by: "user", utc: "2026-12-01T00:00:00Z"}, repair: null},
                         over || {})
}

// `asset.get`'s structured result (pipeline/detail.rs AssetDetail): the summary flattened, with
// `external` the manifest's list.
function assetDetail(summary, over) {
    return Object.assign({}, summary, {versions: [], next_versions: {major: "1.0.0", minor: "1.0.0", patch: "1.0.0"},
                                       proposed_bump: "minor", candidate_runs: [], human_edits: [],
                                       external: summary.external ? [{path: "x"}] : [], status_log: [], trust: {},
                                       files: [], uses: [], used_by: []}, over || {})
}

// inbox/entry.rs InboxEntry, as `inbox.list` lists it: a copied entry (with `sha256`), or with
// `over` a refused one (`sha256: null, refused`).
function inboxEntry(importId, name, over) {
    return Object.assign({import_id: importId, source: "comfyui_output", name: name, original: "C:/ComfyUI/output/" + name,
                          untrusted: true, sha256: "b".repeat(64), size: 1234, detected_utc: "2026-12-01T00:00:00Z",
                          media_kind: "image", metadata: {prompt: "a cat", seed: 7, untrusted: true},
                          metadata_state: "read", state: "new", state_utc: "2026-12-01T00:00:00Z"}, over || {})
}

// `inbox.list`'s structured result (inbox/tools.rs).
function inboxPage(entries, cursor) {
    return tool({entries: entries, next_cursor: cursor || null, watch: {state: "on"}})
}

// `inbox.list`'s structured result with its watch (inbox/tools.rs ListResult and WatchView:
// `{entries, next_cursor, watch: {state: "off" | "seeding" | "on", folder?}}`, `folder` left out
// when there is none).
function inboxListPage(entries, cursor, watch) {
    return tool({entries: entries, next_cursor: cursor || null, watch: watch || {state: "off"}})
}

// `inbox.keep`'s answer for an entry it imported: asset.import's result (tools/asset_tools.rs
// ImportResult: `{ref, run_id?, handoff: {unlocks, made_stale, refs}, files: [{name, untrusted}],
// warnings, left_out?}`, `ref` the candidate ref of its file).
function inboxKept(ref, name, warnings) {
    return tool({ref: ref, run_id: "r_20261211_0900", handoff: {unlocks: [], made_stale: [], refs: [ref]},
                 files: [{name: name, untrusted: true}], warnings: warnings || []})
}

// `inbox.keep`'s answer for an entry kept already (inbox/tools.rs keep: `{ref, kept_as}`, both its
// `kept_as`).
function inboxAlreadyKept(keptAs) {
    return tool({ref: keptAs, kept_as: keptAs})
}

// `inbox.dismiss`'s (inbox/tools.rs DismissResult: `{dismissed}`).
function inboxDismissed(ids) {
    return tool({dismissed: ids})
}

// The `inbox` topic (inbox/mod.rs, the module docs and set_watch; watch.rs and tools.rs publish):
// `{kind: "new" | "kept" | "dismissed", import_id}`, and `{kind: "watching", state}`.
function inboxEvent(kind, importId) {
    return {kind: kind, import_id: importId}
}

function watchingEvent(state) {
    return {kind: "watching", state: state}
}

// inbox/tools.rs `unknown`: an import_id with no entry.
function inboxUnknown() {
    return refusal("inbox.unknown", "There is no inbox entry with this import_id; inbox.list lists them.")
}

// inbox/tools.rs keep: a copy that isn't the bytes its entry records is store.hash_conflict, with
// StoreError::Changed's words (store/write.rs, Display) and data `{path, expected, found}`.
function inboxHashConflict(path) {
    const r = refusal("store.hash_conflict", "`" + path + "` changed outside LILITH since the suite recorded it, so it "
                      + "was not used; start a new run with the changed file, or put the recorded one back")
    r.error.data = {path: path, expected: "b".repeat(64), found: "c".repeat(64)}
    return r
}

// `projects.list`'s structured result (tools/project_tools.rs, module docs' table: `{projects:
// [{project, name, status, assets}]}`).
function projectsList(rows) {
    return tool({projects: rows})
}

// tools/collection_tools.rs CollectionView, as `collections.list` lists it: `{id, name, kind:
// "search" | "collection", builtin?: "quick", rule? | refs?: [{ref, state, to?}]}`. The quick
// collection is the nil UUID (pipeline/collections.rs QUICK_COLLECTION_ID), listed first.
const quickId = "00000000-0000-0000-0000-000000000000"

function quickCollection(refs) {
    return {id: quickId, name: "Quick collection", kind: "collection", builtin: "quick", refs: refs || []}
}

function collection(id, name, refs) {
    return {id: id, name: name, kind: "collection", refs: refs || []}
}

function savedSearch(id, name, rule) {
    return {id: id, name: name, kind: "search", rule: rule || {}}
}

// `collections.list`'s structured result (collection_tools.rs ListResult).
function collectionsList(rows) {
    return tool({collections: rows})
}

// `collection.save`'s (collection_tools.rs SaveResult): `{collection, replaced_entry_id?}`.
function collectionSaved(view, replacedEntryId) {
    const s = {collection: view}
    if (replacedEntryId)
        s.replaced_entry_id = replacedEntryId
    return tool(s)
}

// `view` as `collections.list` lists it when it holds more than 100 refs (ARCH-025): its first 100,
// with `refs_truncated`.
function listedCut(view) {
    return Object.assign({}, view, {refs: view.refs.slice(0, 100), refs_truncated: true})
}

// `collection.get`'s (collection_tools.rs GetResult): `{collection, warnings?}`, the entry whole.
function collectionGot(view) {
    return tool({collection: view})
}

// `collection.delete`'s (collection_tools.rs module docs' table: `{entry_id}`).
function collectionDeleted(entryId) {
    return tool({entry_id: entryId})
}

// `trash.restore`'s (tools/trash_tools.rs RestoreResult: `{path, warnings?}`); a collection's
// restore answers registry/collections.yaml's path (restore_collection).
function trashRestored() {
    return tool({path: "registry/collections.yaml"})
}

// The `workspace` topic's collection event (collection_tools.rs, trash_tools.rs
// restore_collection): `{kind: "collection", id, previous?, replaced_entry_id?}`.
function collectionEvent(id, previous, replacedEntryId) {
    const e = {kind: "collection", id: id}
    if (previous)
        e.previous = previous
    if (replacedEntryId)
        e.replaced_entry_id = replacedEntryId
    return e
}

// The core's words for a name in use (pipeline/collections.rs name_taken), after the name the
// app puts before them from the error's data (lil-qt requests.rs named).
function nameTaken(name) {
    return refusalWith("collection.name_taken", "“" + name + "”: A saved search or collection has this name already.",
                       {name: name, collection: name})
}

// lil_protocol::app::ConfirmationView, and `app/confirmations.list`'s answer.
function confirmation(id, tool, created, over) {
    return Object.assign({id: id, tool: tool, arguments: {}, caller_kind: "mcp", covers: ["confirm"], state: "pending",
                          created: created, expires_at: "2026-12-31T00:00:00Z"}, over || {})
}

function confirmations(rows) {
    return app({confirmations: rows})
}

// The `confirmations` topic (confirm/mod.rs).
function confirmationEvent(kind, row) {
    return {kind: kind, confirmation: row}
}

// lil_protocol::app::DesktopSettings: what `desktop.get` and `app/desktop.set` answer, and the
// defaults of lil_schema::suite (every category on, quiet on, auto-pause off, keep-awake on).
function desktopSettings(over) {
    return Object.assign({notifications: {job_finished: true, job_failed: true, confirmation_waiting: true,
                                          cap_alert: true, director_decision: true, agent_activity: true,
                                          diagnostics: true},
                          quiet_while_fullscreen: true, fullscreen_autopause: false, keep_awake_gpu: true,
                          show_point_and_note: true, keep_awake_available: true,
                          notification_path: {toasts: "ready", shortcut: "ok", handlers: "ok"}}, over || {})
}

// lil_core::diagnostics::Health: what `diagnostics.health` answers (and a `diagnostics` `health`
// event's fields), on the file and with nothing wrong, with `over` merged in.
function diagnosticsHealth(over) {
    const beat = (id, interval) => ({id: id, last_run: "2026-12-20T10:00:00.000Z", interval_s: interval, late: false})
    return Object.assign({dropped: {client_queue_full: 0, payload_too_large: 0, store_queue_full: 0},
                          unknown_kinds: 0, store_write_failures: 0,
                          store_bytes: 12300000, store_cap: 100000000,
                          pinned_bytes: 1500000, pinned_cap: 50000000,
                          heartbeats: [beat("disk_filling", 60), beat("git_floor", 21600),
                                       beat("ui:image/frozen_interface", 600)],
                          clock_jumps: 0, store: "ok"}, over || {})
}

// The `desktop` topic's `{kind: "settings", settings}` (lil_core::desktop).
function settingsChanged(settings) {
    return {kind: "settings", settings: settings}
}

// lil_qt::setup::SetupReport, as the bridge's `finished` carries it.
function setupReport(over) {
    return Object.assign({app_missing: null, stopped: false, shortcut: {state: "written"}, scheme: {state: "written"},
                          notification_path: {toasts: "ready", shortcut: "ok", handlers: "ok"},
                          reread_error: null}, over || {})
}

// `asset.get`'s structured result for one asset (pipeline/detail.rs AssetDetail: the summary
// flattened, the manifest's lists as written), with `over` merged in. Its runs: 1.0.0's, with no
// `take` fields; 1.1.0's, picked automatically and restored from 1.0.0; and an open one whose
// take 1 is an EXR shown through its preview. `notes` is Appendix J's list (none here).
function assetGetResult(project, id, over) {
    const ws = "lil://0123456789abcdef/" + project + "/" + id
    const a = "a".repeat(64), b = "b".repeat(64)
    const run = (runId, status, created, target, files, extra) =>
        Object.assign({run_id: runId, path: "candidates/" + runId + "/", status: status, created: created,
                       target_version: target, files: files, selected: null, signed_off: null}, extra || {})
    const file = (runId, name, extra) =>
        Object.assign({path: "candidates/" + runId + "/" + name, role: "candidate", sha256: a}, extra || {})
    return Object.assign({
        ref: ws + "@1.1.0", project: project, asset_id: id, type: "image", status: "approved", version: "1.1.0",
        approved_version: "1.1.0", updated: "2026-12-01T10:00:00Z", needs_repair: false, stale: false, tags: [], rating: 3,
        label: null, runs_waiting: 1, working_doc: false,
        display: {path: "projects/" + project + "/assets/" + id + "/v1.1.0/b.png", sha256: b, media_kind: "image"},
        last_change: {to: "approved", by: "user", utc: "2026-12-01T10:00:00Z"}, repair: null,
        versions: [{version: "1.0.0", ref: ws + "@1.0.0#sha256=" + a, legacy: false},
                   {version: "1.1.0", ref: ws + "@1.1.0#sha256=" + b, legacy: false}],
        next_versions: {major: "2.0.0", minor: "1.2.0", patch: "1.1.1"}, proposed_bump: "minor",
        candidate_runs: [
            run("r_20261101_0900", "selected", "2026-11-01T09:00:00Z", "1.0.0", [file("r_20261101_0900", "a.png")],
                {selected: ["a.png"], signed_off: {by: "user", date: "2026-11-01", version: "1.0.0"}}),
            run("r_20261115_0900", "selected", "2026-11-15T09:00:00Z", "1.1.0",
                [file("r_20261115_0900", "b.png", {sha256: b})],
                {selected: ["b.png"], restored_from: "1.0.0",
                 signed_off: {by: "auto", date: "2026-11-15", version: "1.1.0",
                              auto_pick: {picked: "b.png", reason: "lowest_seed",
                                          candidates: [{file: "b.png", gates: {}}]}}}),
            run("r_20261201_0900", "open", "2026-12-01T09:00:00Z", "1.2.0", [
                file("r_20261201_0900", "x.exr", {take: 1, primary: true, flag: "pick", rating: 4}),
                file("r_20261201_0900", "x_prev.png", {role: "preview", take: 1, from: "x.exr", sha256: b}),
                file("r_20261201_0900", "y.png", {take: 2, primary: true, sha256: b})],
                {qa: {"y.png": {size: "pass", vision_score: 0.8}}})],
        human_edits: [], external: [],
        status_log: [{from: "planned", to: "draft", by: "core", utc: "2026-11-01T09:00:00Z"},
                     {from: "draft", to: "approved", by: "user", utc: "2026-11-01T09:05:00Z"}],
        trust: {},
        files: [{path: "v1.0.0/a.png", state: "ok"}, {path: "v1.1.0/b.png", state: "ok"}],
        uses: [{ref: project + "/img_sea@1.0.0", role: "reference", resolved: null,
                error: errorBody("asset.trashed", "The asset is in the trash.")}],
        used_by: [{ref: project + "/img_port", kind: "input"}]
    }, over || {})
}

// `asset.get_version`'s structured result (asset_read_tools.rs VersionDetail; see sealedVersion
// below): the sealed ref with `#sha256=`, `files[].path` asset-relative (`v<version>/<inside>`),
// `recipe` null without a snapshot's, `inputs` a list.
function versionDetail(project, id, version) {
    return {version: version, ref: "lil://0123456789abcdef/" + project + "/" + id + "@" + version + "#sha256=" + "e".repeat(64),
            files: [{path: "v" + version + "/a.png", sha256: "a".repeat(64), media_kind: "image", primary: true}],
            companions: [], recipe: null, inputs: [], signed_off: {by: "user", date: "2026-11-01", version: version},
            trust: {}}
}

// `asset.mark`'s structured result (tools/asset_tools.rs MarkResult: `{tags, rating, label,
// take?: {run_id, take, flag, rating}}`; `label` and a take's `flag` null for none).
function markResult(rating, label, take) {
    const s = {tags: [], rating: rating || 0, label: label || null}
    if (take)
        s.take = take
    return tool(s)
}

// `asset.deprecate`'s (tools/asset_tools.rs StatusResult: `{status}`).
function deprecated(status) {
    return tool({status: status})
}

// `asset.trash`'s (tools/asset_tools.rs TrashResult: `{entry_id, dependents: [<project>/<asset_id>]}`).
function trashed(entryId, dependents) {
    return tool({entry_id: entryId, dependents: dependents || []})
}

// A call that waits for a confirmation (lil_protocol::outcome::PendingConfirmation:
// `{confirmation_id, retry_token, expires_at, covers}`); `asset.trash` asks every caller.
function pendingConfirmation(id, token) {
    return {status: "pending_confirmation", confirmation_id: id, retry_token: token,
            expires_at: "2026-12-31T00:00:00Z", covers: ["confirm"]}
}

// The `workspace` topic's mirror of an asset's event (events.rs asset_changed:
// `{kind: "asset_changed", project, asset_id, change}`).
function assetChanged(project, id, change) {
    return {kind: "asset_changed", project: project, asset_id: id, change: change}
}

// The refusal of a take's mark on a closed run (tools/asset_tools.rs mark_request).
function runClosed() {
    return refusal("status.invalid_transition", "This run is closed: its marks don't change after sign-off.")
}

// What AssetListModel.get(row) gives for an AssetSummary, and so what the browser writes in
// Selection.rows (crates/lil-qt/src/asset_list.rs, Row::from_summary and Row::to_json): every role
// but `thumb`, a missing text as "", `repair` as `repair_kind`, `last_change` as `last_change_by`,
// `display` as `display_path` and `media_kind`, the Inbox roles empty.
function listRow(summary) {
    const text = v => typeof v === "string" ? v : ""
    const display = summary.display || {}
    const external = summary.external
    return {ref: summary.ref, project: summary.project, asset_id: summary.asset_id, type: text(summary.type),
            status: text(summary.status), approved_version: text(summary.approved_version),
            runs_waiting: summary.runs_waiting || 0, working_doc: !!summary.working_doc,
            external: Array.isArray(external) ? external.length > 0 : external === true,
            needs_repair: !!summary.needs_repair, repair_kind: summary.repair ? text(summary.repair.kind) : "",
            tags: (summary.tags || []).filter(t => typeof t === "string"), rating: summary.rating || 0,
            label: text(summary.label), open_notes: summary.open_notes || 0,
            deprecated: summary.status === "deprecated",
            last_change_by: summary.last_change ? text(summary.last_change.by) : "",
            display_path: text(display.path), media_kind: text(display.media_kind), untrusted: false,
            name: "", size: 0, detected_utc: "", inbox_state: "", refused: "", kept_as: "", metadata: "",
            stale: summary.stale === true}
}

// The same for an `inbox.list` entry (Row::from_inbox): `ref` is the import id, `asset_id` the
// name, `display_path` the copy (none for a refused entry), `metadata` the object as JSON text.
function inboxListRow(entry) {
    const text = v => typeof v === "string" ? v : ""
    const copied = !!entry.sha256 && !entry.refused
    return {ref: entry.import_id, project: "", asset_id: text(entry.name), type: "", status: "", approved_version: "",
            runs_waiting: 0, working_doc: false, external: false, needs_repair: false, repair_kind: "", tags: [],
            rating: 0, label: "", open_notes: 0, deprecated: false, last_change_by: "",
            display_path: copied ? "inbox/" + entry.import_id + "/" + entry.name : "", media_kind: text(entry.media_kind),
            untrusted: true, name: text(entry.name), size: entry.size || 0, detected_utc: text(entry.detected_utc),
            inbox_state: text(entry.state), refused: text(entry.refused), kept_as: text(entry.kept_as),
            metadata: entry.metadata && typeof entry.metadata === "object" ? JSON.stringify(entry.metadata) : "",
            stale: false}
}

// `asset.mark`'s structured result for asset-level marks with their tags (tools/asset_tools.rs MarkResult):
// `label` null for none.
function markResultWithTags(tags, rating, label) {
    return tool({tags: tags, rating: rating, label: label === undefined ? null : label})
}

// `inbox.dismiss`'s structured result (inbox/tools.rs DismissResult): the ids now dismissed.
function dismissResult(ids) {
    return tool({dismissed: ids})
}

// projects::Resolved for a link to a sealed version (projects/resolve.rs resolve_link): the ref
// where the asset is now, with the version's content hash.
function resolvedSealed(project, id, version) {
    return {kind: "sealed", ref: "lil://0123456789abcdef/" + project + "/" + id + "@" + version + "#sha256=" + "c".repeat(64),
            project: project, asset_id: id, version: version, read_only: true, redirected_from: []}
}

// projects::Resolved for a link that followed a rename (projects/resolve.rs resolve_link, through
// the redirects): the place the asset is now, `redirected_from` the names followed, the asked
// name first.
function resolvedRedirected(fromProject, fromId, project, id, version) {
    return {kind: "sealed", ref: "lil://0123456789abcdef/" + project + "/" + id + "@" + version + "#sha256=" + "c".repeat(64),
            project: project, asset_id: id, version: version, read_only: true,
            redirected_from: [fromProject + "/" + fromId, project + "/" + id], sha256_ok: true}
}

// A `candidate_runs` entry as `asset.get` returns it (the manifest's run as written; Appendix H
// "Manifest fields"): `{run_id, path, status, created, target_version, files, selected, signed_off}`,
// with `extra` merged in (`qa`: workspace-format I5, keyed by file name, then check id).
function candidateRun(runId, status, created, files, extra) {
    return Object.assign({run_id: runId, path: "candidates/" + runId + "/", status: status, created: created,
                          target_version: "1.2.0", files: files, selected: null, signed_off: null}, extra || {})
}

// A run's `files[]` entry (Appendix H "Manifest fields": `take?`, `primary?`, `flag?`, `rating?`,
// `from?` beside `path`, `role` and `sha256`), with `extra` merged in.
function runFile(runId, name, extra) {
    return Object.assign({path: "candidates/" + runId + "/" + name, role: "candidate", sha256: "a".repeat(64)},
                         extra || {})
}

// `signed_off.auto_pick` (Appendix H; lil_schema takes.rs AutoPick: `{picked, reason: "vision_score" |
// "lowest_seed", candidates: [{file, gates: {<name>: "pass" | "fail"}, vision_score?, vision_reason?}]}`).
function autoPick(picked, reason, candidates) {
    return {picked: picked, reason: reason, candidates: candidates}
}

// `asset.signoff`'s answer (tools/asset_tools.rs SignoffResult: `{ref, version, handoff, warnings}`;
// its `handoff` is pipeline/record.rs HandOff `{unlocks, made_stale, refs}`, `refs` the version's ref).
function signedOff(ref, version) {
    return tool({ref: ref, version: version, handoff: {unlocks: [], made_stale: [], refs: [ref]}, warnings: []})
}

// The refusal of a sign-off whose version is taken (pipeline/signoff.rs plan_signoff_with).
function versionExists(version, assetId) {
    return refusal("version.exists", "Version " + version + " of `" + assetId + "` is signed off already; confirm another bump.")
}

// ---- Task 19: versions and the Inspector's actions --------------------------------------------

// An `asset.get` `versions` entry (pipeline/detail.rs VersionEntry) for a legacy version: no
// snapshot and no run signed off as it (CORE-033), so the bridge's row has no date and no signer.
function legacyVersion(project, id, version) {
    return {version: version, ref: "lil://0123456789abcdef/" + project + "/" + id + "@" + version + "#sha256=" + "d".repeat(64),
            legacy: true}
}

// The same for a legacy version holding a cloud-only file (ruling P2b-R32): `cloud_only: true`, and
// its ref has no `#sha256`.
function cloudOnlyVersion(project, id, version) {
    return {version: version, ref: "lil://0123456789abcdef/" + project + "/" + id + "@" + version, legacy: true,
            cloud_only: true}
}

// `asset.restore_version`'s structured result (tools/asset_tools.rs RestoreResult: `{ref, version,
// restored_from, handoff: HandOff {unlocks, made_stale, refs}, warnings}`).
function restoreResult(project, id, version, from, warnings) {
    return tool({ref: "lil://0123456789abcdef/" + project + "/" + id + "@" + version + "#sha256=" + "e".repeat(64),
                 version: version, restored_from: from, handoff: {unlocks: [], made_stale: [], refs: []},
                 warnings: warnings || []})
}

// `asset.accept_move`'s (tools/asset_tools.rs AcceptMoveResult: `{project, asset_id, redirect:
// {from, to}, warnings}`, the redirect's names `<project>/<asset_id>`).
function acceptMoveResult(project, id, from) {
    return tool({project: project, asset_id: id, redirect: {from: from, to: project + "/" + id}, warnings: []})
}

// `asset.make_independent`'s (tools/asset_tools.rs MakeIndependentResult: `{creation_uuid}`).
function madeIndependent() {
    return tool({creation_uuid: "0f1e2d3c-4b5a-4968-8778-695a4b3c2d1e"})
}

// `app/asset.trust`'s answer (lil_protocol::app::AssetTrustResult: `{trusted: [path]}`).
function trustResult(paths) {
    return app({trusted: paths})
}

// A `human_edits` entry as the core writes it (watch/mod.rs human_edit: `{path (asset-relative),
// sha256, previous_sha256, date (YYYY-MM-DD)}`, `actor` for an agent edit; lil_schema HumanEdit),
// with `over` merged in (`actor: {kind}`, `relabelled: {utc}`).
function humanEdit(path, over) {
    return Object.assign({path: path, sha256: "f".repeat(64), previous_sha256: "a".repeat(64), date: "2026-11-20"},
                         over || {})
}

// `app/asset.ai_edit`'s answer (lil_protocol::app::AiEditResult: `{human_edit}`, the entry as the
// manifest now holds it: `actor: {kind: "claude_code"}` and `relabelled: {utc}` set,
// lil_schema manifest.rs set_human_edit_actor).
function aiEditResult(edit) {
    return app({human_edit: Object.assign({}, edit, {actor: {kind: "claude_code"},
                                                     relabelled: {utc: "2026-12-05T10:00:00Z"}})})
}

// A `trust` record (lil_schema attribution.rs TrustRecord: `{state, sources: [{kind, ref}],
// marked_trusted?: {utc}}`).
function trustRecord(state) {
    const r = {state: state, sources: [{kind: "import", ref: "import:2026-11-20"}]}
    if (state === "trusted")
        r.marked_trusted = {utc: "2026-11-21T00:00:00Z"}
    return r
}

// `repair` in AssetSummary (index/repair.rs's wire forms): `moved {from, to}`, `copy {other}`,
// `duplicate_uuid {other}`, `invalid` (no other field); names are `<project>/<asset_id>`.
function repairMoved(from, to) {
    return {kind: "moved", from: from, to: to}
}

function repairCopy(other) {
    return {kind: "copy", other: other}
}

function repairDuplicate(other) {
    return {kind: "duplicate_uuid", other: other}
}

function repairInvalid() {
    return {kind: "invalid"}
}

// `asset.trash`'s confirmation facts (lil_protocol::app::TrashFacts: `{dependents (at most 50),
// dependents_total, versions, locked?, locked_total?}`, `locked` and `locked_total` left out when
// there are none).
function trashFacts(dependents, total, versions, locked, lockedTotal) {
    const f = {dependents: dependents, dependents_total: total, versions: versions}
    if (locked && locked.length > 0) {
        f.locked = locked
        f.locked_total = lockedTotal
    }
    return f
}

// The core's refusals with its own words: `version.exists` (asset_tools.rs restore_version),
// `repair.not_needed` (projects/repair.rs, REPAIR_NOT_NEEDED_MESSAGE then the reason),
// `store.hash_conflict` (asset_tools.rs restore_files), `manifest.needs_repair` (store/write.rs
// StoreError::NeedsRepair), `asset.in_use` (ASSET_IN_USE_MESSAGE, `data {by}`).
function restoreVersionExists(id, version) {
    return refusal("version.exists", "Version " + version + " of `" + id + "` has a folder already; confirm another "
                   + "bump. The folder: `v" + version + "/`")
}

function repairNotNeeded() {
    return refusal("repair.not_needed", "This asset doesn't need that repair. asset.accept_move accepts a folder "
                   + "moved outside the suite (project.status lists them under moved).")
}

function hashConflict(project, id, version) {
    return refusal("store.hash_conflict", "The sealed version " + version + " was changed outside LILITH, so it can't "
                   + "be restored as it was; a file can't be read: `projects/" + project + "/assets/" + id + "/v"
                   + version + "/a.png`")
}

function needsRepair(project, id, version) {
    const path = "projects/" + project + "/assets/" + id + "/v" + version + "/manifest.snapshot.json"
    return refusalWith("manifest.needs_repair", "a manifest needs repair: it can't be edited as one, so it was left as "
                       + "it is: `" + path + "`", {path: path})
}

function inUse() {
    const r = refusal("asset.in_use", "This asset is in use by a job, a sign-off or an open document. Try again when that is done.")
    r.error.data = {by: "job"}
    return r
}

// --- Task 20: `ref.resolve` and the refusals of an open request ---

// The codes `ref.resolve` refuses with that the list above lacks (lil_protocol::codes).
codes["ref.hash_mismatch"] = ["data_conflict", "after_resolve"]
codes["ref.redirect_broken"] = ["user_fixable", "after_resolve"]
codes["ref.invalid"] = ["user_fixable", "after_resolve"]
codes["workspace.required"] = ["user_fixable", "after_resolve"]

// A refusal with its `data` (lil_protocol::outcome::ErrorBody's `data`).
function refusalWith(code, message, data) {
    const e = errorBody(code, message)
    e.data = data
    return {status: "error", error: e}
}

// `ref.resolve`'s answer (projects/resolve.rs Resolved; tools/ref_tools.rs): the fields given in
// `fields`, `read_only` true only for `sealed`, `redirected_from` [] unless given. A field left
// out is absent, as the core leaves it out.
function resolved(kind, fields) {
    return tool(Object.assign({kind: kind, read_only: kind === "sealed", redirected_from: []}, fields || {}))
}

// `ref.resolve {ref}` of a sealed ref (Resolver::resolve_ref): the ref at the end name with the
// version's content hash, the project, asset and version, no `file`; `redirected_from` the names
// before the end, the asked name first; `sha256_ok` true when the ref carried a hash.
function resolvedSealedRef(ws, project, id, version, redirectedFrom, hashed) {
    const f = {ref: "lil://" + ws + "/" + project + "/" + id + "@" + version + "#sha256=" + "c".repeat(64),
               project: project, asset_id: id, version: version, redirected_from: redirectedFrom || []}
    if (hashed)
        f.sha256_ok = true
    return resolved("sealed", f)
}

// `ref.resolve {path}` of a file in a sealed version folder (Resolver::resolve_path): `file` the
// workspace-relative path, no redirect followed.
function resolvedSealedPath(ws, project, id, version, file) {
    return resolved("sealed", {ref: "lil://" + ws + "/" + project + "/" + id + "@" + version + "#sha256=" + "c".repeat(64),
                               project: project, asset_id: id, version: version,
                               file: "projects/" + project + "/assets/" + id + "/v" + version + "/" + file})
}

// `ref.resolve` of a take's file (a candidate ref, or its path): the candidate ref and `file`.
function resolvedCandidate(ws, project, id, run, file) {
    return resolved("candidate", {ref: "lil://" + ws + "/" + project + "/" + id + "@candidate/" + run + "/" + file,
                                  project: project, asset_id: id,
                                  file: "projects/" + project + "/assets/" + id + "/candidates/" + run + "/" + file})
}

// `ref.resolve {path}` of the asset's folder: no ref, no version, no file.
function resolvedAsset(project, id) {
    return resolved("asset", {project: project, asset_id: id})
}

// `ref.resolve {path}` of a file in the Inbox: `file` only.
function resolvedInbox(file) {
    return resolved("inbox", {file: file})
}

// `ref.resolve {path}` of anything else: nothing but the kind.
function resolvedOutside() {
    return resolved("outside")
}

// The refusals, each in the core's words and with its `data` (projects/resolve.rs); one whose data
// names an asset or a ref comes with that before it (lil-qt requests.rs named).
function hashMismatch(ref, name, version, redirectedFrom) {
    return refusalWith("ref.hash_mismatch", "Ref " + ref + ": The ref names a version with a content hash that "
                       + "version doesn't have: it was renumbered or its files changed. asset.get lists its versions with their hashes. The "
                       + "version: " + name + "@" + version,
                       {ref: ref, expected: "a".repeat(64), found: "b".repeat(64), redirected_from: redirectedFrom || []})
}

function assetTrashed(entryId) {
    return refusalWith("asset.trashed", "This asset is in the trash (entry " + entryId + "). Restore it with trash.restore.",
                       {entry_id: entryId})
}

function assetUnknownName(project, id) {
    return refusalWith("asset.unknown", "Asset " + project + "/" + id + ": There is no such asset in this project, no "
                       + "redirect from it and nothing of it in the trash; assets.query lists the assets there are.",
                       {project: project, asset_id: id})
}

function redirectBroken(from, to) {
    return refusalWith("ref.redirect_broken", "A redirect leads nowhere: its chain ends at a name with no asset folder "
                       + "that isn't in the trash. The chain: " + from + " → " + to,
                       {chain: [from, to], reason: "target_missing", to: to})
}

function refInvalid(ref, why) {
    return refusalWith("ref.invalid", "Ref " + ref + ": " + why, {ref: ref})
}

function redirectsNeedRepair(why) {
    return refusalWith("manifest.needs_repair", "The redirects file needs repair: no ref can be resolved through it "
                       + "until it is fixed by hand (or taken back from git); project.status lists it: "
                       + "registry/redirects.yaml\n" + why,
                       {path: "registry/redirects.yaml", why: why})
}

// `trash.restore`'s answer (tools/trash_tools.rs RestoreResult): the restored path.
function restored(path) {
    return tool({path: path})
}

// Task 25: `asset.get_version`'s answer as the core builds it (crates/lil-core/src/tools/
// asset_read_tools.rs, VersionDetail and its `files`, VersionFile): `ref` is the sealed ref with the
// version's content hash (lil_schema refs.rs, AssetRef::Sealed's Display), `files[].path` is
// asset-relative, `v<version>/<path in the version>` (`format!("{prefix}{inside}")`), `sha256` is
// null when it isn't recorded and the file can't be read, `primary` is true for a file the sign-off
// chose and not as a companion; `recipe` is null without a snapshot's, `inputs` a list, `signed_off`
// the run's (manifest "signed_off" {by, date, version}).
function sealedVersion(project, id, version, files) {
    return tool({version: version, ref: "lil://0123456789abcdef/" + project + "/" + id + "@" + version + "#sha256=" + "e".repeat(64),
                 files: files, companions: [], recipe: null, inputs: [],
                 signed_off: {by: "user", date: "2026-11-01", version: version}, trust: {}})
}

// One of its `files` (VersionFile): `media_kind` as lil_schema display.rs media_kind_of names it by
// the extension (png and jpg: "image"; glb: "model_3d").
function versionFile(version, inside, sha256, primary) {
    const ext = inside.split(".").pop().toLowerCase()
    const kind = ["png", "jpg", "jpeg", "webp", "psd"].indexOf(ext) >= 0 ? "image" : ext === "glb" ? "model_3d" : "other"
    return {path: "v" + version + "/" + inside, sha256: sha256, media_kind: kind, primary: primary}
}

// --- Plan 6c: the backup tools (crates/lil-core/src/tools/backup_tools.rs, backup/status.rs) ---

// The codes the backup tools refuse with that the list above lacks (lil_protocol::codes).
codes["backup.no_destination"] = ["user_fixable", "after_resolve"]
codes["backup.destination_missing"] = ["user_fixable", "after_resolve"]
codes["backup.synced_folder"] = ["user_fixable", "after_resolve"]
codes["backup.same_disk"] = ["user_fixable", "never"]
codes["backup.busy"] = ["transient", "same_idempotency_key"]
codes["backup.wrong_password"] = ["user_fixable", "after_resolve"]
codes["backup.tool"] = ["external_down", "after_resolve"]
codes["store.disk_full"] = ["user_fixable", "after_resolve"]
// What a core without `backups.v1` answers for a backup tool.
codes["tool.unknown"] = ["user_fixable", "after_resolve"]

// One destination of `backup.status` (status.rs DestinationStatus): a drive's `pending_copies` 0,
// `monthly_cost` null, `protection` "this PC"; `last_run` null until a run, `last_seen`/`last_ok`
// RFC 3339 UTC or null; `checking` true only for a new drive LILITH is still checking.
function backupDestination(id, label, over) {
    return Object.assign({id: id, kind: "drive", label: label, seen: true, away: false, backups_missing: false, check_problem: null,
                          last_seen: null, last_ok: null, last_run: null, size_bytes: null, pending_copies: 0, monthly_cost: null,
                          protection: "this PC", checking: false}, over || {})
}

// A destination's `last_run` (status.rs LastRunStatus); `files_unread`/`files_unread_cut` only for
// `ui:*` and `cli`, and only for a partial run.
function backupLastRun(at, outcome, over) {
    return Object.assign({at: at, outcome: outcome, code: null, message: null, failed_step: null,
                          partial_count: 0}, over || {})
}

// `backup.status`'s answer (status.rs Status): `running` {destination, phase, percent} or null.
function backupStatus(state, line, destinations, running) {
    return tool({state: state, line: line, destinations: destinations || [], running: running || null})
}

// The `backups` topic's `backup_changed` (backup_tools.rs Backups::changed): `destination` an
// id or null, `phase` a phase key or null, `job` the run's job id or null.
function backupChanged(state, line, destination, phase, job) {
    return {kind: "backup_changed", state: state, line: line,
            destination: destination || null, phase: phase || null, job: job || null}
}

// A destination's record as `backup.destinations` and `backup.destination_add` give it
// (backup_tools.rs RecordView).
function backupRecord(id, label, repoId, guid) {
    return {id: id, kind: "drive", label: label, created: "2026-12-19T10:00:00Z", repo_id: repoId,
            volume_guid: guid, marker: id, path: "LILITH-Backups\\" + repoId}
}

// A drive that could be a destination (backup_tools.rs CandidateView): `why_not` null or
// "same_disk" | "synced" | "no_room" | "not_fixed_or_removable", `provider` only with "synced",
// `has_backups` whether it holds LILITH backups no destination here names.
function backupCandidate(guid, root, label, freeBytes, whyNot, provider, hasBackups) {
    const c = {volume_guid: guid, root: root, label: label, free_bytes: freeBytes, why_not: whyNot || null,
               has_backups: hasBackups === true}
    if (provider)
        c.provider = provider
    return c
}

function backupDestinations(records, candidates) {
    return tool({destinations: records, candidates: candidates})
}

// `backup.destination_add`'s answer: the sheet (password in 13 groups of 4, and its text) only to
// the call that made the password; null otherwise and in a retry's stored answer.
function backupAdded(record, sheet) {
    return tool({destination: record, recovery_sheet: sheet || null})
}

function backupRemoved(id) {
    return tool({id: id})
}

// The confirmations' facts (lil_protocol::app::BackupAddFacts, BackupRemoveFacts).
function backupAddFacts(guid, root, volumeLabel, label, freeBytes, newPassword, sheetTo) {
    return {volume_guid: guid, root: root, volume_label: volumeLabel, label: label, free_bytes: freeBytes,
            new_password: newPassword, sheet_to: sheetTo}
}

function backupRemoveFacts(id, label) {
    return {id: id, label: label}
}

// `backup.run`'s job result (backup_tools.rs RunRow), one row per destination.
function backupRunRow(destination, outcome, over) {
    return Object.assign({destination: destination, outcome: outcome, code: null, backup_id: null,
                          bytes_added: null, partial_count: 0, ms: 0}, over || {})
}

// The refusals with the core's own words (backup_tools.rs NOT_ALLOWED, NO_DESTINATION;
// backup/run.rs BUSY_MESSAGE).
function backupNotAllowed() {
    return refusal("caller.not_allowed", "Backups are started by you, in the Backups panel or with lil backup; this "
                   + "session can only read their state.")
}

function backupNoDestination() {
    return refusal("backup.no_destination", "There is no backup drive yet. Add one in the Backups panel.")
}

function backupBusy() {
    return refusal("backup.busy", "A backup is already running. Wait for it to finish.")
}

// `backup.list`'s answer (backup_tools.rs ListResult): rows newest first, `next_cursor` left out on
// the last page.
function backupList(destination, rows, cursor) {
    const s = {destination: destination, backups: rows}
    if (cursor)
        s.next_cursor = cursor
    return tool(s)
}

// One backup of `backup.list` (backup_tools.rs BackupRow): no path.
function backupRow(id, time, workspace, over) {
    return Object.assign({id: id, time: time, workspace: workspace || null,
                          tags: workspace ? ["manual", "ws-" + workspace] : ["manual"], files: 12, bytes: 4096},
                         over || {})
}

// `backup.run`'s and `backup.restore`'s answer (backup_tools.rs RunSubmitted): the job's summary.
function backupJobSubmitted(job) {
    return tool({job: job})
}

// `job.wait`'s answer (job_tools.rs WaitResult).
function jobWaited(job, done) {
    return tool({job: job, done: done})
}

// A restore job's result (backup_tools/restore.rs Restored), as a `ui:*` caller reads it.
function backupRestored(folder, over) {
    return Object.assign({folder: folder, outcome: "ok", files: 3, bytes: 2048, verified: 2, mismatched: [],
                          overlay: false}, over || {})
}

// The `job:<id>` topic's events (jobs/runner.rs): a status change with the job's summary, and
// progress.
function jobStatusEvent(job) {
    return {kind: "status", job: job}
}

function jobProgress(value, max) {
    return {kind: "progress", value: value, max: max}
}

// A restore's refusals in the core's words (backup/restore.rs, backup/run.rs).
const restoreRefusals = {
    notEmpty: ["params.invalid", "That folder isn't empty. Pick an empty or new folder."],
    inside: ["params.invalid", "That folder is inside a workspace or LILITH's own folders. Pick a folder outside them."],
    notAFolder: ["params.invalid", "That is a file, not a folder. Pick an empty or new folder."],
    synced: ["backup.synced_folder", "That folder is synced by OneDrive. Pick a folder that isn't synced."],
    noRoom: ["store.disk_full", "That drive has 1.5 GiB free and the restore needs about 2 GiB. Pick another folder."],
    gone: ["params.invalid", "That backup isn't on Blue drive any more."],
    notHeld: ["params.invalid", "That backup doesn't hold what you picked."],
    busy: ["backup.busy", "A backup is running. Wait for it to finish, then restore."],
}

function restoreRefusal(which) {
    const r = restoreRefusals[which]
    return refusal(r[0], r[1])
}

// lil_core::diagnostics::Finding, as `diagnostics.findings` lists it and `diagnostics.finding`
// answers it (findings.rs): an open finding at the core, new, once, with `over` merged in.
// `explanation` is the code's page (the core fills it in from lil_protocol::explanations; the panel
// reads pages through Core.explanationPage, so here it is left empty).
function finding(over) {
    return Object.assign({id: "F-0a1b2c", code: "store.orphan", place: "workspace:0123456789abcdef", state: "new",
                          needs_you: true, first_at: "2026-12-20T09:00:00.000Z", last_at: "2026-12-20T10:00:00.000Z",
                          occurrences: 1, causes: [], explanation: null}, over || {})
}

// One of a finding's fixes, as `diagnostics.finding`'s `fixes` names it (fixes.rs FixOffer): `undo`
// is "none", "nothing" or "undoable".
function fixOffer(id, label, asks, undo) {
    return {id: id, label: label, asks: asks, undo: undo}
}

// `diagnostics.finding`'s answer (tools.rs FindingAnswer) for `f`, with `over` merged in: its
// occurrences, no fix runs, no known issue, "what changed" with no earlier good run, and `fixes`.
function findingDetail(f, fixes, over) {
    return Object.assign({finding: f,
                          occurrences: [{finding: f.id, at: f.last_at, seq: 1, message: "Something went wrong.", repeats: 1}],
                          what_changed: {against: null, fields: [], reason: "no_earlier_good_run"},
                          fixes: fixes || []}, over || {})
}

// A fix run (fixes.rs FixRun): `result` "done", "failed" or "undone".
function fixRun(id, findingId, fix, result) {
    return {id: id, finding: findingId, fix: fix, at: "2026-12-20T10:05:00.000Z", result: result}
}

// One `diagnostics.checks` row (checks.rs CheckInfo), with `over` merged in; `suggestion` only
// while its last run is `info` and an offer completes it.
function checkInfo(over) {
    return Object.assign({id: "claude.rules", code: "check.claude.rules", runs: "start", needs_engine: false,
                          interval_s: 21600, last_run: "2026-12-20T10:00:00.000Z", state: "ok"}, over || {})
}

// The suggestion the `claude.rules` check makes while its last run is `info` (fixes.rs
// Suggestion; the text and the offer as the core gives them).
function claudeRulesSuggestion() {
    return {text: "Claude Code is missing permission rules for the suite's tools in this workspace, so it asks you before it uses them.",
            fix: fixOffer("claude_rules", "Add the Claude Code rules", true, "none")}
}

// The quiet panel's findings as the grabs and the owner-facing words test show them: one at the
// core that doesn't need you, ComfyUI out of memory come back, an orphan at a workspace with the
// workspace's orphans check it caused, and the Git floor check snoozed.
function quietFindings() {
    return [
        finding({id: "F-0a1b2e", code: "confirm.denied", place: "process:lil-core", needs_you: false, state: "ongoing"}),
        finding({id: "F-0a1b30", code: "comfyui.out_of_memory", place: "engine:comfyui", state: "came_back", occurrences: 4}),
        finding(),
        finding({id: "F-0a1b2f", code: "check.workspace.orphans", place: "check:workspace.orphans", caused_by: "F-0a1b2c"}),
        finding({id: "F-0a1b2d", code: "check.git_floor", place: "check:git_floor", state: "snoozed",
                 snoozed_until: "2026-12-21T10:00:00.000Z", occurrences: 2})
    ]
}

// `workspaces.list`'s rows (workspace_tools.rs) for the quiet findings' workspace.
function quietWorkspaces() {
    return [{id: "0123456789abcdef", path: "D:/art/sketchbook", name: "Sketchbook", default: true, served: true, missing: false}]
}

// Findings at places the core doesn't look at any more (findings.rs, "Not checked any more"): a
// workspace that is neither open nor the default, a drive that holds none of the folders, and a
// backup drive that was removed.
function notCheckedFindings() {
    return [
        finding({id: "F-0a1b40", place: "workspace:fedcba9876543210", state: "ongoing", not_checked: true}),
        finding({id: "F-0a1b41", code: "disk.filling", place: "volume:0a1b2c3d-0000-4000-8000-00000000000a", not_checked: true}),
        finding({id: "F-0a1b42", code: "check.backup.drive", place: "check:backup.drive.dst_0a1b2c3d", not_checked: true})
    ]
}

// `workspaces.list`'s rows with the workspace of those findings.
function workspacesWithAnOldOne() {
    return quietWorkspaces().concat([{id: "fedcba9876543210", path: "D:/art/harbor", name: "Harbor", default: false,
                                      served: false, missing: false}])
}

// `diagnostics.finding`'s answer for the quiet findings' orphan (`f`): its two fixes, one occurrence
// and what changed since the last run that worked.
function quietDetail(f) {
    return findingDetail(f, [fixOffer("orphan_put_back", "Put the orphan back", false, "undoable"),
                             fixOffer("orphan_trash", "Move the orphan to the trash", true, "undoable")], {
        occurrences: [{finding: f.id, at: "2026-12-20T10:00:00.000Z", seq: 1, repeats: 1,
                       message: "A file in the workspace isn't in any asset: projects/sketchbook/stray.png"}],
        what_changed: {against: {kind: "core_start", key: "s", ended: "2026-12-19T18:00:00.000Z"},
                       fields: [{field: "suite.version", change: "changed", was: "0.4.0", now: "0.5.0"}]}})
}

// What the Suggested setup's confirmation says it will do, as the core words it
// (doctor_tools.rs claude_rules_will) for a build without the test channel's tools, its default
// workspace "Sketchbook" in D:\art\sketchbook.
function claudeRulesWill() {
    return "Add the Claude Code rules. It adds permission rules for the suite's tools to the Claude Code settings of "
        + "the default workspace \"Sketchbook\", in the file D:\\art\\sketchbook\\.claude\\settings.json. Claude Code may use "
        + "without asking 79 tools: "
        + "asset (accept move, collect, deprecate, get, get version, import, make independent, mark, pin input, request signoff, "
        + "restore version, signoff); assets (query); caps (get); collection (get, save); collections (list); desktop (get); "
        + "diagnostics (bundle, check run, checks, clear thumbs, dismiss, events, finding, findings, fix, health, mark fixed, "
        + "recent, seen, snooze, thumbs, undo); doc (list open); engines (environment, start, status); handlers (for); "
        + "inbox (dismiss, keep, list); job (cancel, estimate, move, retry, wait); jobs (list); lilref (write); models (report); "
        + "note (add, remove, update); notify (claude code); orphan (put back); project (context, create, set status, status); "
        + "projects (list); ref (resolve); resource (get, list, save); telemetry (energy, jobs, series, snapshot); "
        + "trash (list, restore); ui (show); usage (summary); watch (notify); workspace (create, doctor, set default); "
        + "workspaces (list); the suite's status; opening things in another app. It asks you each time before using 7 tools: "
        + "asset (trash); collection (delete); engines (comfyui install node, restart, stop); orphan (trash); resource (delete). "
        + "Each rule is added under both names Claude Code gives the suite's tools. Your own rules and everything else in the "
        + "file are kept, and your user-level Claude Code settings are not touched. Nothing changes unless you approve."
}

// The arguments `diagnostics.fix` sends with a finding's fix that asks first (fixes.rs
// Diagnostics::ask): the finding, the fix and what it will do, in the core's words.
function fixAskArguments(findingId, fix, will) {
    return {finding: findingId, fix: fix, will: will}
}

// What "Move the orphan to the trash" says it will do (fixes.rs, the orphans' scope), for one
// orphan of the workspace "Sketchbook" in D:\art\sketchbook.
function orphanTrashWill() {
    return "Move the orphan to the trash. It moves 1 orphan of the workspace \"Sketchbook\" in the folder "
        + "D:\\art\\sketchbook to the workspace trash, from where it can be restored: "
        + "projects/sketchbook/assets/chr_paper_crane/candidates/r_stray."
}

// What "Restart the core" says it will do while jobs are queued or running (fixes.rs RestartCore,
// RestartByDrain::interrupts).
function restartCoreWill() {
    return "Restart the core. What the core is running is interrupted and not run again: the queued and running "
        + "jobs. Open documents keep working and keep autosaving; AI and workspace actions wait until the core is back."
}

// ---- the picture tools (Appendix H "Picture tools", "Picture jobs") -------------------------------
// tst_real_core_generate.qml compares them with what a real core answers.

// A model of `image.profiles` (image/tools.rs ProfileRow).
function imageProfile(over) {
    return Object.assign({id: "anima", name: "Anima", scope: "shipped", is_default: true, best_for: [],
                          presets: [[1024, 1024], [832, 1216], [1216, 832], [1344, 768]], multiple: 16,
                          min_side: 512, max_side: 2048, uses_negative: false, add_ons: [],
                          licence: {name: "Test licence", url: "https://example.com/licence", note: "A note.",
                                    flags: ["non_commercial"], read: "2026-12-01"},
                          state: "installed", missing: [], finish: {state: "installed", missing: []}}, over || {})
}

// An add-on of a model.
function imageAddOn() {
    return {name: "example.safetensors", size: 1, sha256: "00", strength: 1}
}

// `refused`: the models that can't be used.
function imageProfiles(rows, refused) {
    return tool({profiles: rows, refused: refused || []})
}

// A model that breaks the shape, and the sentence that says how (lil-schema's model_profile.rs).
function refusedProfile(id, name, why) {
    return {id: id, name: name, scope: "personal", why: why || "`files` has no file with the role `vae`."}
}

// What a model has over imageProfile() when `files` ({name, size, folder} each) aren't there.
function filesMissing(files) {
    const list = files.map(f => "`" + f.name + "`, " + f.size + " bytes, in `models\\" + f.folder + "`"
                                + (f.instead ? " (" + f.instead + ")" : "")).join("; ")
    return {state: "missing", missing: files,
            why: files.length === 1 ? "A model file is missing in ComfyUI's folder: " + list + ". Put it there and try again."
                                    : "Model files are missing in ComfyUI's folder: " + list + ". Put each one there and try again."}
}

// A file `missing` names. `instead`: what stands in its place, for one where something does.
function missingFile(name, size, folder, instead) {
    return Object.assign({name: name, size: size, folder: folder}, instead ? {instead: instead} : {})
}

// Two of the words for `instead` (image/words.rs).
const onlyInTheCloud = "it is there, but only in the cloud: keep it on this device"
const anotherFile = "the file with that name there is another one"

// `why` of a model whose ComfyUI is another program's (image/words.rs `elsewhere`).
const elsewhere = "The ComfyUI that answers on port 8188 takes its models from `D:\\art\\ComfyUI`, and not from the ComfyUI that "
    + "LILITH is set up for. Close that ComfyUI, or set root under [engines.comfyui] in suite.toml to its folder."

// `image.generate`'s answer.
function imageRequested(jobId, assetId, seeds, over) {
    return tool(Object.assign({job_id: jobId, project: "sketchbook", asset_id: assetId, profile: "anima", seeds: seeds}, over || {}))
}

// An `image.generate` job's summary.
function imageJob(id, status, over) {
    return job(id, status, Object.assign({kind: "image.generate", project: "sketchbook"}, over || {}))
}

// The same, done: `made` of `requested` pictures as a run of the asset `ref`, `over` replacing fields
// of its result (image/generate/job.rs `done`; the job's Record step adds `handoff` and `warnings`).
function imageJobDone(id, ref, made, requested, over) {
    const run = "r_20261230_0901"
    const [project, asset] = ref.split("/").slice(-2)
    const names = Array.from({length: made}, (_, i) => run + "/" + run + "_" + (i + 1) + ".png")
    const refs = names.map(n => ref + "@candidate/" + n)
    return imageJob(id, "succeeded", {result: {structured: Object.assign({
        run_id: run, ref: refs[0], files: names.map(n => "projects/" + project + "/assets/" + asset + "/candidates/" + n),
        requested: requested, made: made, handoff: {unlocks: [], made_stale: [], refs: refs}, warnings: []}, over || {}),
                                               artifacts: []}})
}

// The same, ended by `error` (jobs/runner.rs `job_error`: a job that can be sent again says so).
function imageJobFailed(id, code, message, over) {
    const e = errorBody(code, message)
    if (e.retry !== "never")
        Object.assign(e, {retry: "after_resolve", fix: {ui_action: {id: "retry_job", label: "Retry the job"}}})
    return imageJob(id, "failed", Object.assign({error: e}, over || {}))
}

// `image.finish`'s answer.
function imageFinishing(jobId, assetId, over) {
    return tool(Object.assign({job_id: jobId, project: "sketchbook", asset_id: assetId, profile: "anima"}, over || {}))
}

// An `image.finish` job's summary, from any `image.generate` one: a finish is recorded as a round of
// one picture.
function finishJob(job) {
    return Object.assign({}, job, {kind: "image.finish"})
}

// What a run's recipe says of how it was made (image/recipe.rs), the parts the kit reads and the
// prompt, which it never shows. `pass`: "draft" or "finish".
function pictureRecipe(pass, profile) {
    return {source: pass === "finish" ? "image.finish" : "image.generate", pass: pass, prompt: "a red cube on a table",
            profile: {id: profile || "anima", hash: "a".repeat(64)}}
}

// A progress event of the engine's, which names the node it is at.
function jobProgressAt(node, value, max) {
    return {kind: "progress", value: value, max: max, node: node}
}

// `job:<id>`'s snapshot of a job the core doesn't know (jobs/mod.rs).
function jobGone(id) {
    return {error: errorBody("job.unknown", "There is no job \"" + id + "\" here.")}
}
