.pragma library

// CoreCall: callbacks over the Core object's request signals (APP-028, APP-029), and topic
// subscriptions that end with their panel.
//
//   const call = CoreCall.call(Core, "asset.get", {project, asset_id}, {
//       owner: root,              // required: the QML object the call belongs to
//       ok: result => ...,        // the tool's output: {structured, artifacts, summary_text}
//       error: error => ...,      // the error body: {code, category, message, ...}
//       pending: pending => ...,  // {confirmation_id, retry_token, expires_at, covers}
//       autoRetry: true,          // the default
//       raw: true,                // optional: `ok` gets the JSON text as it came, unparsed
//       slow: () => ...,          // optional: once, if no outcome came in `slowAfterMs`
//       slowAfterMs: 15000,       // optional: SLOW_WAIT_MS, the default (a test's surface sets less)
//   })
//   call.cancel()                 // drops the callbacks (and Core's request); false once settled
//
//   const read = CoreCall.callPages(Core, "projects.list", {}, "projects", p => p.project, {
//       owner: root,
//       ok: result => ...,          // the output, `structured.projects` holding every page's rows
//       error: (error, partial) => ..., // partial: the rows read before a later page failed, or null
//   })
//   read.cancel()                 // ends the page that is out; false once settled
//
//   CoreCall.sheetShown(Core, destination, {owner: root, ok: () => ..., error: error => ...})
//                                 // `backup/sheet_shown`: the add's recovery sheet is on screen
//   CoreCall.addState(Core, destination, {owner: root, ok: r => r.state, error: error => ...})
//                                 // `backup/add_state`: whether that add stood, read only
//   CoreCall.setWorkspace(Core, id, {owner: root, ok: hello => ..., error: error => ...})
//                                 // a new hello naming workspace `id` (P4a-R34)
//   CoreCall.useDefaultWorkspace(Core, {owner: root, ok: hello => ..., error: error => ...})
//                                 // a new hello on what suite.toml names as the default now
//
//   const sub = CoreCall.subscribe(Core, "jobs", root,
//                                  (kind, seq, data) => ...)  // optional: this topic's events
//   sub.unsubscribe()             // once; the owner's destruction does it too
//
// `ok` and a subscription's `onEvent` also get the JSON text as it came, last: a caller that must not
// lose what parsing does to it (a big integer, the order of integer-like keys) reads that.
//
// Each call settles once: ok or error. A pending confirmation is told to `pending` and, with
// autoRetry (the default), the request stays open: Core waits for the confirmation's answer,
// sends the call again once with its retry token when it is approved, and the result (or
// confirm.denied / confirm.expired) settles it. Without autoRetry the request ends at the
// pending confirmation, which is then its outcome. `appCall` is never retried: its pending
// confirmation always ends it.
//
// A call belongs to its `owner`, the object whose handlers it runs (a panel, a delegate): the
// callbacks are connected with the owner as their receiver, so once the owner is destroyed none
// of them runs (an OwnerWatch child of the owner tells the call). What happens to the call then
// (APP-029, plan 4a ruling, 2026-10-26):
// - waiting on its confirmation (a tool call with autoRetry): it is detached, not cancelled. The
//   confirmation stays answerable (the Confirmations panel, a notification); an approval still
//   makes Core send it once with its retry token, since the approval means "do it", and its
//   result shows wherever the core reports it (jobs, toasts). A denial or an expiry ends it;
// - anything else still open: it is cancelled, and Core drops its request.
// An owner that can't hold the watch (not a QML object) is refused before anything is sent.
//
// `cancel()` itself always cancels, a call waiting on its confirmation included: that call is
// never sent again, and approving its confirmation then runs nothing. A cancel just after an
// approval can come after Core's resend reached the core; the call then runs and its result is
// dropped.
//
// A panel follows a topic only through `subscribe`: Core counts its subscribers per topic, and
// each subscription unsubscribes exactly once, when it is ended or its owner is destroyed, so a
// panel can't take away another's subscription, nor keep one after it is gone.
//
// A long call (PDF-R22) that has had no outcome for SLOW_WAIT_MS gets `slow`, once (PDF-R23): its
// surface then shows SlowWaitLine ("This is taking longer than usual.") and a way out. The timer
// is a child of the call's OwnerWatch, so it goes with the owner, and it stops at the outcome, at
// a pending confirmation (the wait is then the user's) and at `cancel()`.
//
// Core is anything with Core's API: the singleton, or the tests' FakeCore.

