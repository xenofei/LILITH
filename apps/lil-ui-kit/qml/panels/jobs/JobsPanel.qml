// The Jobs panel (APP-114, APP-139, CORE-160, CORE-161; P4a-R40, P4a-R41), in two lists:
//
// - **Running and queued** (`liveView`, over LiveJobsModel): the running jobs first, then the jobs
//   the core has dispatched (`submitting`, `queued_in_engine`), then the queued ones in the order
//   they will run, each lane after the other. Its rows come from the queue's own source (Appendix
//   G "Queue position"): every page of `jobs.list {status: "running"}`, `{order: "queue"}` and
//   `{status: "queued"}`, which alone lists the dispatched jobs, following `next_cursor`. They are
//   read after a load, after a `job.move` and on every `jobs` event of a job that is queued now or
//   that the list shows as queued, or that came, went or changed status, coalesced (150 ms, one
//   read at a time). Between reads the `jobs` events' jobs are applied as they are, those of a
//   frame in one pass with one sort and one set of model changes, so a burst (a batch being
//   cancelled) holds the GUI thread once, not once per event. The pages' JSON goes to Rust as it
//   came: the order, each job's place (the read's, never a summary's `queue_position`), its ETA
//   and its elapsed time are worked out there, and the 1 s clock updates only the rows whose times
//   read differently. Its header holds the lane headers
//   (LaneHeader: the pause and its reasons, the held jobs, waiting for GPU memory, ComfyUI's
//   outside jobs, and QueueControls) and "Cancel all from this app".
// - **Finished** (`historyView`): the jobs that ended, newest first, from one JsonListModel over
//   `jobs.list {status: "finished"}` with the `jobs` topic (JB-04). While the list is shorter than
//   a screenful the panel asks for more pages, at most 20 per load, and its header says what it
//   knows: looking, none yet, or none in the newest jobs it looked through; its footer says when
//   there are older finished jobs than it has loaded, with "Load more". After "Clear inactive",
//   while "Show cleared" is off, a load reads only from the cleared time on (`since`); after a
//   clear made in this session, a read that would walk on or load more is made again from it, and
//   the footer offers nothing more (every older job is cleared). A job of a
//   status this build doesn't know, not finished, is on no Finished page: it is shown with the live
//   ones, by its name, when an event brings it or when it is among the newest 100 jobs of the one
//   read of every status (`jobs.list {limit: 100}`) that each whole load makes (start, snapshot,
//   resync; not a filter change), and stays there until an event ends it or a fresh read no longer
//   finds it (P4a-R40). A live read stopped at its page cap says how many queued jobs it shows.
// - **Filters** (JobFilters, APP-114): one line above the Finished list ("Finished", "Filter",
//   "Clear inactive"); "Filter" opens the filter area. The Finished list's status, kind and who
//   started it go to `jobs.list` as `status`, `kind` and `origin`, and the same test keeps the
//   `jobs` events that don't match out of the list (the model takes every event). The live list
//   isn't filtered: its places and ETAs are the whole queue's. "Clear inactive" (P4c-R22) keeps a
//   time per workspace in the shared `jobs.json` (`ShellState.setClearedBefore`, through
//   `stateDir`) and hides the finished jobs that ended before it (to the whole second, as the
//   core's `finished`); no record is deleted and no core call is made. "Show cleared" shows them
//   again for as long as the panel is open. The loads after it (start, a workspace's, "Show
//   cleared" turned off, a filter change) send `since`.
// - **Batches** (APP-114): each list's rows of one `batch_id` that stand together go under one
//   BatchHeader (a section) with their count, and in the live list the batch's cancel (the rows
//   under it have none of their own).
// - **Energy** (HW-03c, APP-131): each Finished row in view shows its job's energy from
//   `telemetry.jobs {job_ids}`, not only the Hardware panel's newest five. One call once what is in
//   view has settled (100 ms without a change), or once a second has passed while it keeps
//   changing (a slow scroll), for the rows in view not asked for yet: each job is asked once.
//
// Each row is a JobRow. The lanes come from the read and from the `{kind: "queue", state}` events
// on `jobs`, applied as full states, at most one header update per frame; a read's lanes don't undo
// a state of that lane that came after the read began. Outside jobs come from `engines.status` and
// the `engines` topic, and go to the live rows, whose ETAs count each as a job with no estimate
// ahead of the GPU lane's queue (owner decision 2026-11-01). `ready` reads `engines.status` and
// `caps.get` again when their last read failed or never landed: one made while the core was
// starting fails at once, and a first connection brings no mark. `caps.get` is read at load and
// again, at most once a second, on `caps` and `usage` events and when a job ends, for the retry's
// cost chip. A fresh live read that fails is retried as a fresh one (`_freshDue`). Writes wait until
// both lists have loaded, and refusals show in the banner; Pause, Resume and Retry also wait for
// their own call, so a double-click can't undo itself. A snapshot or a `resync_required` of `jobs`
// reads everything again. `ready` reloads no model, but a read of the live rows follows it, since a
// same-core reconnect gets no mark: `lanesCurrent` is false from a loss or a mark until a read made
// after it has landed, and Pause and Resume wait for it, because a core restart ends a pause and
// the old state must not decide which of them a press sends.
//
// Everything from outside (messages, hints, fix labels, kinds, origins, classes, lanes, statuses,
// substatuses, phases, reasons) is shown through Core.shownText (P4a-R8), and every Text is plain,
// so markup shows as written and an <img> in it loads nothing (AI-222).
//
// showJob(id, focus) selects a job's row. A link can ask for it before the first read has returned
// (P4a-R21), so the panel remembers the job (`wantedJob`) and tries again after each event and read that loads
// rows, paging back through the history while it looks, until it lands, a new request replaces it,
// or the reads have finished without the row: then the banner says the job isn't in the list, and
// the job's event may still land it for a short while (`wantedKeptMs`), unless the person dismisses
// the words, moves a list or selects a row, or the workspace changes. The keyboard focus moves to
// the row only when asked, and not if it has moved on while the panel looked.
//
// Ctrl+Shift+P is the top bar's (Task 20): the panel's Pause calls the same `app/queue.*`.
//
// For later panels: a delegate's `required property int index` can lag behind a
// SortFilterProxyModel re-sort (Qt 6.12), so places are read from the view (`ListView.indexAt`).
import QtQuick
import QtQml.Models
import Lilith.Core
import Lilith.UiKit
import "PausedText.js" as PausedText

