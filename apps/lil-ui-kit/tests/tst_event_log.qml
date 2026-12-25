// EventLogModel (Diagnostics' event log): it subscribes every topic (`*`), then reads its first
// page from the core's history (`diagnostics.events`) once that subscribe is answered, then the
// live events from the core object's coreEvent, with no gap and no repeat by seq; older pages on
// request; bounded in memory, with no image bytes.
import QtQuick
import QtTest
import Lilith.Core

TestCase {
    id: tc
    name: "EventLog"

    Component {
        id: fakeComponent
        FakeCore {}
    }

    Component {
        id: logComponent
        EventLogModel {}
    }

    function test_keeps_the_newest_1000() {
        const core = createTemporaryObject(fakeComponent, tc)
        const log = createTemporaryObject(logComponent, tc, {core: core})
        compare(log.rowCount(), 0)
        for (let i = 0; i < 1003; ++i)
            core.emit("jobs", "event", {kind: "job", job: {job_id: "j" + i, status: "queued"}})
        core.emit("job:j1", "event", {kind: "retrying", attempt: 2, of: 3})
        core.emit("confirmations", "resync_required", null)
        compare(log.rowCount(), 1000)
        // Oldest first: the first 5 of 1,005 are gone.
        compare(log.get(0).seq, 6)
        compare(log.get(0).topic, "jobs")
        verify(log.get(0).text.indexOf('"job_id":"j5"') >= 0, log.get(0).text)
        compare(log.get(998).topic, "job:j1")
        compare(log.get(998).kind, "event")
        compare(log.get(999).topic, "confirmations")
        compare(log.get(999).kind, "resync_required")
        verify(log.get(999).receivedMs > 0)
        compare(core.subscribed, ["*"], "its one subscription: every topic")

        // No image bytes: a preview event shows its format and size.
        const payload = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAAD0lEQVR4nGP4z8Dwn4EBAAj+Af9IxWaQAAAAAElFTkSuQmCC"
        core.emit("things", "event", {format: "png", data_b64: payload})
        const shown = log.get(999).text
        verify(shown.indexOf(payload) < 0, shown)
        verify(shown.indexOf("data_b64") < 0, shown)
        verify(shown.indexOf('"format":"png"') >= 0, shown)
        verify(shown.indexOf('"bytes":72') >= 0, shown)

        // At any depth (review M-8).
        core.emit("things", "event", {frames: [{format: "png", data_b64: payload}], at: {data_b64: payload}})
        const nested = log.get(999).text
        verify(nested.indexOf(payload) < 0, nested)
        verify(nested.indexOf("data_b64") < 0, nested)
        compare(nested.split('"bytes":72').length, 3, nested)

        // Bounded: a long event is cut.
        core.emit("things", "event", {text: "x".repeat(100000)})
        verify(log.get(999).text.length <= 2000, log.get(999).text.length)
        compare(log.rowCount(), 1000)
    }

    // How far the bound of 1,000 reaches while the log follows the newest. On a real test core with the fake ComfyUI, one
    // tiny job costs 10 rows on `jobs`; its `status` on `job:<id>` (the same summary) and its progress
    // cost none. So an early row outlasts a batch of 90, and is gone after one of 110.
    function test_about_100_jobs_fill_the_log() { // spec: APP-134
        const core = createTemporaryObject(fakeComponent, tc)
        const log = createTemporaryObject(logComponent, tc, {core: core})
        core.emit("diagnostics", "event", {kind: "error", code: "store.io", tool: "asset.get", at: "2026-10-30T10:00:00.000Z"})
        const jobs = (from, to) => {
            for (let i = from; i < to; ++i) {
                const id = "j_" + i
                for (let change = 0; change < 10; ++change) {
                    const job = {job_id: id, status: "running"}
                    core.emit("jobs", "event", {kind: "job", job: job})
                    core.emit("job:" + id, "event", {kind: "status", job: job})
                    core.emit("job:" + id, "event", {kind: "progress", value: change, max: 10})
                }
            }
        }
        jobs(0, 90)
        compare(log.rowCount(), 1 + 90 * 10, "10 rows a job")
        verify(log.get(0).text.indexOf("store.io") >= 0, "after 90 jobs the error is still there")
        jobs(90, 110)
        compare(log.rowCount(), 1000)
        verify(log.get(0).text.indexOf("store.io") < 0, "after 110 it has gone, as the panel says")
    }

    // What repeats state at a high rate is left out, whatever follows it; everything else stays.
    function test_heartbeats_stay_out() { // spec: APP-134
        const core = createTemporaryObject(fakeComponent, tc)
        const log = createTemporaryObject(logComponent, tc, {core: core})
        core.emit("diagnostics", "event", {kind: "error", code: "store.io", at: "2026-10-30T10:00:00Z"})
        for (let i = 0; i < 1000; ++i) {
            core.emit("telemetry", "event", {kind: "sample", snapshot: {ts: "2026-10-30T10:00:00Z"}})
            core.emit("job:j1", "event", {kind: "progress", value: i, max: 1000})
            core.emit("job:j1", "event", {kind: "status", job: {job_id: "j1", status: "running"}})
            core.emit("preview:j1", "event", {format: "png", data_b64: "AAAA"})
        }
        compare(log.rowCount(), 1, "1,000 of each push nothing out")
        verify(log.get(0).text.indexOf("store.io") >= 0)

        // The same topics' other events, and any topic's session marks.
        const kept = [["telemetry", "event", {kind: "alert", alert: {id: "a"}}],
                      ["telemetry", "event", {kind: "alert_cleared", id: "a"}],
                      ["telemetry", "resync_required", null],
                      ["telemetry", "snapshot", {ts: "2026-10-30T10:00:00Z"}],
                      ["jobs", "event", {kind: "job", job: {job_id: "j1", status: "failed"}}],
                      ["job:j1", "event", {kind: "retrying"}],
                      ["job:j1", "event", {kind: "watchdog"}],
                      ["job:j1", "resync_required", null],
                      ["preview:j1", "resync_required", null],
                      ["engines", "event", {kind: "status", engine: {engine: "comfyui"}}],
                      ["desktop", "event", {kind: "resumed", slept_from: "x", at: "y"}]]
        for (const [topic, kind, data] of kept)
            core.emit(topic, kind, data)
        compare(log.rowCount(), 1 + kept.length)
        // An event whose data doesn't read as a kind stays too.
        core.emit("telemetry", "event", "not an object")
        compare(log.rowCount(), 2 + kept.length)
    }

    // --- The history (QA-106) ---------------------------------------------------------------

    function historyCalls(core) {
        return core.calls.filter(c => c.name === "diagnostics.events")
    }

    function row(id, topic, seq, data) {
        return {id: id, at: "2026-12-19T10:00:0" + (id % 10) + ".000Z", topic: topic, seq: seq,
                kind: "event", data: data, v: 2}
    }

    // Answers the log's subscribe of every topic, and waits for its first history call.
    function started(core) {
        core.topicSubscribed("*")
        tryVerify(() => historyCalls(core).length === 1, 5000, "it asks for the history")
    }

    function shown(log) {
        const rows = []
        for (let i = 0; i < log.rowCount(); ++i)
            rows.push(log.get(i).topic + "#" + log.get(i).seq)
        return rows
    }

    // It follows every topic first, and reads the history only once that subscribe is answered;
    // then the page comes first and the live rows follow it in order, by seq, with no gap and no
    // repeat, those published between the subscribe and the answer included: what the page holds
    // already is dropped, what came after it follows.
    function test_history_first_then_live_rows_with_no_gap_or_repeat() { // spec: APP-134, QA-106
        const core = createTemporaryObject(fakeComponent, tc)
        const log = createTemporaryObject(logComponent, tc, {core: core})
        compare(core.subscribed, ["*"], "it follows every topic")
        wait(50)
        compare(historyCalls(core), [], "no history before the subscribe is answered")
        const live = (topic, seq, data) => core.coreEvent(topic, "event", seq, JSON.stringify(data))
        // Published after the subscribe took effect, before it was answered: shown at once.
        live("jobs", 2, {kind: "job", n: 2})
        core.topicSubscribed("*")
        tryVerify(() => historyCalls(core).length === 1, 5000, "it asks for the history")
        const asked = historyCalls(core)[0]
        compare(asked.args, {limit: 1000})
        verify(!log.loaded)

        // While the page is asked for, live events show at once.
        live("jobs", 3, {kind: "job", n: 3})       // published before the page was read: a repeat
        live("jobs", 4, {kind: "job", n: 4})       // after it
        live("engines", 1, {kind: "status", n: 1}) // a topic the page has no seq of
        compare(shown(log), ["jobs#2", "jobs#3", "jobs#4", "engines#1"])

        core.respond(asked.id, {status: "ok", structured: {
            events: [row(11, "jobs", 1, {kind: "job", n: 1}), row(12, "jobs", 2, {kind: "job", n: 2}),
                     row(13, "jobs", 3, {kind: "job", n: 3}),
                     row(14, "diagnostics", 1, {kind: "error", code: "store.io"})],
            seqs: {jobs: 3, diagnostics: 1}}})
        verify(log.loaded)
        compare(shown(log), ["jobs#1", "jobs#2", "jobs#3", "diagnostics#1", "jobs#4", "engines#1"])
        verify(log.get(2).text.indexOf('"n":3') >= 0, log.get(2).text)
        compare(log.get(0).kind, "event")
        compare(log.get(1).receivedMs, Date.parse("2026-12-19T10:00:02.000Z"), "a history row's time is when it was published")
        verify(!log.hasOlder, "a page that isn't full has nothing older")

        // Live again: at or below the page's seq is a repeat; above it follows, in order.
        live("jobs", 3, {kind: "job", n: 3})
        live("diagnostics", 1, {kind: "error", code: "store.io"})
        live("diagnostics", 2, {kind: "error", code: "store.io"})
        live("jobs", 5, {kind: "job", n: 5})
        compare(shown(log), ["jobs#1", "jobs#2", "jobs#3", "diagnostics#1", "jobs#4", "engines#1",
                             "diagnostics#2", "jobs#5"])

        // A second answer of the same subscribe asks nothing more.
        core.topicSubscribed("*")
        wait(50)
        compare(historyCalls(core).length, 1)
    }

    // A connection that comes back reads the history again (what came while it was away is in
    // the store); a log that goes stops following every topic.
    function test_a_reconnect_reads_the_history_again_and_the_log_leaves_with_its_subscription() { // spec: APP-134, QA-106
        const core = createTemporaryObject(fakeComponent, tc)
        let log = createTemporaryObject(logComponent, tc, {core: core})
        started(core)
        core.respond(historyCalls(core)[0].id, {status: "ok", structured: {
            events: [row(1, "jobs", 1, {kind: "job"})], seqs: {jobs: 1}}})
        core.connection = "reconnecting"
        wait(50)
        compare(historyCalls(core).length, 1, "nothing to read while it is away")
        core.connection = "ready"
        tryVerify(() => historyCalls(core).length === 2, 5000, "it reads again")
        core.respond(historyCalls(core)[1].id, {status: "ok", structured: {
            events: [row(1, "jobs", 1, {kind: "job"}), row(2, "jobs", 2, {kind: "job"})], seqs: {jobs: 2}}})
        compare(shown(log), ["jobs#1", "jobs#2"])
        log.destroy()
        tryVerify(() => core.subscriberCount("*") === 0, 5000, "it leaves every topic")
    }

    // A core restart's resync_required asks for the history again: the new core's seqs start again,
    // and the page it reads holds both cores' events.
    function test_a_core_restart_reads_the_history_again() { // spec: APP-134, QA-106
        const core = createTemporaryObject(fakeComponent, tc)
        const log = createTemporaryObject(logComponent, tc, {core: core})
        started(core)
        core.respond(historyCalls(core)[0].id, {status: "ok", structured: {
            events: [row(1, "jobs", 7, {kind: "job"})], seqs: {jobs: 7}}})
        compare(shown(log), ["jobs#7"])
        core.coreEvent("jobs", "resync_required", 0, "null")
        // The new core's first event, before the page is asked: not taken for a repeat.
        core.coreEvent("jobs", "event", 1, JSON.stringify({kind: "job", n: "new"}))
        compare(shown(log), ["jobs#7", "jobs#0", "jobs#1"])
        tryVerify(() => historyCalls(core).length === 2, 5000, "it asks again")
        verify(!log.loaded)
        core.respond(historyCalls(core)[1].id, {status: "ok", structured: {
            events: [row(1, "jobs", 7, {kind: "job"}), row(2, "jobs", 1, {kind: "job", n: "new"})],
            seqs: {jobs: 1}}})
        compare(shown(log), ["jobs#7", "jobs#1"])
        core.coreEvent("jobs", "event", 2, JSON.stringify({kind: "job"}))
        compare(shown(log), ["jobs#7", "jobs#1", "jobs#2"])
    }

    // A log of every topic only: a core restart reaches it as the session's reload mark on `*`
    // (seq 0), and asks for the history again.
    function test_a_core_restart_reaches_a_log_of_every_topic_by_its_mark() { // spec: APP-134, QA-106
        const core = createTemporaryObject(fakeComponent, tc)
        const log = createTemporaryObject(logComponent, tc, {core: core})
        started(core)
        core.respond(historyCalls(core)[0].id, {status: "ok", structured: {
            events: [row(1, "jobs", 7, {kind: "job"})], seqs: {jobs: 7}}})
        core.coreEvent("*", "resync_required", 0, "null")
        core.coreEvent("jobs", "event", 1, JSON.stringify({kind: "job", n: "new"}))
        compare(shown(log), ["jobs#7", "*#0", "jobs#1"])
        tryVerify(() => historyCalls(core).length === 2, 5000, "it asks again")
        core.respond(historyCalls(core)[1].id, {status: "ok", structured: {
            events: [row(1, "jobs", 7, {kind: "job"}), row(2, "jobs", 1, {kind: "job", n: "new"})],
            seqs: {jobs: 1}}})
        compare(shown(log), ["jobs#7", "jobs#1"])
    }

    // A connection that leaves `ready` lets go of the page's seqs: a new core's first events can
    // come before `ready` (and before any mark), and aren't taken for repeats; `ready` reads the
    // history again.
    function test_a_reconnect_drops_no_new_event_before_ready() { // spec: APP-134, QA-106
        const core = createTemporaryObject(fakeComponent, tc)
        const log = createTemporaryObject(logComponent, tc, {core: core})
        started(core)
        core.respond(historyCalls(core)[0].id, {status: "ok", structured: {
            events: [row(1, "jobs", 5, {kind: "job"})], seqs: {jobs: 5}}})
        core.connection = "reconnecting"
        core.coreEvent("jobs", "event", 1, JSON.stringify({kind: "job", n: "new"}))
        compare(shown(log), ["jobs#5", "jobs#1"])
        core.connection = "ready"
        tryVerify(() => historyCalls(core).length === 2, 5000, "it reads again")
        core.coreEvent("jobs", "event", 2, JSON.stringify({kind: "job", n: "newer"}))
        core.respond(historyCalls(core)[1].id, {status: "ok", structured: {
            events: [row(1, "jobs", 5, {kind: "job"}), row(2, "jobs", 1, {kind: "job", n: "new"})],
            seqs: {jobs: 1}}})
        compare(shown(log), ["jobs#5", "jobs#1", "jobs#2"])
    }

    // A page that large events ended early says `more`: what is older can still be read.
    function test_a_page_cut_short_has_older_rows() { // spec: APP-134, QA-106, ARCH-025
        const core = createTemporaryObject(fakeComponent, tc)
        const log = createTemporaryObject(logComponent, tc, {core: core})
        started(core)
        core.respond(historyCalls(core)[0].id, {status: "ok", structured: {
            events: [row(9, "jobs", 9, {kind: "job"})], more: true, seqs: {jobs: 9}}})
        verify(log.hasOlder)
        log.fetchOlder()
        core.respond(historyCalls(core)[1].id, {status: "ok", structured: {
            events: [row(8, "jobs", 8, {kind: "job"})], more: true}})
        verify(log.hasOlder)
        log.fetchOlder()
        core.respond(historyCalls(core)[2].id, {status: "ok", structured: {events: [row(7, "jobs", 7, {kind: "job"})]}})
        compare(log.rowCount(), 3)
        verify(!log.hasOlder)
    }

    // An event too large for an answer has its row, which says that its data was left out.
    function test_an_event_too_large_to_show_says_so() { // spec: ARCH-025, QA-106
        const core = createTemporaryObject(fakeComponent, tc)
        const log = createTemporaryObject(logComponent, tc, {core: core})
        started(core)
        core.respond(historyCalls(core)[0].id, {status: "ok", structured: {
            events: [Object.assign(row(9, "jobs", 9, null), {data_left_out: 4194000})], seqs: {jobs: 9}}})
        compare(log.rowCount(), 1)
        compare(log.get(0).topic, "jobs")
        verify(log.get(0).text.indexOf("4.0 MiB") >= 0, log.get(0).text)
        verify(log.get(0).text.indexOf("null") < 0, log.get(0).text)
    }

    // Older rows: a full first page has more before it; fetchOlder reads the page before the oldest
    // row held, by its id, and puts it first; a page that isn't full is the last.
    function test_older_rows_load_on_request() { // spec: APP-134, QA-106
        const core = createTemporaryObject(fakeComponent, tc)
        const log = createTemporaryObject(logComponent, tc, {core: core})
        started(core)
        const page = []
        for (let i = 0; i < 1000; ++i)
            page.push(row(1001 + i, "jobs", 101 + i, {kind: "job"}))
        core.respond(historyCalls(core)[0].id, {status: "ok", structured: {events: page, seqs: {jobs: 1100}}})
        compare(log.rowCount(), 1000)
        verify(log.hasOlder)
        log.fetchOlder()
        compare(historyCalls(core).length, 2)
        compare(historyCalls(core)[1].args, {before: 1001, limit: 200})
        const older = []
        for (let i = 0; i < 200; ++i)
            older.push(row(801 + i, "jobs", i + 1, {kind: "job"}))
        core.respond(historyCalls(core)[1].id, {status: "ok", structured: {events: older}})
        compare(log.rowCount(), 1200, "the older rows stay")
        compare(log.get(0).seq, 1)
        compare(log.get(200).seq, 101)
        verify(log.hasOlder)
        log.fetchOlder()
        compare(historyCalls(core)[2].args, {before: 801, limit: 200})
        core.respond(historyCalls(core)[2].id, {status: "ok", structured: {events: [row(5, "engines", 1, {kind: "status"})]}})
        compare(log.rowCount(), 1201)
        compare(log.get(0).topic, "engines")
        verify(!log.hasOlder, "nothing older")
        log.fetchOlder()
        compare(historyCalls(core).length, 3, "nothing more is asked")
        // A live row now pushes the oldest out, and the log reads it again on request.
        core.coreEvent("jobs", "event", 1101, JSON.stringify({kind: "job"}))
        compare(log.rowCount(), 1201)
        compare(log.get(0).seq, 1)
        verify(log.hasOlder)
        log.fetchOlder()
        compare(historyCalls(core)[3].args, {before: 801, limit: 200})
    }
    // A full log, its oldest row the jobs' seq 101.
    function fullLog(core) {
        const log = createTemporaryObject(logComponent, tc, {core: core})
        started(core)
        const page = []
        for (let i = 0; i < 1000; ++i)
            page.push(row(1001 + i, "jobs", 101 + i, {kind: "job"}))
        core.respond(historyCalls(core)[0].id, {status: "ok", structured: {events: page, seqs: {jobs: 1100}}})
        compare(log.rowCount(), 1000)
        return log
    }

    function seqsOf(log) {
        const seqs = []
        for (let i = 0; i < log.rowCount(); ++i)
            seqs.push(log.get(i).seq)
        return seqs
    }

    // Live rows that come while an older page is read push nothing out that the page then leaves
    // a gap after; a page that fails leaves the newest rows only, still with no gap.
    function test_live_rows_during_an_older_page_leave_no_gap() { // spec: APP-134, QA-106
        const core = createTemporaryObject(fakeComponent, tc)
        const log = fullLog(core)
        const live = (from, n) => {
            for (let i = 0; i < n; ++i)
                core.coreEvent("jobs", "event", from + i, JSON.stringify({kind: "job"}))
        }
        const run = (from, to) => Array.from({length: to - from + 1}, (_, i) => from + i)
        log.fetchOlder()
        live(1101, 3)
        core.respond(historyCalls(core)[1].id, {status: "error", error: {code: "state.unavailable", message: "Busy."}})
        compare(seqsOf(log), run(104, 1103), "the page failed")
        log.fetchOlder()
        compare(historyCalls(core)[2].args, {before: 1004, limit: 200})
        live(1104, 3)
        const older = []
        for (let i = 0; i < 200; ++i)
            older.push(row(804 + i, "jobs", i - 96, {kind: "job"}))
        core.respond(historyCalls(core)[2].id, {status: "ok", structured: {events: older}})
        compare(seqsOf(log), run(-96, 1106), "the page is in")
    }

    // A core that didn't answer for a while and then does is the same connection: its events came
    // or still come live, so the log keeps its rows, the older ones read back included, and reads
    // nothing again. A repeat stays out.
    function test_a_spell_of_not_answering_keeps_the_rows() { // spec: APP-134, APP-034
        const core = createTemporaryObject(fakeComponent, tc)
        const log = fullLog(core)
        log.fetchOlder()
        const older = []
        for (let i = 0; i < 200; ++i)
            older.push(row(801 + i, "jobs", i - 99, {kind: "job"}))
        core.respond(historyCalls(core)[1].id, {status: "ok", structured: {events: older}})
        compare(log.rowCount(), 1200)
        core.connection = "not_answering"
        core.connection = "ready"
        wait(50)
        verify(log.loaded)
        compare(historyCalls(core).length, 2, "nothing is read again")
        core.coreEvent("jobs", "event", 1100, JSON.stringify({kind: "job"}))
        compare(log.rowCount(), 1200, "a repeat")
        compare(log.get(0).seq, -99)
        // It went away after all: the history is read again.
        core.connection = "not_answering"
        core.connection = "reconnecting"
        core.connection = "ready"
        tryVerify(() => historyCalls(core).length === 3, 5000, "it reads again")
    }
}
