// CoreCall over Core's request signals (APP-028, APP-029): each outcome reaches its callback
// once, a pending confirmation keeps the request open for the automatic retry, a cancel drops
// the callback, a call dies with the QML object it belongs to, and Core hands QML a request id
// (a string), never a request object.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit

TestCase {
    id: tc
    name: "CoreCall"

    Component {
        id: fakeComponent
        FakeCore {}
    }

    function fake() {
        return createTemporaryObject(fakeComponent, tc)
    }

    Component {
        id: ownerComponent
        QtObject {}
    }

    // Records what reached which callback; the calls belong to `owner` (default: the test).
    function recorder(owner) {
        const got = {ok: [], error: [], pending: []}
        got.handlers = {
            owner: owner || tc,
            ok: r => got.ok.push(r),
            error: e => got.error.push(e),
            pending: p => got.pending.push(p)
        }
        return got
    }

    readonly property var pendingOutcome: ({
        status: "pending_confirmation",
        confirmation_id: "cf_0000000000000001",
        retry_token: "ik_00000000000000a1",
        expires_at: "2026-10-26T12:30:00Z",
        covers: ["cap"]
    })

    function test_ok_error_and_pending_reach_their_callbacks() {
        const core = fake()
        const a = recorder(), b = recorder(), c = recorder()
        const okCall = CoreCall.call(core, "test.echo", {text: "hi"}, a.handlers)
        const errorCall = CoreCall.call(core, "test.write", {label: "x", fail: true}, b.handlers)
        c.handlers.autoRetry = false
        const pendingCall = CoreCall.call(core, "test.destructive", {cost: "5"}, c.handlers)
        compare(core.calls.length, 3)
        compare(core.calls[0].name, "test.echo")
        compare(core.calls[0].args.text, "hi")

        core.respond(okCall.id, {status: "ok", structured: {text: "hi"}, artifacts: [], summary_text: "echoed"})
        core.respond(errorCall.id, {status: "error", error: {code: "params.invalid", message: "no"}})
        core.respond(pendingCall.id, pendingOutcome)

        compare(a.ok.length, 1)
        compare(a.ok[0].structured.text, "hi")
        compare(a.error.length + a.pending.length, 0)
        compare(b.error.length, 1)
        compare(b.error[0].code, "params.invalid")
        compare(b.ok.length + b.pending.length, 0)
        compare(c.pending.length, 1)
        compare(c.pending[0].retry_token, "ik_00000000000000a1")
        compare(c.pending[0].covers, ["cap"])
        compare(c.ok.length + c.error.length, 0)
        // Without autoRetry the request ends at the pending confirmation.
        verify(core.cancelled.indexOf(pendingCall.id) >= 0, "the request was given up")

        // A second outcome for a settled request reaches nobody.
        core.respond(okCall.id, {status: "ok", structured: {}, artifacts: [], summary_text: ""})
        compare(a.ok.length, 1)
        verify(!okCall.cancel(), "a settled call can't be cancelled")
    }

    function test_auto_retry_resends_with_the_retry_token() {
        const core = fake()
        const got = recorder()
        const call = CoreCall.call(core, "test.destructive", {cost: "5"}, got.handlers)
        core.respond(call.id, pendingOutcome)
        compare(got.pending.length, 1, "the pending confirmation is told")
        compare(got.ok.length + got.error.length, 0, "and the call stays open")
        compare(core.cancelled.length, 0)

        // Another confirmation's answer changes nothing.
        core.emit("confirmations", "event",
                  {kind: "answered", confirmation: {id: "cf_0000000000000002", state: "approved"}})
        compare(core.resends.length, 0)
        // Its own: one resend, with its retry token.
        const answered = {kind: "answered", confirmation: {id: "cf_0000000000000001", state: "approved"}}
        core.emit("confirmations", "event", answered)
        compare(core.resends.length, 1)
        compare(core.resends[0].id, call.id)
        compare(core.resends[0].retryToken, "ik_00000000000000a1")
        core.emit("confirmations", "event", answered)
        compare(core.resends.length, 1, "never twice")

        core.respond(call.id, {status: "ok", structured: {count: 1}, artifacts: [], summary_text: "run 1"})
        compare(got.ok.length, 1, "the original callback settles with the result")
        compare(got.ok[0].structured.count, 1)
        compare(got.error.length, 0)

        // A denial settles it with confirm.denied, without a resend.
        const denied = recorder()
        const other = CoreCall.call(core, "test.destructive", {cost: "5"}, denied.handlers)
        core.respond(other.id, Object.assign({}, pendingOutcome, {confirmation_id: "cf_0000000000000003"}))
        core.emit("confirmations", "event",
                  {kind: "answered", confirmation: {id: "cf_0000000000000003", state: "denied"}})
        compare(denied.error.length, 1)
        compare(denied.error[0].code, "confirm.denied")
        compare(core.resends.length, 1)
    }

    // PDF-R23: `slow` runs once, only when no outcome came within `slowAfterMs`; never after an
    // outcome, a cancel, a pending confirmation or the owner's end. The default is SLOW_WAIT_MS.
    function test_slow_runs_once_only_while_nothing_came() { // spec: APP-034
        compare(CoreCall.SLOW_WAIT_MS, 15000)
        const core = fake()
        const slow = {waits: 0, answered: 0, cancelled: 0, pending: 0, gone: 0}
        const handlers = (key, extra) => Object.assign({owner: tc, slowAfterMs: 1500, slow: () => slow[key] += 1}, extra || {})
        CoreCall.call(core, "test.echo", {}, handlers("waits"))
        const answered = CoreCall.call(core, "test.echo", {}, handlers("answered"))
        const cancelled = CoreCall.call(core, "test.echo", {}, handlers("cancelled"))
        const pending = CoreCall.call(core, "test.write", {}, handlers("pending"))
        const owner = ownerComponent.createObject(tc)
        CoreCall.call(core, "test.echo", {}, handlers("gone", {owner: owner}))
        core.respond(answered.id, {status: "ok", structured: {}, artifacts: [], summary_text: ""})
        verify(cancelled.cancel())
        core.respond(pending.id, pendingOutcome)
        owner.destroy()
        // Nothing has run the event loop yet, so no timer can have fired.
        compare(slow.waits, 0, "not before slowAfterMs")
        // Not before slowAfterMs, with a margin of 1.4 s.
        wait(100)
        compare(slow.waits, 0, "not before slowAfterMs")
        tryVerify(() => slow.waits === 1, 5000)
        // Long enough for a timer that wasn't stopped to fire too.
        wait(1000)
        compare(JSON.stringify(slow), JSON.stringify({waits: 1, answered: 0, cancelled: 0, pending: 0, gone: 0}),
                "once, and only for the call nothing came to")
    }

    function test_cancel_drops_the_callback() {
        const core = fake()
        const got = recorder()
        const call = CoreCall.call(core, "test.echo", {text: "late"}, got.handlers)
        verify(call.cancel(), "an open call is cancelled")
        compare(core.cancelled, [call.id])
        verify(!call.cancel(), "only once")
        core.respond(call.id, {status: "ok", structured: {text: "late"}, artifacts: [], summary_text: ""})
        compare(got.ok.length + got.error.length + got.pending.length, 0)
        verify(!core.cancel("rq_unknown"), "an unknown id is false")
    }

    // Review I-2, with the ruling on APP-029: no handler runs after the owner is destroyed. A
    // plain call is cancelled; one waiting on its confirmation is detached: the user's approval
    // still resends it once, with its retry token, and its result reaches no callback.
    function test_a_destroyed_owner_drops_its_calls() {
        const core = fake()
        const owner = ownerComponent.createObject(tc)
        const got = recorder(owner)
        const plain = CoreCall.call(core, "test.echo", {text: "late"}, got.handlers)
        const waiting = CoreCall.call(core, "test.destructive", {cost: "5"}, got.handlers)
        core.respond(waiting.id, pendingOutcome)
        compare(got.pending.length, 1)

        owner.destroy()
        tryVerify(() => core.cancelled.length === 1, 5000, "the plain call is cancelled")
        compare(core.cancelled, [plain.id])
        wait(50)
        compare(core.cancelled, [plain.id], "the waiting call is detached, not cancelled")

        // The user approves: Core resends the detached call once, with its retry token.
        core.respond(plain.id, {status: "ok", structured: {text: "late"}, artifacts: [], summary_text: ""})
        core.emit("confirmations", "event",
                  {kind: "answered", confirmation: {id: "cf_0000000000000001", state: "approved"}})
        compare(core.resends.length, 1)
        compare(core.resends[0].id, waiting.id)
        compare(core.resends[0].retryToken, "ik_00000000000000a1")
        // Its result closes the request and reaches no callback.
        verify(core.respond(waiting.id, {status: "ok", structured: {count: 1}, artifacts: [],
                                         summary_text: "run 1"}), "the request was still open")
        compare(got.ok.length + got.error.length, 0)
        // Even a signal sent straight to the callbacks' ids runs none of them.
        core.callFinished(plain.id, JSON.stringify({structured: {}}))
        core.callFailed(waiting.id, JSON.stringify({code: "confirm.denied"}))
        core.callPendingConfirmation(waiting.id, JSON.stringify(pendingOutcome))
        compare(got.ok.length + got.error.length, 0)
        compare(got.pending.length, 1)
        verify(!plain.cancel(), "already over")

        // Another owner's call goes on.
        const other = recorder()
        const kept = CoreCall.call(core, "test.echo", {text: "kept"}, other.handlers)
        core.respond(kept.id, {status: "ok", structured: {text: "kept"}, artifacts: [], summary_text: ""})
        compare(other.ok.length, 1)
    }

    function test_a_call_needs_an_owner() {
        const core = fake()
        const refused = owner => {
            try {
                CoreCall.call(core, "test.echo", {}, {owner: owner, ok: r => {}})
            } catch (e) {
                return /owner/.test(String(e))
            }
            return false
        }
        verify(refused(undefined), "a call without an owner is refused")
        // Re-review R-M3: an owner that isn't a QML object can't hold its watch.
        verify(refused({}), "a plain JS object is no owner")
        compare(core.calls.length, 0, "and nothing was sent")
        let threw = false
        try {
            CoreCall.subscribe(core, "jobs", {})
        } catch (e) {
            threw = true
        }
        verify(threw && core.subscribed.length === 0, "nor a subscription's owner")
    }

    // Re-review R-M3: a call whose core object went first ends quietly.
    function test_a_call_outlives_its_core_quietly() {
        const core = fakeComponent.createObject(tc)
        const owner = ownerComponent.createObject(tc)
        const got = recorder(owner)
        const call = CoreCall.call(core, "test.echo", {}, got.handlers)
        core.destroy()
        wait(0)
        let threw = false
        try {
            verify(call.cancel(), "the call was still open")
        } catch (e) {
            threw = true
        }
        verify(!threw, "no TypeError from the gone core")
        owner.destroy()
        wait(0)
    }

    // Re-review R-M2: a subscription belongs to its owner. Two panels follow one topic; the one
    // destroyed releases only its own subscription, and an ended one never ends another's.
    function test_subscriptions_end_with_their_owner() {
        const core = fake()
        const a = ownerComponent.createObject(tc)
        const b = ownerComponent.createObject(tc)
        const seenA = [], seenB = []
        CoreCall.subscribe(core, "jobs", a, (kind, seq, data) => seenA.push(data.n))
        const subB = CoreCall.subscribe(core, "jobs", b, (kind, seq, data) => seenB.push(data.n))
        compare(core.subscriberCount("jobs"), 2)
        compare(core.subscribed, ["jobs"])
        core.emit("jobs", "event", {n: 1})
        core.emit("other", "event", {n: 99})
        compare(seenA, [1])
        compare(seenB, [1], "only its own topic")

        a.destroy()
        tryCompare(core, "subscribed", ["jobs"])
        tryVerify(() => core.subscriberCount("jobs") === 1, 5000, "a's subscription is released")
        core.emit("jobs", "event", {n: 2})
        compare(seenA, [1], "a's handler never runs again")
        compare(seenB, [1, 2])

        verify(subB.unsubscribe())
        verify(!subB.unsubscribe(), "once")
        compare(core.subscriberCount("jobs"), 0)
        compare(core.subscribed, [])
        core.emit("jobs", "event", {n: 3})
        compare(seenB, [1, 2])
        b.destroy()
        wait(0)
        compare(core.subscriberCount("jobs"), 0, "b's destruction doesn't unsubscribe twice")
    }

    // Review M-1: an app call's pending confirmation ends it (Core never retries it).
    function test_an_app_call_ends_at_its_pending_confirmation() {
        const core = fake()
        const got = recorder()
        const call = CoreCall.appCall(core, "app/caps.set", {}, got.handlers)
        core.respond(call.id, pendingOutcome)
        compare(got.pending.length, 1)
        verify(!call.cancel(), "it has ended")
        compare(core.cancelled.length, 0, "there was nothing left to cancel")
        core.respond(call.id, {status: "ok"})
        compare(got.ok.length, 0)
    }

    SignalSpy {
        id: failedSpy
        target: Core
        signalName: "callFailed"
    }

    function test_no_request_object_is_returned_to_qml() {
        // The real Core: in a process with no core session, every call fails core.unreachable,
        // after `call` has returned.
        tryCompare(Core, "connection", "unavailable", 5000)
        failedSpy.clear()
        const id = Core.call("test.echo", JSON.stringify({text: "hi"}))
        compare(typeof id, "string")
        verify(/^rq_\d+$/.test(id), id)
        compare(failedSpy.count, 0, "nothing is signalled before the call returns")
        failedSpy.wait(5000)
        compare(failedSpy.signalArguments[0][0], id)
        const error = JSON.parse(failedSpy.signalArguments[0][1])
        compare(error.code, "core.unreachable")
        verify(/^tr_[0-9a-f]{16}$/.test(error.trace_id), error.trace_id)

        const other = Core.appCall("app/confirmations.list", JSON.stringify({state: "pending"}))
        compare(typeof other, "string")
        verify(other !== id)
        verify(Core.cancel(other), "an open request is cancelled")
        verify(!Core.cancel(other), "only once")
        verify(!Core.cancel("rq_0"), "an unknown id is false")
        compare(Core.lastSeq("confirmations"), -1)
        // Events come as coreEvent, which leaves QObject::event alone.
        compare(typeof Core.coreEvent, "function")
        compare(typeof Core.coreEvent.connect, "function")
        compare(Core.shownText("a‮b", 20), "a⟨U+202E⟩b")

        // Arguments that aren't a JSON object fail params.invalid.
        failedSpy.clear()
        const bad = Core.call("test.echo", "[1]")
        failedSpy.wait(5000)
        compare(failedSpy.signalArguments[0][0], bad)
        compare(JSON.parse(failedSpy.signalArguments[0][1]).code, "params.invalid")

        // endSession, by the name main.cpp invokes it through the meta-object (DG-07): the session
        // ends, and a later call fails core.unreachable. Last, as nothing after it has a session.
        compare(typeof Core.endSession, "function")
        Core.endSession()
        failedSpy.clear()
        const after = Core.call("test.echo", JSON.stringify({text: "after"}))
        failedSpy.wait(5000)
        compare(failedSpy.signalArguments[0][0], after)
        compare(JSON.parse(failedSpy.signalArguments[0][1]).code, "core.unreachable")
    }

    // ARCH-025: a list tool's page ends by bytes too, with a `next_cursor` for the rest. callPages
    // reads every page, each row once (a cursor is an offset, so a row can come twice), and hands on
    // one answer with no cursor; a later page that fails hands on the rows read so far with the error.
    function test_call_pages_reads_every_page_once_and_keeps_what_came_before_a_failure() { // spec: ARCH-025
        const core = fake()
        const got = {ok: [], error: []}
        const handle = CoreCall.callPages(core, "projects.list", {}, "projects", p => p.project, {
            owner: tc,
            ok: r => got.ok.push(r),
            error: (e, partial) => got.error.push({e: e, partial: partial})
        })
        compare(core.calls.length, 1)
        verify(!("cursor" in core.calls[0].args), "the first page has no cursor")
        core.respond(core.calls[0].id, {status: "ok", structured: {projects: [{project: "a"}, {project: "b"}], next_cursor: "2"}})
        compare(got.ok.length, 0, "not before every page is in")
        compare(core.calls.length, 2)
        compare(core.calls[1].name, "projects.list")
        compare(core.calls[1].args, {cursor: "2"})
        // A new project shifted the rows: b comes again, and is kept once.
        core.respond(core.calls[1].id, {status: "ok", structured: {projects: [{project: "b"}, {project: "c"}]}})
        compare(got.ok.length, 1)
        compare(got.ok[0].structured.projects.map(p => p.project), ["a", "b", "c"])
        verify(!("next_cursor" in got.ok[0].structured))
        compare(got.error.length, 0)

        // A later page fails: the rows read so far come with the error.
        const failing = {ok: [], error: []}
        CoreCall.callPages(core, "workspaces.list", {}, "workspaces", w => w.id, {
            owner: tc,
            ok: r => failing.ok.push(r),
            error: (e, partial) => failing.error.push({e: e, partial: partial})
        })
        core.respond(core.calls[2].id, {status: "ok", structured: {workspaces: [{id: "ws_1"}], next_cursor: "1"}})
        core.respond(core.calls[3].id, {status: "error", error: {code: "store.io", message: "Busy."}})
        compare(failing.ok.length, 0)
        compare(failing.error.length, 1)
        compare(failing.error[0].e.code, "store.io")
        compare(failing.error[0].partial.structured.workspaces.map(w => w.id), ["ws_1"])
        // The first page failing: nothing read.
        const first = {error: []}
        CoreCall.callPages(core, "collections.list", {}, "collections", c => c.id, {
            owner: tc,
            error: (e, partial) => first.error.push(partial)
        })
        core.respond(core.calls[4].id, {status: "error", error: {code: "store.io", message: "Busy."}})
        compare(first.error, [null])

        // A cancel ends the page that is open, and no answer comes.
        const cancelled = {ok: []}
        const c = CoreCall.callPages(core, "projects.list", {}, "projects", p => p.project,
                                     {owner: tc, ok: r => cancelled.ok.push(r)})
        core.respond(core.calls[5].id, {status: "ok", structured: {projects: [{project: "a"}], next_cursor: "1"}})
        verify(c.cancel())
        verify(core.cancelled.indexOf(core.calls[6].id) >= 0)
        compare(core.calls.length, 7)
        compare(cancelled.ok.length, 0)
        verify(!handle.cancel(), "a settled read can't be cancelled")
    }
}