Rectangle {
    id: root

    required property var core
    required property string title
    // The app whose own jobs "Cancel all from this app" cancels (its jobs' `origin.id`).
    property string app: "image"
    // The shared panels' state folder (Panels.js wantsStateDir, sharedState): where "Clear
    // inactive" keeps its time for every app; empty, it holds only while the panel is open.
    property string stateDir

    // The Finished list's filters: a finished status, a kind and an origin surface ("" is any).
    property string statusFilter: ""
    property string kindFilter: ""
    property string originFilter: ""
    // The kinds the filter offers: the ones this build names, then any the lists have shown.
    property var kinds: ["comfy.prompt", "comfy.inventory", "comfy.install_node", "image.generate", "image.finish", "assistant_task"]
    // "Clear inactive": the workspace's time (RFC 3339, empty when none), and "Show cleared".
    property string clearedBefore: ""
    // To the whole second: the core's `finished` is in whole seconds (a time kept with milliseconds
    // by an older build counts from its second).
    readonly property real _clearedMs: clearedBefore === "" ? NaN : Math.floor(Date.parse(clearedBefore) / 1000) * 1000
    property bool showCleared: false
    // The Finished read's `since` (empty: none): `sinceOf(clearedBefore)` while "Show cleared" is
    // off. Never set by "Clear inactive" itself (P4c-R22: no core call, no reload): a read that
    // happens anyway takes the current cleared time, set in the same turn as what makes it (a load,
    // "Show cleared", a filter change), so the model's one reload per turn carries it.
    property string _historySince: ""
    // The `since` the Finished list was read with is not the cleared time's (a clear made in this
    // session, before any read that took it): every page it would load more of is cleared, so the
    // walk and "Load more" read it again with `since` instead (refreshSince).
    readonly property bool _sinceStale: clearedBefore !== "" && !showCleared
                                        && _historySince !== sinceOf(clearedBefore)
    // `jobs.list`'s arguments for the Finished list.
    readonly property string historyArgs: {
        const args = {status: statusFilter === "" ? "finished" : statusFilter}
        if (_historySince !== "")
            args.since = _historySince
        if (kindFilter !== "")
            args.kind = kindFilter
        if (originFilter !== "")
            args.origin = originFilter
        return JSON.stringify(args)
    }
    // There are older finished jobs than the list has loaded (its model can fetch more).
    property bool moreFinished: false
    // batch id -> how many of the Finished list's rows it holds.
    property var finishedBatches: ({})
    property var _finishedCounts: ({})
    // job id -> its `telemetry.jobs` row, or null when it has none; the jobs asked for (true);
    // and the calls made.
    property var energy: ({})
    property var _energyAsked: ({})
    property int energyCalls: 0

    property alias model: jobsModel
    property alias live: live
    property alias liveView: liveList
    property alias historyView: historyList
    property alias banner: banner
    property alias filters: filterBar
    // The live list's "Nothing is running or queued." line (made in its header).
    property Item emptyText: null
    // The live list's "Showing the first N queued jobs" line (made in its header).
    property Item cappedNote: null
    // The live list's line while its last read failed (made in its header).
    property Item staleNote: null

    // lane -> QueueState.
    property var lanes: ({})
    // ComfyUI's prompts that the suite didn't submit: {running, queued}.
    property var outsideJobs: ({running: 0, queued: 0})
    // caps.get's view, or null.
    property var caps: null
    // The live rows' lanes, the lanes with a job waiting for GPU memory, and how many of the
    // live jobs this app's panels started (LiveJobsModel.overview).
    property var rowLanes: []
    property var vramLanes: []
    property int mine: 0
    // How many queued jobs the last read listed when it stopped at its page cap, else -1.
    property int capped: -1
    // The history pages asked for to fill the Finished list since its load (at most
    // `historyFillPages`): a first page can hold no finished job at all (a batch).
    property int _historyPages: 0
    readonly property int historyFillPages: 20
    // The lane header updates applied (at most one per frame).
    property int laneUpdates: 0
    // The passes of `jobs` events applied to the live rows (at most one per frame).
    property int jobPasses: 0
    // The Finished list's header while it has no row: still looking, or the jobs it looked through
    // when the page limit stopped it (-1: it saw them all).
    property bool _historySearching: true
    property int _historyCutAt: -1
    // A page asked for to fill the Finished list is out.
    property bool _historyAsked: false
    readonly property string historyHeader: {
        if (historyList.count > 0)
            return "Finished"
        if (_historySearching)
            return "Looking for finished jobs…"
        // A filter on is said first: the clear's words only when no filter is on.
        const filtered = statusFilter !== "" || kindFilter !== "" || originFilter !== ""
        if (!filtered && !isNaN(_clearedMs) && !showCleared)
            return "No finished jobs since you cleared the list."
        if (_historyCutAt >= 0)
            return "No finished job in the newest " + grouped(_historyCutAt) + " jobs."
        if (filtered)
            return "No finished jobs match the filters."
        return "No finished jobs yet."
    }
    // The lanes (lane -> true) with a call of theirs out, and the jobs with a retry out.
    property var busyLanes: ({})
    property var _laneAnswered: ({})
    property var busyRetries: ({})
    // The job showJob was asked for that isn't in the lists yet (empty: none), and whether
    // landing on it may take the keyboard focus.
    property string wantedJob
    property bool _wantedFocus: false
    // The banner is saying a job isn't in the list.
    property bool _saysNotListed: false
    // The wanted job wasn't found in what there is to read: it stays wanted for `wantedKeptMs`, for
    // an event to bring, but nothing is read for it any more, and landing takes no focus.
    property bool _wantedGaveUp: false
    property int wantedKeptMs: 30000
    // The workspace the panel last saw, to tell a switch from a reconnect.
    property string _workspaceId

    // Writes need the core (APP-034): the buttons are marked `requiresCore`, and calls check here.
    readonly property bool writable: jobsModel.loaded && live.loaded && !!core && core.connection === "ready"
    // See the header.
    property bool lanesCurrent: true
    // Connection losses so far: a read that spans one doesn't speak for the new connection.
    property int _losses: 0
    readonly property var knownLanes: ["gpu-heavy", "cpu"]
    readonly property var headerLanes: {
        const out = knownLanes.slice()
        for (const l of rowLanes.concat(Object.keys(lanes))) {
            if (out.indexOf(l) < 0)
                out.push(l)
        }
        return out
    }

    // How much of each kind of outside text is shown (Core.shownText).
    readonly property int nameChars: 60
    readonly property int messageChars: 300
    // An error's `detail` (a tool's own text), which the core caps at 1000 characters.
    readonly property int detailChars: 1001

    property var _pendingLanes: ({})
    // The `jobs` events' jobs waiting for this frame's pass.
    property var _pendingJobs: []
    // The lanes with a state newer than the read that is out.
    property var _newerLanes: ({})
    property bool _liveReading: false
    // The last read failed: the rows may be old, and it is asked again.
    property bool _liveReadFailed: false
    property bool _liveAgain: false
    // The read asked for again must carry nothing over (a snapshot or a resync came).
    property bool _liveFreshAgain: false
    // A fresh read failed: the next one, the retry's included, is fresh too, until one lands (a job
    // of a status this build doesn't know must not outlive a core restart).
    property bool _freshDue: false
    property bool _capsReading: false
    // A caps read was asked for while one was out.
    property bool _capsDue: false
    // The last engines.status and caps.get landed. A read made while the core was starting fails at
    // once and a first connection brings no mark, so `ready` reads again what hasn't landed.
    property bool _enginesRead: false
    property bool _capsRead: false
    // Request id -> {ok, fail}: the calls whose answer goes to Rust as it came.
    property var _raw: ({})

    color: Theme.surface

    Accessible.role: Accessible.Pane
    Accessible.name: title

    // --- Words for what the core names (an unknown name shows as it is, P4a-R40). ---

    // Outside text as shown (Core.shownText, P4a-R8): at most `maxChars`, a name's length by default.
    function shown(text, maxChars) {
        return core && text !== undefined && text !== null ? core.shownText(String(text), maxChars || nameChars) : ""
    }

    // `name`'s word in `known`, or the name itself as shown. `name` comes from outside.
    function word(known, name) {
        return Object.prototype.hasOwnProperty.call(known, name) ? known[name] : shown(name)
    }

    // A count with its thousands marked.
    function grouped(n) {
        return String(n).replace(/\B(?=(\d{3})+(?!\d))/g, ",")
    }

    function kindLabel(kind) {
        return kind ? JobText.kindWord(kind) || shown(kind) : "Job"
    }

    function originLabel(origin) {
        if (!origin || !origin.surface)
            return ""
        switch (origin.surface) {
        case "panel": return origin.id ? "from the " + shown(origin.id) + " app" : "from a panel"
        case "mcp": return "from Claude Code"
        case "agent_session": return "from the assistant"
        case "cli": return "from the command line"
        case "core": return "from LILITH"
        default: return "from " + shown(origin.surface)
        }
    }

    // The class, when it isn't your own generations' (`user`).
    function classLabel(priority) {
        const known = {user: "", interactive: "interactive", agent: "agent batch", live: "live"}
        return priority ? word(known, priority) : ""
    }

    // A held job's reason.
    function reasonLabel(reason) {
        const known = {manual: "Paused by you", fullscreen: "Paused while fullscreen",
                       restart: "Held after a restart"}
        return word(known, reason)
    }

    // A lane's pause: "Paused by you", "Paused while fullscreen", "Paused by you and while
    // fullscreen", an unknown reason by its name.
    function pausedLabel(reasons) {
        return PausedText.label(reasons, core)
    }

    function laneLabel(lane) {
        return PausedText.laneLabel(lane, core)
    }

    // A phase key's words (lil-protocol's map, shared with lil), or the phase as it is.
    function phaseLabel(phase) {
        return JobText.phaseWord(phase) || shown(phase)
    }

    // A running job's substatus: nothing for `executing`, else its words or its name.
    function runningLabel(substatus) {
        return PausedText.runningWords(substatus, core)
    }

    // --- Rows. ---

    // The row of `jobId` that a view has made, or null.
    function rowFor(jobId) {
        for (const view of [liveList, historyList]) {
            const kids = view.contentItem.children
            for (let i = 0; i < kids.length; ++i) {
                if (kids[i].jobId === jobId)
                    return kids[i]
            }
        }
        return null
    }

    // The header of `lane`.
    function laneHeader(lane) {
        const kids = liveList.headerItem ? liveList.headerItem.children : []
        for (let i = 0; i < kids.length; ++i) {
            if (kids[i].lane === lane)
                return kids[i]
        }
        return null
    }

    // Selects the job's row (a fix's "Show the job", show_job; a `task` link, P4a-R21), and moves
    // the keyboard focus to it unless `focus` is false. A job that isn't listed yet is looked for
    // (`wantedJob`): the answer is whether it has landed now.
    function showJob(jobId, focus) {
        wantedJob = jobId
        _wantedFocus = focus !== false
        _wantedGaveUp = false
        if (_saysNotListed) {
            _saysNotListed = false
            banner.close()
        }
        if (landOnJob(jobId, _wantedFocus)) {
            wantedJob = ""
            return true
        }
        _historyPages = 0
        fillHistory()
        return false
    }

    function landOnJob(jobId, takeFocus) {
        let view = liveList
        let at = live.rowOf(jobId)
        if (at < 0) {
            view = historyList
            const made = rowFor(jobId)
            if (made && made.ListView.view === historyList)
                at = historyList.indexAt(made.x + 1, made.y + 1)
            const role = 0x0100 + jobsModel.roleNames.indexOf("job_id")
            for (let i = 0; i < history.rowCount() && at < 0; ++i) {
                if (history.data(history.index(i, 0), role) === jobId)
                    at = i
            }
        }
        if (at < 0)
            return false
        const other = view === liveList ? historyList : liveList
        other.currentIndex = -1
        view.currentIndex = at
        view.positionViewAtIndex(at, ListView.Contain)
        if (takeFocus)
            view.forceActiveFocus(Qt.OtherFocusReason)
        return true
    }

    // You chose a row: a job still being looked for must not take the selection from you.
    function personSelected() {
        wantedJob = ""
        clearNotListed()
    }

    function clearNotListed() {
        if (_saysNotListed) {
            _saysNotListed = false
            banner.close()
        }
    }

    // You moved a list: a job kept after giving up must not move it back. The words stay: still true.
    function personMoved() {
        if (_wantedGaveUp)
            wantedJob = ""
    }

    function workspaceId() {
        return core && core.workspace ? String(core.workspace.id) : ""
    }

    // Lands on the wanted job if a read or an event has brought its row. The focus goes along only if it is
    // still in this panel, or nowhere: the person may have gone on while the panel looked.
    function tryWantedJob() {
        if (wantedJob === "")
            return
        let focused = root.Window.activeFocusItem
        while (focused && focused !== root)
            focused = focused.parent
        const focusStayed = !root.Window.activeFocusItem || focused === root
        if (landOnJob(wantedJob, _wantedFocus && focusStayed)) {
            wantedJob = ""
            clearNotListed()
        }
    }

    // The reads have finished without the wanted job. It stays wanted: its event may be on the way.
    function wantedJobNotListed() {
        const id = shown(wantedJob)
        _wantedGaveUp = true
        _wantedFocus = false
        _saysNotListed = true
        banner.kind = "warning"
        // What hides jobs from the list is said; nothing is changed for the link.
        const hidden = (!isNaN(_clearedMs) && !showCleared)
                       || statusFilter !== "" || kindFilter !== "" || originFilter !== ""
        if (hidden)
            banner.show("Job " + id + " isn't in the list. It may be cleared or hidden by a filter.")
        else
            banner.show("Job " + id + (_historyCutAt >= 0 ? " isn't in the newest " + grouped(_historyCutAt) + " jobs."
                                                          : " isn't in the list."))
    }

    // --- Filters, "Clear inactive", batches and energy. ---

    // Whether the Finished list shows a job: it ended, it matches the filters (the pages already
    // do; an event needn't), and it didn't end before "Clear inactive" unless cleared ones show.
    // `row` is what `_rowOf` keeps of it; while that isn't known, it waits out of the list if a
    // filter or the cleared time needs it.
    function finishedShown(status, kind, row) {
        if (status !== "succeeded" && status !== "failed" && status !== "cancelled")
            return false
        if (statusFilter !== "" && status !== statusFilter)
            return false
        if (kindFilter !== "" && kind !== kindFilter)
            return false
        if (!row)
            return originFilter === "" && (showCleared || isNaN(_clearedMs))
        if (originFilter !== "" && row.surface !== originFilter)
            return false
        return showCleared || !isCleared(row.finished)
    }

    // Each history row's origin surface ("" for none) and finish time (undefined for none) by job
    // id. FunctionFilter hands a filter only the roles that convert to its parameters' types: a map
    // (`origin`) or a role a row lacks (`finished`) doesn't, so these are kept here as rows come and
    // change; the filter is run again once they are in, since the proxy may judge a row before this
    // hears of it.
    property var _rowOf: ({})

    // `before` is what the proxy last judged the rows with (`_rowOf` itself unless a load has just
    // started a new one): the list is filtered again only when a row's verdict changes with what is
    // noted now, not on every event.
    function noteRows(first, last, before) {
        const prev = before || _rowOf
        const role = name => 0x0100 + jobsModel.roleNames.indexOf(name)
        const idRole = role("job_id"), originRole = role("origin"), finishedRole = role("finished")
        const updatedRole = role("updated"), statusRole = role("status"), kindRole = role("kind")
        let changed = false
        for (let i = first; i <= last; ++i) {
            const at = jobsModel.index(i, 0)
            const id = String(jobsModel.data(at, idRole))
            const origin = jobsModel.data(at, originRole)
            const finished = jobsModel.data(at, finishedRole)
            const updated = jobsModel.data(at, updatedRole)
            const entry = {
                surface: origin && typeof origin.surface === "string" ? origin.surface : "",
                finished: typeof finished === "string" ? finished : undefined,
                updated: typeof updated === "string" ? updated : undefined
            }
            if (!changed) {
                const status = String(jobsModel.data(at, statusRole))
                const kind = String(jobsModel.data(at, kindRole))
                changed = finishedShown(status, kind, prev[id]) !== finishedShown(status, kind, entry)
            }
            _rowOf[id] = entry
        }
        if (changed)
            Qt.callLater(refilter)
    }

    // The job ended before "Clear inactive".
    function isCleared(finished) {
        return !isNaN(_clearedMs) && !!finished && Date.parse(finished) < _clearedMs
    }

    // The kind's words in the filter: this build's, else the kind as shown.
    function kindChoice(kind) {
        return JobText.kindWord(kind) || shown(kind)
    }

    // A kind the lists show that the filter doesn't offer yet joins it.
    function noteKind(kind) {
        if (typeof kind === "string" && kind !== "" && kinds.indexOf(kind) < 0)
            kinds = kinds.concat([kind])
    }

    // "Clear inactive" (P4c-R22): from now, the finished jobs that ended before this moment are
    // hidden, in this workspace, and kept so in `jobs.json`. Nothing is deleted, nothing is called.
    function clearInactive() {
        const at = new Date(Math.floor(Date.now() / 1000) * 1000).toISOString().replace(/\.\d+Z$/, "Z")
        clearedBefore = at
        showCleared = false
        // Every job older than the list's is cleared too: no "Load more".
        updateMoreFinished()
        const ws = workspaceId()
        // With no workspace open the clear applies until one opens, and isn't kept.
        const why = ws === "" ? "no workspace"
                  : stateDir === "" ? "" : ShellState.setClearedBefore(stateDir, ws, at)
        if (why !== "") {
            _saysNotListed = false
            banner.kind = "warning"
            banner.show(ws === "" ? "No workspace is open, so this clear isn't kept."
                                  : "The cleared jobs will show again next time: " + shown(why, messageChars))
        }
    }

    // The workspace's "Clear inactive" time, from `jobs.json`; the Finished read takes it as `since`.
    function loadCleared() {
        const ws = workspaceId()
        clearedBefore = stateDir !== "" && ws !== "" ? ShellState.clearedBefore(stateDir, ws) : ""
        setShowCleared(false)
    }

    // "Show cleared" on reads the Finished list whole; off, from the cleared time on.
    function setShowCleared(on) {
        showCleared = on
        refreshSince()
    }

    // The Finished read's `since` from the current cleared time and "Show cleared".
    function refreshSince() {
        _historySince = !showCleared && clearedBefore !== "" ? sinceOf(clearedBefore) : ""
        updateMoreFinished()
    }

    // The core's `since` is strict (`updated` later than it, in whole seconds) and a finished job's
    // `updated` is at or after its `finished`: one second before the cleared second keeps every job
    // that ended in it or later; the panel's own filter judges the rest.
    function sinceOf(utc) {
        const ms = Date.parse(utc)
        return isNaN(ms) ? "" : new Date(Math.floor(ms / 1000) * 1000 - 1000).toISOString().replace(/\.\d+Z$/, "Z")
    }

    // The batch's live jobs, as the live rows made for it count them (LiveJobsModel's `batch_size`).
    // The batch of a list's row `index` ("" for none): the live list's or the Finished one's.
    function batchAt(inLive, index) {
        if (index < 0)
            return ""
        if (inLive) {
            const j = live.get(index)
            return j && typeof j.batch_id === "string" ? j.batch_id : ""
        }
        const role = 0x0100 + jobsModel.roleNames.indexOf("batch_id")
        return String(history.data(history.index(index, 0), role) || "")
    }

    function liveBatchSize(batchId) {
        const kids = liveList.contentItem.children
        for (let i = 0; i < kids.length; ++i) {
            if (kids[i].batchId === batchId)
                return kids[i].batchSize
        }
        return 0
    }

    // The Finished list's rows of each batch, kept as rows come and go, published once a turn.
    function countFinished(first, last, by) {
        const role = 0x0100 + jobsModel.roleNames.indexOf("batch_id")
        for (let i = first; i <= last; ++i) {
            const b = String(history.data(history.index(i, 0), role) || "")
            const n = (_finishedCounts[b] || 0) + by
            if (n > 0)
                _finishedCounts[b] = n
            else
                delete _finishedCounts[b]
        }
        Qt.callLater(publishBatches)
    }

    function recountFinished() {
        _finishedCounts = {}
        countFinished(0, history.rowCount() - 1, 1)
    }

    function publishBatches() {
        finishedBatches = Object.assign({}, _finishedCounts)
    }

    // The Finished rows in view whose energy hasn't been asked for, in one `telemetry.jobs` call.
    function askEnergy() {
        if (!core || core.connection !== "ready")
            return
        const top = historyList.contentY
        const bottom = top + historyList.height
        const kids = historyList.contentItem.children
        const ids = []
        for (let i = 0; i < kids.length; ++i) {
            const k = kids[i]
            if (!k.jobId || !k.ended || !k.visible || _energyAsked[k.jobId])
                continue
            if (k.y + k.height <= top || k.y >= bottom)
                continue
            ids.push(k.jobId)
        }
        if (ids.length === 0)
            return
        for (const id of ids)
            _energyAsked[id] = true
        energyCalls++
        CoreCall.call(core, "telemetry.jobs", {job_ids: ids}, {owner: root,
            ok: r => root.energyCame(ids, ((r.structured || {}).jobs) || []),
            // Asked again when what is in view next changes.
            error: () => { for (const id of ids) delete root._energyAsked[id] }})
    }

    // A job asked for and not listed has no energy kept: null.
    function energyCame(ids, rows) {
        const next = Object.assign({}, energy)
        for (const id of ids)
            next[id] = null
        for (const row of rows) {
            if (row && typeof row.job_id === "string" && ids.indexOf(row.job_id) >= 0)
                next[row.job_id] = row
        }
        energy = next
    }

    // A debounce: the call waits until what is in view has settled (100 ms without a change), or,
    // while it keeps changing (a slow scroll), until a second has passed since the first change not
    // asked for yet.
    function viewChanged() {
        energyFrame.restart()
        if (!energyMaxWait.running)
            energyMaxWait.start()
    }

    function flushEnergy() {
        energyFrame.stop()
        energyMaxWait.stop()
        askEnergy()
    }

    function loadMoreFinished() {
        const top = jobsModel.index(-1, 0)
        if (!jobsModel.loaded || _historyAsked || !jobsModel.canFetchMore(top))
            return
        if (_sinceStale) {
            refreshSince()
            return
        }
        _historyAsked = true
        jobsModel.fetchMore(top)
    }

    function updateMoreFinished() {
        moreFinished = jobsModel.loaded && jobsModel.canFetchMore(jobsModel.index(-1, 0)) && !_sinceStale
    }

    // --- Calls. ---

    function failed(what, error) {
        _saysNotListed = false
        banner.kind = "danger"
        banner.show(what + ": " + (error && error.message ? shown(error.message, messageChars)
                                                          : "the core didn't answer."))
    }

    function callTool(tool, args, what, onOk) {
        if (!writable)
            return
        CoreCall.call(core, tool, args, {owner: root, ok: r => { if (onOk) onOk(r) },
                                         error: e => root.failed(what, e)})
    }

    function moveJob(jobId, to) {
        callTool("job.move", {job_id: jobId, to: to}, to === "next" ? "Couldn't run it next" : "Couldn't run it last",
                 () => root.requestLiveRead())
    }

    function cancelJob(jobId) {
        callTool("job.cancel", {job_id: jobId}, "Couldn't cancel the job")
    }

    function cancelBatch(batchId) {
        callTool("job.cancel", {batch_id: batchId}, "Couldn't cancel the batch")
    }

    function cancelAllMine() {
        callTool("job.cancel", {all_mine: true}, "Couldn't cancel this app's jobs", r => {
            const jobs = (r.structured || {}).jobs || []
            const jobsWord = jobs.length === 1 ? "1 job." : jobs.length + " jobs."
            root._saysNotListed = false
            banner.kind = "ok"
            // A running job only begins to cancel: its row says "Cancelling" until it stops.
            banner.show((jobs.every(j => j.status === "cancelled") ? "Cancelled " : "Cancelling or cancelled ")
                        + jobsWord)
        })
    }

    function retryJob(jobId) {
        if (!writable || busyRetries[jobId])
            return
        const done = () => {
            const busy = Object.assign({}, root.busyRetries)
            delete busy[jobId]
            root.busyRetries = busy
        }
        const busy = Object.assign({}, busyRetries)
        busy[jobId] = true
        busyRetries = busy
        CoreCall.call(core, "job.retry", {job_id: jobId}, {owner: root, ok: done,
                                                           error: e => {
                                                               done()
                                                               root.failed("Couldn't retry the job", e)
                                                           }})
    }

    // One call at a time for a lane, and none for a double-click's length after an answer: the
    // core answers at once, so without that a double-click of Pause pauses and then resumes,
    // withdrawing the prompts on the way. The control stays enabled, so it keeps the focus.
    function queueCall(method, params, what) {
        if (!writable || !lanesCurrent || busyLanes[params.lane])
            return
        const answered = _laneAnswered[params.lane]
        if (answered !== undefined && Date.now() >= answered && Date.now() - answered < Qt.styleHints.mouseDoubleClickInterval)
            return
        const done = () => {
            const busy = Object.assign({}, root.busyLanes)
            delete busy[params.lane]
            root.busyLanes = busy
            root._laneAnswered[params.lane] = Date.now()
        }
        const busy = Object.assign({}, busyLanes)
        busy[params.lane] = true
        busyLanes = busy
        CoreCall.appCall(core, method, params, {owner: root,
                                                ok: state => {
                                                    done()
                                                    root.laneStateCame(state)
                                                    root.applyLanes([state])
                                                },
                                                pending: done,
                                                error: e => {
                                                    done()
                                                    delete root._laneAnswered[params.lane]
                                                    root.failed(what, e)
                                                }})
    }

    function pause(lane) {
        queueCall("app/queue.pause", {lane: lane}, "Couldn't pause " + laneLabel(lane))
    }

    function resume(lane) {
        queueCall("app/queue.resume", {lane: lane}, "Couldn't resume " + laneLabel(lane))
    }

    function resumeHeld(lane) {
        queueCall("app/queue.resume", {lane: lane, held_only: true}, "Couldn't resume the held jobs")
    }

    // Full lane states, applied as they are.
    function applyLanes(states) {
        const next = Object.assign({}, lanes)
        for (const s of states || []) {
            if (s && s.lane)
                next[s.lane] = s
        }
        lanes = next
        laneUpdates++
    }

    // A state of a lane that the read now out may be older than.
    function laneStateCame(state) {
        if (_liveReading && state && state.lane)
            _newerLanes[state.lane] = true
    }

    // A `{kind: "queue", state}` event: at most one header update per frame.
    function queueEvent(state) {
        if (!state || !state.lane)
            return
        laneStateCame(state)
        const pending = Object.assign({}, _pendingLanes)
        pending[state.lane] = state
        _pendingLanes = pending
        if (!laneFrame.running)
            laneFrame.start()
    }

    // A call whose result JSON goes on as it came (`ok(json)`), or its error (`fail(error)`).
    function rawCall(tool, args, ok, fail) {
        const id = core.call(tool, JSON.stringify(args))
        _raw[id] = {ok: ok, fail: fail}
    }

    function requestLiveRead() {
        if (!liveCoalesce.running)
            liveCoalesce.start()
    }

    // One read of the live rows: every page of the running jobs, of the queue and of the queued
    // jobs, then one commit. A `fresh` read (after a snapshot or a resync) carries nothing over.
    // The events waiting for this frame's pass go first: they are older than the read.
    function readLive(fresh) {
        if (!core)
            return
        if (_liveReading) {
            _liveAgain = true
            _liveFreshAgain = _liveFreshAgain || !!fresh
            return
        }
        applyPendingJobs()
        const losses = _losses
        const asFresh = !!fresh || _freshDue
        _freshDue = false
        _liveReading = true
        _newerLanes = {}
        live.beginRead(asFresh)
        // A fresh read keeps only what it lists: the jobs of an unknown status the read of every
        // status found go in again.
        if (asFresh)
            seedUnknown(_unknownSeeds)
        let open = 3
        let gone = false
        const done = () => {
            if (gone || --open > 0)
                return
            // A job dispatched between the listings has its event waiting for its frame: without
            // it, the commit would drop the row and the next frame would make a new one.
            root.applyPendingJobs()
            live.commit(Date.now())
            root._liveReading = false
            root._liveReadFailed = false
            root.overviewChanged()
            const newer = root._newerLanes
            root.applyLanes(JSON.parse(live.lanesJson()).filter(s => !newer[s.lane]))
            if (losses === root._losses && !root._liveFreshAgain)
                root.lanesCurrent = true
            if (root.wantedJob !== "")
                root.fillHistory()
            if (root._liveAgain) {
                const again = root._liveFreshAgain
                root._liveAgain = false
                root._liveFreshAgain = false
                if (again)
                    root.readLive(true)
                else
                    root.requestLiveRead()
            }
        }
        const fail = () => {
            if (gone)
                return
            gone = true
            root._liveReading = false
            root._liveReadFailed = true
            // Nothing was carried over, nothing was learned: the retry starts afresh too.
            if (asFresh)
                root._freshDue = true
            // One was asked for meanwhile (`ready`, a mark): it needn't wait out the retry.
            if (root._liveAgain) {
                const again = root._liveFreshAgain
                root._liveAgain = false
                root._liveFreshAgain = false
                root.readLive(again)
                return
            }
            retryLive.start()
        }
        // A listing, each page after the page before.
        const list = (args, add) => {
            const page = cursor => rawCall("jobs.list", Object.assign({limit: 100}, args, cursor ? {cursor: cursor} : {}),
                                           json => {
                if (gone)
                    return
                const next = add(json)
                if (next !== "")
                    page(next)
                else
                    done()
            }, fail)
            page("")
        }
        list({status: "running"}, json => live.addRunningPage(json))
        list({order: "queue"}, json => live.addQueuePage(json))
        list({status: "queued"}, json => live.addQueuedPage(json))
    }

    function overviewChanged() {
        const o = JSON.parse(live.overview(app))
        if (JSON.stringify(o.lanes) !== JSON.stringify(rowLanes))
            rowLanes = o.lanes
        if (JSON.stringify(o.waiting_for_vram) !== JSON.stringify(vramLanes))
            vramLanes = o.waiting_for_vram
        mine = o.mine
        capped = o.capped === null || o.capped === undefined ? -1 : o.capped
    }

    function readEngines() {
        CoreCall.call(core, "engines.status", {}, {owner: root,
            ok: r => {
                root._enginesRead = true
                root.applyEngines((r.structured || {}).engines)
            },
            error: () => { root._enginesRead = false }})
    }

    // ComfyUI's outside jobs go to the live rows too: their ETAs count them (owner decision
    // 2026-11-01).
    function applyEngines(engines) {
        for (const e of engines || []) {
            if (e && e.engine === "comfyui" && e.outside_jobs) {
                outsideJobs = e.outside_jobs
                live.setOutside(e.outside_jobs.running | 0, e.outside_jobs.queued | 0, Date.now())
            }
        }
    }

    // One read at a time: a call made while one is out (`ready`, a mark) is owed, and made when
    // that one settles, as CapGauges does, since the one out may be an old connection's failing.
    function readCaps() {
        if (_capsReading) {
            _capsDue = true
            return
        }
        _capsReading = true
        _capsDue = false
        CoreCall.call(core, "caps.get", {}, {owner: root,
            ok: r => {
                root._capsReading = false
                root._capsRead = true
                root.caps = r.structured || null
                root.capsSettled()
            },
            error: () => {
                root._capsReading = false
                root._capsRead = false
                root.capsSettled()
            }})
    }

    function capsSettled() {
        if (_capsDue)
            readCaps()
    }

    function requestCapsRead() {
        if (!capsThrottle.running)
            capsThrottle.start()
    }

    function onJobsEvent(kind, data) {
        if (kind !== "event") {
            // A snapshot or a resync: the history reloads itself; the panel reads its own state
            // afresh, and the read of every status hands back the unknown-status jobs among the
            // newest 100 that the core still lists (an event brings any other).
            lanesCurrent = false
            readUnknown()
            readLive(true)
            readEngines()
            readCaps()
            return
        }
        if (!data)
            return
        if (data.kind === "queue") {
            queueEvent(data.state)
        } else if (data.kind === "job" && data.job) {
            const j = data.job
            _pendingJobs.push(j)
            if (!jobFrame.running)
                jobFrame.start()
            if (j.status === "succeeded" || j.status === "failed" || j.status === "cancelled")
                requestCapsRead()
        }
    }

    // The events' jobs of this frame, in one pass: one sort and one set of model changes.
    function applyPendingJobs() {
        jobFrame.stop()
        if (_pendingJobs.length === 0)
            return
        const jobs = JSON.stringify(_pendingJobs)
        _pendingJobs = []
        jobPasses++
        const change = live.applyJobs(jobs, Date.now())
        if (change > 0)
            overviewChanged()
        if (change === 2)
            requestLiveRead()
        // An event can bring the row a link asked for, before any read does.
        tryWantedJob()
    }

    function start() {
        if (!core)
            return
        CoreCall.subscribe(core, "jobs", root, (kind, seq, data) => root.onJobsEvent(kind, data))
        CoreCall.subscribe(core, "engines", root, (kind, seq, data) => {
            if (kind === "snapshot") {
                root._enginesRead = true
                root.applyEngines(data && data.engines)
            } else if (kind === "resync_required") {
                root.readEngines()
            } else if (data && data.engine) {
                root.applyEngines([data.engine])
            }
        })
        CoreCall.subscribe(core, "caps", root, () => root.requestCapsRead())
        CoreCall.subscribe(core, "usage", root, () => root.requestCapsRead())
        readUnknown()
        readLive()
        readEngines()
        readCaps()
    }

    Component.onCompleted: {
        _workspaceId = workspaceId()
        loadCleared()
        start()
    }
    Component.onDestruction: {
        for (const id in _raw) {
            try {
                core.cancel(id)
            } catch (e) {
                // The core object went first.
            }
        }
        _raw = {}
    }

    Connections {
        target: root.core
        ignoreUnknownSignals: true
        function onConnectionChanged() {
            if (root.core.connection === "ready") {
                retryLive.stop()
                if (!root.lanesCurrent || !live.loaded)
                    root.readLive()
                if (!root._enginesRead)
                    root.readEngines()
                if (!root._capsRead)
                    root.readCaps()
                root.viewChanged()
            } else {
                root.lanesCurrent = false
                root._losses++
            }
        }
        function onWorkspaceChanged() {
            const id = root.workspaceId()
            if (id === root._workspaceId)
                return
            // A job asked for before the first hello is still being looked for; any other belonged
            // to the workspace it was asked in.
            if (root._workspaceId !== "" || root._wantedGaveUp) {
                root.wantedJob = ""
                root.clearNotListed()
            }
            root._workspaceId = id
            root.loadCleared()
        }
        function onCallFinished(id, json) {
            const h = root._raw[id]
            if (!h)
                return
            delete root._raw[id]
            h.ok(json)
        }
        function onCallFailed(id, json) {
            const h = root._raw[id]
            if (!h)
                return
            delete root._raw[id]
            h.fail(JSON.parse(json))
        }
    }

    LiveJobsModel {
        id: live
    }

    JsonListModel {
        id: jobsModel
        core: root.core
        tool: "jobs.list"
        argsJson: root.historyArgs
        listKey: "jobs"
        idKey: "job_id"
        topic: "jobs"
        eventKind: "job"
        rowKey: "job"
        roleNames: ["job_id", "kind", "lane", "priority", "status", "substatus", "created", "updated",
                    "started", "finished", "attempt", "progress", "error", "retry_of", "batch_id", "index",
                    "status_seq", "origin", "phase", "subtasks", "indeterminate", "unresponsive",
                    "pause_reasons", "estimate", "queue_position", "watchdog", "all_cached", "row_cut"]

        onLoadedChanged: {
            root._historyPages = 0
            root._historyAsked = false
            root._historySearching = true
            root._historyCutAt = -1
            root.updateMoreFinished()
            if (!loaded)
                return
            // The proxy judged the new rows with what was noted before them.
            const before = root._rowOf
            root._rowOf = {}
            root.noteHistory(0, rowCount() - 1, before)
            Qt.callLater(root.fillHistory)
        }
        onRowsInserted: (parent, first, last) => {
            root.noteHistory(first, last)
            Qt.callLater(root.fillHistory)
        }
        onDataChanged: (topLeft, bottomRight) => root.noteRows(topLeft.row, bottomRight.row)
        onPageLoaded: {
            root._historyAsked = false
            root.updateMoreFinished()
            Qt.callLater(root.fillHistory)
        }
    }

    // Each history row's kind joins the kind filter's, and its origin's surface and finish time
    // are kept (noteRows).
    function noteHistory(first, last, before) {
        noteRows(first, last, before)
        const kindRole = 0x0100 + jobsModel.roleNames.indexOf("kind")
        for (let i = first; i <= last; ++i)
            noteKind(jobsModel.data(jobsModel.index(i, 0), kindRole))
    }

    // The jobs of a status this build doesn't know, not finished, from the last read of every
    // status: a fresh live read seeds them again.
    property var _unknownSeeds: []

    // Each whole load's read of every status (the newest 100 jobs), only for the jobs of a status
    // this build doesn't know and not finished, which no Finished page holds: they show with the
    // live ones (P4a-R40). It adds nothing to the Finished list.
    function readUnknown() {
        if (!core)
            return
        _unknownSeeds = []
        CoreCall.call(core, "jobs.list", {limit: 100}, {owner: root,
            ok: r => {
                const known = ["queued", "running", "succeeded", "failed", "cancelled"]
                root._unknownSeeds = (((r.structured || {}).jobs) || []).filter(j =>
                    j && known.indexOf(j.status) < 0 && !j.finished)
                root.seedUnknown(root._unknownSeeds)
            },
            error: () => {}})
    }

    // A seed the Finished model holds as ended, and not older than the seed, has ended since the
    // read (an event came first): it stays out of the live list. The live model itself keeps a
    // newer state it holds (its `updated` guard).
    function seedUnknown(jobs) {
        let changed = false
        for (const j of jobs) {
            const held = _rowOf[j.job_id]
            if (held && held.finished !== undefined
                    && !(Date.parse(j.updated) > Date.parse(held.updated)))
                continue
            if (live.applyJob(JSON.stringify(j), Date.now()) > 0)
                changed = true
        }
        if (changed)
            overviewChanged()
    }

    // The history is newest first, and its first pages can hold no job the list shows (every
    // one cleared, say): ask for more while the Finished list is shorter than a screenful, at
    // most `historyFillPages` pages per load, and say what came of it. While a wanted job isn't
    // in either list, it is looked for the same way, past the screenful: every
    // read that loads rows comes through here. With no more to look through, it isn't listed.
    function fillHistory() {
        tryWantedJob()
        if (!jobsModel.loaded || _historyAsked)
            return
        const seeking = wantedJob !== "" && live.loaded && !_wantedGaveUp
        const top = jobsModel.index(-1, 0)
        if ((historyList.count >= Math.max(20, Math.ceil(historyList.height / 40)) && !seeking)
                || !jobsModel.canFetchMore(top)) {
            _historySearching = false
            _historyCutAt = -1
            updateMoreFinished()
            if (seeking)
                wantedJobNotListed()
            return
        }
        // A clear made in this session, read without `since`: what is left is cleared. One read
        // from the cleared time replaces the walk.
        if (_sinceStale) {
            refreshSince()
            return
        }
        if (_historyPages >= historyFillPages) {
            _historySearching = false
            _historyCutAt = jobsModel.rowCount()
            updateMoreFinished()
            if (seeking)
                wantedJobNotListed()
            return
        }
        _historyPages++
        _historyAsked = true
        _historySearching = true
        jobsModel.fetchMore(top)
    }

    // The jobs that ended, newest first as the list gives them, that match the filters
    // (finishedShown).
    SortFilterProxyModel {
        id: history
        model: jobsModel
        filters: [
            // Qt 6.12's FunctionFilter hands each parameter the role of its name, converted to its
            // type (an untyped one gets nothing).
            FunctionFilter {
                id: finishedFilter
                function filter(status: string, kind: string, job_id: string): bool {
                    return root.finishedShown(status, kind, root._rowOf[job_id])
                }
            }
        ]
    }

    // A filter, the cleared time or "Show cleared" changed: the rows held are judged again (a
    // filter's reload replaces them only once its first page is in), once the bindings that
    // follow from it have settled. A filter change reloads the Finished list: it reads from the
    // cleared time as it is now.
    onStatusFilterChanged: { refreshSince(); Qt.callLater(refilter) }
    onKindFilterChanged: { refreshSince(); Qt.callLater(refilter) }
    onOriginFilterChanged: { refreshSince(); Qt.callLater(refilter) }
    onClearedBeforeChanged: Qt.callLater(refilter)
    onShowClearedChanged: Qt.callLater(refilter)

    function refilter() {
        finishedFilter.invalidate()
    }

    Connections {
        target: history
        function onRowsInserted(parent, first, last) { root.countFinished(first, last, 1) }
        function onRowsAboutToBeRemoved(parent, first, last) { root.countFinished(first, last, -1) }
        function onModelReset() { root.recountFinished() }
        function onLayoutChanged() { root.recountFinished() }
    }

    // What is in view settles before its energy is asked for (viewChanged).
    Timer {
        id: energyFrame
        interval: 100
        onTriggered: root.flushEnergy()
    }
    Timer {
        id: energyMaxWait
        interval: 1000
        onTriggered: root.flushEnergy()
    }

    // The clock: only the live rows' times.
    Timer {
        interval: 1000
        repeat: true
        running: true
        onTriggered: live.tick(Date.now())
    }

    // At most one header update per frame for queue events.
    Timer {
        id: laneFrame
        interval: 16
        onTriggered: {
            const pending = root._pendingLanes
            root._pendingLanes = {}
            root.applyLanes(Object.keys(pending).map(k => pending[k]))
        }
    }

    // One pass for the job events of a frame.
    Timer {
        id: jobFrame
        interval: 16
        onTriggered: root.applyPendingJobs()
    }

    // One live read for a burst of job events.
    Timer {
        id: liveCoalesce
        interval: 150
        onTriggered: root.readLive()
    }

    Timer {
        id: retryLive
        interval: 2000
        onTriggered: root.readLive()
    }

    // A kept job's event may be on the way, not for ever. The words stay: still true.
    Timer {
        interval: root.wantedKeptMs
        running: root._wantedGaveUp && root.wantedJob !== ""
        onTriggered: root.wantedJob = ""
    }

    // caps.get at most once a second.
    Timer {
        id: capsThrottle
        interval: 1000
        onTriggered: root.readCaps()
    }

    Connections {
        target: jobsModel
        function onErrorChanged() {
            if (jobsModel.error)
                root.failed("Couldn't load the jobs", jobsModel.error)
        }
    }

    LBanner {
        id: banner
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: Theme.spacing }
        visible: false
        // You dismissed "isn't in the list": nothing more is waited for.
        onClosed: {
            if (root._saysNotListed) {
                root._saysNotListed = false
                root.wantedJob = ""
            }
        }
    }

    Item {
        id: lists
        anchors {
            left: parent.left; right: parent.right; bottom: parent.bottom
            top: banner.visible ? banner.bottom : parent.top
            topMargin: Theme.spacing
        }

        ListView {
            id: liveList
            anchors { left: parent.left; right: parent.right; top: parent.top }
            // As tall as it needs, up to 60 % of the panel; the finished list has the rest.
            height: Math.min(contentHeight, parent.height * 0.6)
            // A ListView's header grows upward, past the top of the view: `originY` moves and
            // `contentY` stays. The lanes come with the first read, so the header grows after the
            // list is made, and it would start out of view. So a view that was at its start stays
            // there as the start moves; scrolled away it is left be. (The old origin, since a scroll
            // can move the origin before `contentY` says it changed.)
            property real _originWas: 0
            onOriginYChanged: {
                if (contentY <= _originWas + 1)
                    contentY = originY
                _originWas = originY
            }
            clip: true
            model: live
            spacing: 4
            onMovementStarted: root.personMoved()
            // No rows made ahead off the frame's path: a list emptied under one being made cancels
            // it by an index past its end, and Qt warns ("DelegateModel::cancel: index out range").
            cacheBuffer: 0
            activeFocusOnTab: true
            currentIndex: -1
            boundsBehavior: Flickable.StopAtBounds
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Up || event.key === Qt.Key_Down)
                    root.personSelected()
                event.accepted = false
            }

            Accessible.role: Accessible.List
            Accessible.name: "Running and queued"

            header: Column {
                id: headerColumn
                width: liveList.width
                spacing: Theme.spacing
                bottomPadding: Theme.spacing

                Item {
                    width: parent.width
                    height: cancelAll.visible ? cancelAll.implicitHeight : 0
                    LButton {
                        id: cancelAll
                        requiresCore: true
                        anchors { right: parent.right; rightMargin: Theme.spacing }
                        visible: root.mine > 0
                        text: "Cancel all from this app"
                        enabled: root.writable
                        onClicked: root.cancelAllMine()
                    }
                }

                Repeater {
                    model: root.headerLanes
                    LaneHeader {
                        required property string modelData
                        width: headerColumn.width
                        panel: root
                        lane: modelData
                        queueState: root.lanes[modelData] || null
                        // Another lane shows only when there is something to say.
                        visible: modelData === "gpu-heavy" || root.rowLanes.indexOf(modelData) >= 0
                                 || (queueState && (queueState.paused || queueState.held > 0))
                    }
                }

                // A read cut at its page cap says so, rather than dropping the rest unseen.
                Text {
                    id: cappedText
                    visible: root.capped >= 0
                    width: parent.width
                    leftPadding: Theme.spacing
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    text: "Showing the first " + root.grouped(root.capped) + " queued jobs"
                    color: Theme.warning
                    font.pixelSize: Theme.fontSize
                    Component.onCompleted: root.cappedNote = cappedText
                }

                // A failed read says so: the rows above may be old until the retry works.
                Text {
                    id: staleText
                    visible: root._liveReadFailed
                    width: parent.width
                    leftPadding: Theme.spacing
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    text: "Couldn't read the queue. Trying again…"
                    color: Theme.warning
                    font.pixelSize: Theme.fontSize
                    Component.onCompleted: root.staleNote = staleText
                }

                Text {
                    id: liveEmptyText
                    // Not while the last read failed: an empty list may only be an old one.
                    visible: live.loaded && live.count === 0 && !root._liveReadFailed
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    text: "Nothing is running or queued."
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize
                    Component.onCompleted: root.emptyText = liveEmptyText
                }
            }

            // A batch's live jobs that stand together go under one header.
            section.property: "batch_id"
            section.delegate: BatchHeader {
                panel: root
                live: true
            }

            delegate: JobRow {
                width: liveList.width
                panel: root
            }
        }

        // The "Finished" line with "Filter" and "Clear inactive", and the filter area it opens.
        JobFilters {
            id: filterBar
            panel: root
            anchors {
                left: parent.left; right: parent.right; top: liveList.bottom
                topMargin: Theme.spacing
            }
        }

        ListView {
            id: historyList
            anchors {
                left: parent.left; right: parent.right; bottom: parent.bottom
                top: filterBar.bottom; topMargin: Theme.spacing
            }
            clip: true
            model: history
            spacing: 4
            onMovementStarted: root.personMoved()
            onContentYChanged: root.viewChanged()
            onHeightChanged: root.viewChanged()
            onCountChanged: root.viewChanged()
            // No rows made ahead off the frame's path, as the live list's: a list reloaded under
            // one being made cancels it by an index past its end, and Qt warns ("DelegateModel::cancel:
            // index out range"), into the log and the diagnostics bundle after a core restart.
            cacheBuffer: 0
            activeFocusOnTab: true
            currentIndex: -1
            boundsBehavior: Flickable.StopAtBounds
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Up || event.key === Qt.Key_Down)
                    root.personSelected()
                event.accepted = false
            }

            Accessible.role: Accessible.List
            Accessible.name: "Finished"

            // What the list knows while it shows no row (the bar above says "Finished").
            header: Text {
                width: historyList.width
                visible: historyList.count === 0
                height: historyList.count === 0 ? implicitHeight : 0
                leftPadding: Theme.spacing
                bottomPadding: 4
                textFormat: Text.PlainText
                text: root.historyHeader
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
            }

            // Older finished jobs than the list has loaded (JB-04): it says so, and loads more.
            footer: Item {
                width: historyList.width
                height: root.moreFinished && !root._historySearching ? moreColumn.implicitHeight + Theme.spacing : 0
                visible: height > 0
                Column {
                    id: moreColumn
                    x: Theme.spacing
                    y: Theme.spacing
                    width: parent.width - 2 * Theme.spacing
                    spacing: 4
                    Text {
                        width: parent.width
                        wrapMode: Text.Wrap
                        textFormat: Text.PlainText
                        text: "There are older finished jobs than the list has loaded."
                        color: Theme.textMuted
                        font.pixelSize: Theme.fontSize
                    }
                    LButton {
                        text: "Load more"
                        onClicked: root.loadMoreFinished()
                    }
                }
            }

            section.property: "batch_id"
            section.delegate: BatchHeader {
                panel: root
            }

            delegate: JobRow {
                width: historyList.width
                panel: root
            }
        }
    }
}
