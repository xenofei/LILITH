// FakeCore: Core's API (module Lilith.Core, APP-028) for the QML tests, scripted by the test.
//
// A test reads what was asked (`calls`, `cancelled`, `subscribed`, `subscriberCount(topic)`,
// `resends`) and answers:
//   respond(id, outcome)    the wire outcome of a request: {status: "ok", ...result},
//                           {status: "error", error} or {status: "pending_confirmation", ...}
//   emit(topic, kind, data) an event (kind "event", "snapshot" or "resync_required"); each topic
//                           counts its own seq
//   topicSubscribed(topic)  Core's signal that a topic's subscribe was answered (never sent by
//                           itself)
//   emitFromCore(topic, kind, data)
//                           the same, through the bridge's event step (previews), as Core's are
//   jobsListAnswer(args, jobs, lanes)
//                           `jobs.list`'s answer, as the real core gives it, over the live `jobs`
//   answerThumbs(views)     answers the open `app/thumbs.request` calls, as the real core does
//   assetsQueryAnswer(args, assets)
//                           `assets.query`'s answer, paged as the real core pages it, over `assets`
// As Core does, a tool call's pending confirmation keeps the request open (unless the caller
// cancels it), and an answer to it on the `confirmations` topic resends the call once with its
// retry token (recorded in `resends`, answered again with respond(id, ...)) or settles it with
// confirm.denied or confirm.expired. Outcomes are signalled at once (Core's come later, from the
// event loop): a test responds only after the call has returned.
import QtQuick
import Lilith.Core