// How long a long call waits before its surface says so (PDF-R23; Appendix M, Values: "slow-call
// wait: 15 s"). The one home of the value: QML reads it as CoreCall.SLOW_WAIT_MS.
const SLOW_WAIT_MS = 15000

let watchComponent = null

// A watch on `owner`, destroyed with it, which then calls its `gone`. Throws when `owner` can't
// hold one: it must be a QML object (every one has `objectName`), not a plain JS object, which
// createObject would take with a warning and leave unparented.
function watch(owner) {
    if (!watchComponent)
        watchComponent = Qt.createComponent("Lilith.UiKit", "OwnerWatch")
    const qobject = !!owner && typeof owner === "object" && typeof owner.objectName === "string"
    const watcher = qobject ? watchComponent.createObject(owner) : null
    if (!watcher)
        throw new Error("CoreCall: the owner must be the QML object the call or subscription belongs to")
    return watcher
}

function call(core, tool, args, handlers) {
    const h = handlers || {}
    const watcher = watch(h.owner)
    return track(core, core.call(tool, JSON.stringify(args || {})), h, false, watcher)
}

// Every page of a list tool that pages with `next_cursor` (ARCH-025: a page ends by bytes as well
// as by count). Each next page is asked with the last one's cursor; `ok` gets the first page's
// output with `structured[key]` holding the rows of every page, each kept once by `idOf(row)` (the
// cursor is an offset, so a row added or removed between two pages can bring one back), and no
// `next_cursor` (an answer with no list under `key` is handed on as it came, for the caller to judge).
// When a later page fails, `error` gets the rows read so far in that shape as its
// second argument (null when the first page failed). One handle for the whole read: `cancel()` ends
// the page that is out.
function callPages(core, tool, args, key, idOf, handlers) {
    const h = handlers || {}
    const rows = []
    const seen = Object.create(null)
    let first = null
    let listed = false
    let out = null
    let settled = false
    function joined() {
        const structured = Object.assign({}, first.structured)
        if (listed)
            structured[key] = rows.slice()
        delete structured.next_cursor
        return Object.assign({}, first, {structured: structured})
    }
    function page(cursor) {
        const pageArgs = Object.assign({}, args || {})
        if (cursor !== "")
            pageArgs.cursor = cursor
        out = call(core, tool, pageArgs, {
            owner: h.owner,
            ok: r => {
                const s = (r && r.structured) || {}
                if (!first)
                    first = Object.assign({}, r, {structured: s})
                listed = listed || Array.isArray(s[key])
                for (const row of Array.isArray(s[key]) ? s[key] : []) {
                    const id = idOf(row)
                    if (id !== undefined && id !== null) {
                        if (String(id) in seen)
                            continue
                        seen[String(id)] = true
                    }
                    rows.push(row)
                }
                const next = typeof s.next_cursor === "string" ? s.next_cursor : ""
                if (next !== "") {
                    page(next)
                    return
                }
                settled = true
                if (h.ok)
                    h.ok(joined())
            },
            error: e => {
                settled = true
                if (h.error)
                    h.error(e, first ? joined() : null)
            }
        })
    }
    page("")
    return {
        cancel: function () {
            if (settled)
                return false
            settled = true
            return out.cancel()
        }
    }
}

// The same for an `app/*` method.
function appCall(core, method, params, handlers) {
    const h = handlers || {}
    const watcher = watch(h.owner)
    return track(core, core.appCall(method, JSON.stringify(params || {})), h, true, watcher)
}

// The same for `Core.sheetShown` (`backup/sheet_shown`, Appendix L "The recovery sheet"): never
// retried.
function sheetShown(core, destination, handlers) {
    const h = handlers || {}
    const watcher = watch(h.owner)
    return track(core, core.sheetShown(destination), h, true, watcher)
}

// The same for `Core.addState` (`backup/add_state`): read only, never retried.
function addState(core, destination, handlers) {
    const h = handlers || {}
    const watcher = watch(h.owner)
    return track(core, core.addState(destination), h, true, watcher)
}