QtObject {
    id: fake

    // Core's properties.
    property string connection: "ready"
    property string coreProtocol: "1.2"
    // Core computes it from the hello's protocol; a test sets it (the event log's note reads it).
    property bool coreTakesAllTopics: true
    property var workspace: null
    property var unavailable: null
    property string project: ""
    property string channelScheme: "lil-test-fake"
    // The test double's own mark (ShellWindow, NoteStates.notesLive): the shell reads and writes
    // notes only once the test has given its NotesBridge a folder, never this PC's.
    readonly property bool needsNotesDir: true
    property var startTimes: ({})
    readonly property string buildId: "0.0.0+fake"
    property string coreBuildId: "0.0.0+fakecore"
    // The `instance_id` of the core's hello: another one is a restarted core.
    property string coreInstance: "c_0000000000000001"
    // ARCH-027: the connection's core didn't prove it holds its pipe; empty when it did.
    property string proofWarning: ""
    // The build stamp (QA-097), unstamped by default; a test sets what it needs.
    property string sourceCommit: ""
    property bool sourceDirty: false
    property string planBranch: ""
    property bool sourceStamped: false

    // What the code under test asked.
    property var calls: []        // {id, kind: "call" | "appCall" | "sheetShown" | "addState" | "setWorkspace", name, args}
    property var cancelled: []    // request ids
    property var subscribed: []   // the topics followed, in the order they were first followed
    property var resends: []      // {id, retryToken}
    property int retries: 0       // retryNow() calls

    signal callFinished(string id, string resultJson)
    signal callFailed(string id, string errorJson)
    signal callPendingConfirmation(string id, string pendingJson)
    signal coreEvent(string topic, string kind, real seq, string dataJson)
    // Core's word that a topic's subscribe was answered: a test sends it when it wants
    // (core.topicSubscribed("*")).
    signal topicSubscribed(string topic)

    property int _next: 1
    property var _open: ({})      // id -> {kind, confirmation, retryToken}
    property var _seqs: ({})
    property var _counts: ({})    // topic -> subscribers, counted as Core counts them

    function _request(kind, name, argsJson) {
        const id = "rq_fake_" + _next++
        calls = calls.concat([{id: id, kind: kind, name: name, args: argsJson ? JSON.parse(argsJson) : {}}])
        _open[id] = {kind: kind}
        return id
    }

    function call(tool, argsJson) { return _request("call", tool, argsJson) }
    function appCall(method, paramsJson) { return _request("appCall", method, paramsJson) }
    function sheetShown(destination) {
        return _request("sheetShown", "backup/sheet_shown", JSON.stringify({destination: destination}))
    }
    function addState(destination) {
        return _request("addState", "backup/add_state", JSON.stringify({destination: destination}))
    }
    function setWorkspace(id) { return _request("setWorkspace", id, "") }
    function useDefaultWorkspace() { return _request("useDefaultWorkspace", "", "") }

    function cancel(id) {
        if (!(id in _open))
            return false
        delete _open[id]
        cancelled = cancelled.concat([id])
        return true
    }

    // Counted per topic, as Core does: the first subscriber follows it, the last one's
    // unsubscribe ends it, and an unsubscribe of a topic not followed does nothing.
    function subscribe(topic) {
        const n = (_counts[topic] || 0) + 1
        _counts[topic] = n
        if (n === 1)
            subscribed = subscribed.concat([topic])
    }
    function unsubscribe(topic) {
        const n = _counts[topic] || 0
        if (n === 0)
            return
        if (n === 1) {
            delete _counts[topic]
            subscribed = subscribed.filter(t => t !== topic)
        } else {
            _counts[topic] = n - 1
        }
    }
    function subscriberCount(topic) { return _counts[topic] || 0 }
    function retryNow() { retries++ }
    function noteProject(slug) { project = slug }
    function lastSeq(topic) { return topic in _seqs ? _seqs[topic] : -1 }
    // The real one (lil_parse::shown_text), so a test sees what the user would.
    function shownText(text, maxChars) { return Core.shownText(text, maxChars) }
    // The page the suite ships for `code`, as the real Core reads it.
    function explanationPage(code) { return Core.explanationPage(code) }

    // A session state as Core applies one: every field stored before any signal, `connection`
    // signalling last. A QML property signals as it is set, so here the fields it depends on are
    // set first. `state` is {connection, coreProtocol?, coreTakesAllTopics?, coreInstance?,
    // workspace?, unavailable?}; `workspace` and `coreInstance` left
    // out stay as they are, as for every state but `ready`.
    // The gap: the real Core (crates/lil-qt/src/qt/core_object.rs, `apply`) stores every field,
    // `connection` included, before any signal, so a handler of another field's signal there sees
    // the new `connection`. Here each assignment signals at once, so a handler that fires before
    // `connection` is assigned (`onWorkspaceChanged`, say) sees the old value.
    function applyState(state) {
        if (state.coreProtocol !== undefined)
            coreProtocol = state.coreProtocol
        if (state.coreTakesAllTopics !== undefined)
            coreTakesAllTopics = state.coreTakesAllTopics
        if (state.coreInstance !== undefined)
            coreInstance = state.coreInstance
        unavailable = state.unavailable || null
        if (state.workspace !== undefined)
            workspace = state.workspace
        connection = state.connection
    }

    // The test's side.

    // `jobs.list`'s wire outcome for `args` over the live `jobs`, as the real core answers it
    // (`Jobs::list`, `Active::queued`, Appendix G "Queue position"): `{order: "queue"}` lists the
    // jobs the core holds queued, by lane, then by `queue_position`, those a restart holds after
    // the others; a job it has dispatched (`submitting`, `queued_in_engine`) keeps status `queued`
    // but isn't among them and has no `queue_position`. `{status}` lists that status, newest
    // first, the dispatched jobs with the others. Pages of `args.limit`, with a cursor of its own.
    function jobsListAnswer(args, jobs, lanes) {
        const dispatched = j => j.status === "queued"
                                && (j.substatus === "submitting" || j.substatus === "queued_in_engine")
        const placeless = j => j.queue_position === undefined || j.queue_position === null
        const laneRank = j => j.lane === "gpu-heavy" ? 0 : j.lane === "cpu" ? 1 : 2
        // `since`: `updated` is in whole seconds, and a time with a fraction counts from the second
        // before it (Jobs::list).
        const sinceMs = args.since ? Date.parse(args.since) : NaN
        const sinceS = Math.floor(sinceMs / 1000) - (sinceMs % 1000 !== 0 ? 1 : 0)
        const later = j => isNaN(sinceMs) || Math.floor(Date.parse(j.updated) / 1000) > sinceS
        const sorted = jobs.filter(later).map(j => dispatched(j) ? Object.assign({}, j, {queue_position: undefined}) : j)
        let listed
        if (args.order === "queue") {
            listed = sorted.filter(j => j.status === "queued" && !dispatched(j)).sort((a, b) =>
                laneRank(a) - laneRank(b) || Number(placeless(a)) - Number(placeless(b))
                || (a.queue_position || 0) - (b.queue_position || 0))
        } else {
            // `status` (a name, a list, or "finished"; the substatuses `interrupted` and
            // `interrupted_unknown` match too), `origin` (a surface or a list) and `kind`, all
            // together, as JobFilter reads them.
            const finished = ["succeeded", "failed", "cancelled", "interrupted", "interrupted_unknown"]
            const names = [].concat(args.status === undefined ? [] : args.status)
                            .reduce((all, n) => all.concat(n === "finished" ? finished : [n]), [])
            const origins = [].concat(args.origin === undefined ? [] : args.origin)
            listed = sorted.filter(j => (args.status === undefined || names.indexOf(j.status) >= 0
                                         || (!!j.substatus && names.indexOf(j.substatus) >= 0))
                                        && (args.origin === undefined || origins.indexOf((j.origin || {}).surface) >= 0)
                                        && (args.kind === undefined || j.kind === args.kind))
                           .sort((a, b) => String(b.created).localeCompare(String(a.created)))
        }
        const at = args.cursor ? Number(args.cursor.slice(1)) : 0
        const size = args.limit || 100
        const more = at + size < listed.length
        return {status: "ok", artifacts: [], summary_text: "",
                structured: {jobs: listed.slice(at, at + size), next_cursor: more ? "c" + (at + size) : null,
                             lanes: lanes || []}}
    }

    // `assets.query`'s wire outcome for `args` over `assets` (pipeline/detail.rs AssetSummary, in the
    // order the core sorts them), as the real core answers it (asset_read_tools.rs): `project`
    // filters, and `deprecated` is `show` unless it is `hide` or `only`; `collection` and the other
    // filters are the test's to apply to `assets`. Pages of `args.limit` (default 200), with a cursor
    // of its own; `total` counts every match; `facets: true` adds `facets` (status and type counted
    // over the matches, the rest empty) and `tags_more`.
    function assetsQueryAnswer(args, assets) {
        const deprecated = args.deprecated || "show"
        const listed = assets.filter(a => (!args.project || a.project === args.project)
                                          && (deprecated === "show" || (deprecated === "only") === (a.status === "deprecated")))
        const at = args.cursor ? Number(args.cursor.slice(1)) : 0
        const size = args.limit || 200
        const more = at + size < listed.length
        const structured = {assets: listed.slice(at, at + size), next_cursor: more ? "c" + (at + size) : null,
                            total: listed.length}
        if (args.facets) {
            // Each value as the assets hold it: a null stays null.
            const counts = key => {
                const n = []
                for (const a of listed) {
                    const v = a[key] === undefined ? null : a[key]
                    const c = n.find(e => e.value === v)
                    if (c)
                        c.count += 1
                    else
                        n.push({value: v, count: 1})
                }
                return n
            }
            structured.facets = {status: counts("status"), type: counts("type"), tags: [], rating: [], label: [], flag: []}
            structured.tags_more = false
        }
        return {status: "ok", artifacts: [], summary_text: "", structured: structured}
    }

    // Answers every open `app/thumbs.request` whose items `views` all names, as the real core
    // does (Appendix H "Thumbnails"): each item is views[path] ({state, sha256?, media_kind?,
    // file?, original?: {w, h}}) at the request's px, round(tier × scale) at most 2048, or
    // large_px; `original` only on a `ready` item above 512 px, as the core. Returns how many
    // requests it answered.
    function answerThumbs(views) {
        let answered = 0
        for (const c of calls) {
            if (c.kind !== "appCall" || c.name !== "app/thumbs.request" || !(c.id in _open))
                continue
            const items = c.args.items || []
            if (!items.every(i => i.path in views))
                continue
            const px = c.args.large_px || Math.min(2048, Math.round(c.args.tier * (c.args.scale || 1)))
            const thumbs = items.map(i => {
                const v = views[i.path]
                const view = {path: i.path, sha256: v.sha256 || null, media_kind: v.media_kind || "image",
                              renderer: v.state === "icon" ? "icon@1" : "image@2", state: v.state, px: px}
                if (v.file)
                    view.file = v.file
                if (v.original && v.state === "ready" && px > 512)
                    view.original = v.original
                return view
            })
            respond(c.id, {status: "ok", thumbs: thumbs})
            answered++
        }
        return answered
    }

    function respond(id, outcome) {
        if (!(id in _open))
            return false
        const request = _open[id]
        const rest = Object.assign({}, outcome)
        delete rest.status
        if (outcome.status === "pending_confirmation") {
            if (request.kind === "call") {
                request.confirmation = outcome.confirmation_id
                request.retryToken = outcome.retry_token
            } else {
                delete _open[id]
            }
            callPendingConfirmation(id, JSON.stringify(rest))
            return true
        }
        delete _open[id]
        if (outcome.status === "ok")
            callFinished(id, JSON.stringify(rest))
        else
            callFailed(id, JSON.stringify(outcome.error))
        return true
    }

    function emit(topic, kind, data) {
        const seq = (topic in _seqs ? _seqs[topic] : 0) + 1
        _seqs[topic] = seq
        coreEvent(topic, kind, seq, JSON.stringify(data === undefined ? null : data))
        if (topic === "confirmations" && kind === "event")
            _answered(data)
    }

    // emitFromCore(topic, kind, data): as emit, but the data first goes through the bridge's own
    // event step (crates/lil-qt/src/qt/preview_feed.rs), as Core's events do: a preview frame
    // reaches the image provider and the event carries {format, bytes, url}, and a finished
    // job's frame is dropped. The test runner provides BridgeHook (main.cpp).
    function emitFromCore(topic, kind, data) {
        const seq = (topic in _seqs ? _seqs[topic] : 0) + 1
        _seqs[topic] = seq
        coreEvent(topic, kind, seq, BridgeHook.event(topic, kind, JSON.stringify(data === undefined ? null : data)))
    }

    function _answered(data) {
        const confirmation = data.confirmation || {}
        for (const id in _open) {
            const request = _open[id]
            if (request.confirmation !== confirmation.id || request.resent)
                continue
            const state = data.kind === "answered" ? confirmation.state : data.kind
            if (state === "approved") {
                request.resent = true
                resends = resends.concat([{id: id, retryToken: request.retryToken}])
            } else if (state === "denied" || state === "expired" || state === "cancelled") {
                delete _open[id]
                const code = state === "denied" ? "confirm.denied" : "confirm.expired"
                callFailed(id, JSON.stringify({code: code, category: state === "denied" ? "declined" : "cancelled",
                                               message: "The confirmation was " + state + ".",
                                               trace_id: "t_fake", retry: "never"}))
            }
        }
    }
}