// The same for `Core.setWorkspace`.
function setWorkspace(core, id, handlers) {
    const h = handlers || {}
    const watcher = watch(h.owner)
    return track(core, core.setWorkspace(id), h, true, watcher)
}

// The same for `Core.useDefaultWorkspace`.
function useDefaultWorkspace(core, handlers) {
    const h = handlers || {}
    const watcher = watch(h.owner)
    return track(core, core.useDefaultWorkspace(), h, true, watcher)
}

// Follows `topic` for `owner` until `unsubscribe()` or the owner's destruction, whichever comes
// first; `onEvent(kind, seq, data)`, when given, gets the topic's events, with the owner as its
// receiver.
function subscribe(core, topic, owner, onEvent) {
    const watcher = watch(owner)
    let on = true
    function onCoreEvent(t, kind, seq, json) {
        if (on && t === topic)
            onEvent(kind, seq, JSON.parse(json), json)
    }
    function off() {
        if (!on)
            return false
        on = false
        // The core object may have gone first (a test's FakeCore).
        try {
            if (onEvent)
                core.coreEvent.disconnect(owner, onCoreEvent)
            core.unsubscribe(topic)
        } catch (e) {
        }
        return true
    }
    watcher.gone = off
    if (onEvent)
        core.coreEvent.connect(owner, onCoreEvent)
    core.subscribe(topic)
    return {
        topic: topic,
        unsubscribe: function () {
            if (!on)
                return false
            watcher.gone = null
            watcher.destroy()
            return off()
        }
    }
}

function track(core, id, h, endsAtPending, watcher) {
    const autoRetry = !endsAtPending && (h.autoRetry === undefined ? true : h.autoRetry)
    const owner = h.owner
    let open = true
    // Waiting on its confirmation for Core's automatic retry.
    let waiting = false

    function close() {
        if (!open)
            return false
        open = false
        try {
            core.callFinished.disconnect(owner, onFinished)
            core.callFailed.disconnect(owner, onFailed)
            core.callPendingConfirmation.disconnect(owner, onPending)
        } catch (e) {
            // The core object went first.
        }
        if (watcher) {
            watcher.gone = null
            watcher.slow = null
            watcher.slowTimer.stop()
            watcher.destroy()
            watcher = null
        }
        return true
    }
    function onFinished(rid, json) {
        if (rid !== id || !close())
            return
        if (h.ok)
            h.ok(h.raw ? json : JSON.parse(json), json)
    }
    function onFailed(rid, json) {
        if (rid !== id || !close())
            return
        if (h.error)
            h.error(JSON.parse(json))
    }
    function onPending(rid, json) {
        if (rid !== id || !open)
            return
        const pending = JSON.parse(json)
        if (!autoRetry) {
            close()
            // An app call's request has ended already; a tool call's is given up.
            if (!endsAtPending)
                core.cancel(id)
        } else {
            waiting = true
        }
        // The wait is now the user's, not the core's.
        if (watcher)
            watcher.slowTimer.stop()
        if (h.pending)
            h.pending(pending)
    }
    // The owner is going: none of its handlers runs again (Qt drops the connections whose
    // receiver it is). A call waiting on its confirmation is detached: Core keeps it, and an
    // approval still sends it. Any other is cancelled, and Core forgets the request.
    function onOwnerGone() {
        if (!open)
            return
        open = false
        watcher = null
        if (waiting)
            return
        try {
            core.cancel(id)
        } catch (e) {
            // The core object went first: there is no request to forget.
        }
    }

    // Core delivers every outcome after `call` has returned, so connecting now misses none.
    core.callFinished.connect(owner, onFinished)
    core.callFailed.connect(owner, onFailed)
    core.callPendingConfirmation.connect(owner, onPending)
    watcher.gone = onOwnerGone
    if (h.slow) {
        watcher.slow = () => {
            if (open && !waiting)
                h.slow()
        }
        watcher.slowTimer.interval = h.slowAfterMs === undefined ? SLOW_WAIT_MS : h.slowAfterMs
        watcher.slowTimer.start()
    }
    return {
        id: id,
        cancel: function () {
            if (!close())
                return false
            try {
                core.cancel(id)
            } catch (e) {
                // The core object went first.
            }
            return true
        }
    }
}
