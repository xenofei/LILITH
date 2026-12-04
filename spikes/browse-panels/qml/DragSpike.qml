// S0.5 (P4c-R19): QDrag::exec from QML through the shim, while the app's stall watchdog runs.
//
// drag (a real window; only under the hands-off pop-up, which run-spike.ps1 shows itself): one drag
// per delay in `delays`. Driver plays the person's part with real input: onto the tile, press,
// move to the drop target, hover, release. It checks before each press that the cursor is on the
// tile and that this window is the one under the tile and under the drop target, and stops if the
// cursor leaves its path; a refusal or an abort ends the run early (`halted`, INCOMPLETE). After the
// drag starts it holds still for twice the delay plus 300 ms: Qt asks the payload for its data as
// the drag starts, on the GUI thread, and each ask blocks for the delay. The tile's press-and-move
// calls SpikeDrag.exec (QDrag::exec) once per drive, whose payload is a LazyUrlMime: retrieveData
// makes the file URL after `delay` ms. The drop target, in this process, reads the URLs (a drop
// onto another program is not covered).
// drag-selftest (offscreen): the same analysis with no drag: retrieveData asked directly. It never
// calls the driver, so it sends no input. It also checks the per-drive bookkeeping (makeLedger)
// with made-up event orders.
//
// The analysis: each watchdog event (gui_stall when a stall over 50 ms ends, gui_stall_stack while
// one passes 250 ms) against each drag's QDrag::exec span and each retrieveData span, all on the
// log bridge's clock; and the probe's 4 ms heartbeat's late beats in the same spans (did the GUI
// thread run Qt timers inside QDrag::exec?).
import QtQuick
import Lilith.UiKit
import SpikeProbe

Window {
    id: root

    required property string outPath
    required property bool selfTest
    required property string fileUrl
    required property var delays

    x: 120
    y: 120
    width: 900
    height: 420
    visible: true
    flags: selfTest ? Qt.Window : (Qt.Window | Qt.WindowStaysOnTopHint)
    color: Theme.bg
    title: "LILITH spike 13: drag"

    property int currentDelay: 0
    property var notes: []
    property bool ended: false
    function note(what, extra) {
        notes.push(Object.assign({what: what, at_ms: Probe.processMs(), delay_ms: currentDelay}, extra || {}))
    }

    // The per-drive bookkeeping: one QDrag::exec, one record and one index step per drive, whatever
    // order exec's return and the driver's outcome arrive in. `onComplete(last)` runs once per drive,
    // when both are in (or the driver's outcome alone, if no drag started); `last` is true when the
    // run is to end (all delays done, or halted).
    function makeLedger(delayList, onComplete) {
        const L = {index: 0, records: [], halted: "", cur: null}
        L.begin = function () {
            L.cur = {delay_ms: delayList[L.index], execs: 0, inExec: false, action: null, drive: null, done: false}
        }
        L.mayExec = function () { return L.cur !== null && !L.cur.done && L.cur.execs === 0 }
        L.execStarting = function () {
            L.cur.execs += 1
            L.cur.inExec = true
        }
        L.execReturned = function (action) {
            if (!L.cur || L.cur.done)
                return
            L.cur.inExec = false
            L.cur.action = action
            L.tryComplete()
        }
        L.driveFinished = function (result) {
            if (!L.cur || L.cur.done)
                return
            L.cur.drive = result
            if (result !== "done")
                L.halted = result
            L.tryComplete()
        }
        L.tryComplete = function () {
            const c = L.cur
            if (!c || c.done || c.drive === null || c.inExec)
                return
            c.done = true
            L.records.push({delay_ms: c.delay_ms, action: c.action === null ? "no drag started" : c.action,
                            drive: c.drive, execs: c.execs})
            L.index += 1
            onComplete(L.halted !== "" || L.index >= delayList.length)
        }
        return L
    }

    property var ledger: null   // made once in Component.onCompleted

    Rectangle {
        id: tile
        x: 60
        y: 110
        width: 200
        height: 200
        radius: Theme.radius
        color: Theme.surfaceRaised
        border.color: Theme.accent
        Text {
            anchors.centerIn: parent
            text: "Spike tile"
            color: Theme.text
            font.pixelSize: Theme.fontSize
        }
        MouseArea {
            id: press
            anchors.fill: parent
            property point at
            onPressed: mouse => {
                at = Qt.point(mouse.x, mouse.y)
                root.note("pressed")
            }
            // OLE takes the release, so after QDrag::exec returns the area still counts itself
            // pressed and the next move would start a second drag: the ledger allows one per drive.
            onPositionChanged: mouse => {
                if (!pressed || !root.ledger || !root.ledger.mayExec() || Math.hypot(mouse.x - at.x, mouse.y - at.y) <= Qt.styleHints.startDragDistance)
                    return
                root.note("exec_called")
                root.ledger.execStarting()
                const action = SpikeDrag.exec(tile, root.fileUrl, root.currentDelay)
                root.note("exec_returned", {action: action})
                root.ledger.execReturned(action)
            }
        }
    }

    DropArea {
        id: target
        x: 560
        y: 60
        width: 300
        height: 300
        keys: ["text/uri-list"]
        onEntered: root.note("entered")
        onDropped: drop => {
            const t = Probe.processMs()
            const urls = drop.urls
            root.note("dropped", {urls: urls.length, read_ms: Probe.processMs() - t})
            drop.accept(Qt.CopyAction)
        }
        Rectangle {
            anchors.fill: parent
            radius: Theme.radius
            color: target.containsDrag ? Theme.surfaceRaised : Theme.surface
            border.color: Theme.textMuted
        }
        Text {
            anchors.centerIn: parent
            text: "Drop target"
            color: Theme.text
            font.pixelSize: Theme.fontSize
        }
    }

    Timer {
        id: later
        property var fn: null
        onTriggered: {
            const f = fn
            fn = null
            if (f)
                f()
        }
    }
    function after(ms, fn) {
        later.fn = fn
        later.interval = Math.max(1, ms)
        later.restart()
    }

    // A drag that has not ended within 12 s: cancelled, then released (QDrag::cancel(), Escape only
    // into this window, then the button up only for the driver's own press). The record is left to
    // the ledger; the hard limit ends the run if nothing comes.
    Timer {
        id: stuck
        interval: 12000
        onTriggered: {
            Driver.releaseNow()
            root.note("stuck")
        }
    }

    Connections {
        target: Driver
        function onFinished(result) {
            root.note("drive_finished", {result: result})
            root.ledger.driveFinished(result)
        }
    }

    // After the drag starts the driver holds still while Qt asks the payload for its data: twice
    // (seen in the first run), each blocking for the delay, plus 300 ms.
    function startWaitFor(delay) { return 2 * delay + 300 }

    function nextDrag() {
        if (ledger.halted || ledger.index >= delays.length)
            return finish()
        ledger.begin()
        currentDelay = ledger.cur.delay_ms
        const from = tile.mapToItem(root.contentItem, tile.width / 2, tile.height / 2)
        const to = target.mapToItem(root.contentItem, target.width / 2, target.height / 2)
        const started = Driver.drive(root, from, to, 400, startWaitFor(currentDelay))
        note("drive", {started: started, start_wait_ms: startWaitFor(currentDelay)})
        if (!started) {
            ledger.halted = "not started (a drive running, the button already down, or the hard limit reached)"
            return finish()
        }
        stuck.restart()
    }

    property var selfTestDrags: []
    property int selfTestIndex: 0
    function selfTestNext() {
        if (selfTestIndex >= delays.length)
            return after(300, finish)
        currentDelay = delays[selfTestIndex]
        after(400, () => {
            const n = SpikeDrag.retrieveDirect(root.fileUrl, currentDelay)
            selfTestDrags.push({delay_ms: currentDelay, action: "direct", urls: n})
            ++selfTestIndex
            selfTestNext()
        })
    }

    // The ledger with made-up event orders (no input, no drag): one record and one index step per
    // drive, a second exec refused, either arrival order, an abort inside exec, no drag started.
    function ledgerCheck() {
        const cases = []
        const check = (name, run, expect) => {
            const ends = []
            const L = makeLedger([0, 50, 500], last => ends.push(last))
            run(L)
            const got = {index: L.index, actions: L.records.map(r => r.action), execs: L.records.map(r => r.execs),
                         ends: ends, halted: L.halted}
            cases.push({name: name, ok: JSON.stringify(got) === JSON.stringify(expect), got: got, expected: expect})
        }
        check("exec returns, a second exec is refused, then the drive ends", L => {
            L.begin(); const first = L.mayExec(); L.execStarting(); L.execReturned("copy")
            if (!L.mayExec() && first) L.driveFinished("done")
        }, {index: 1, actions: ["copy"], execs: [1], ends: [false], halted: ""})
        check("the drive ends before exec returns", L => {
            L.begin(); L.execStarting(); L.driveFinished("done"); L.execReturned("ignore")
        }, {index: 1, actions: ["ignore"], execs: [1], ends: [false], halted: ""})
        check("no drag started", L => {
            L.begin(); L.driveFinished("done")
        }, {index: 1, actions: ["no drag started"], execs: [0], ends: [false], halted: ""})
        check("an abort inside exec ends the run once exec returns", L => {
            L.begin(); L.execStarting(); L.driveFinished("aborted: x"); L.execReturned("ignore"); L.execReturned("ignore")
        }, {index: 1, actions: ["ignore"], execs: [1], ends: [true], halted: "aborted: x"})
        check("three drives, the last ends the run; late events are ignored", L => {
            for (let k = 0; k < 3; ++k) { L.begin(); L.execStarting(); L.execReturned("copy"); L.driveFinished("done"); L.driveFinished("done") }
        }, {index: 3, actions: ["copy", "copy", "copy"], execs: [1, 1, 1], ends: [false, false, true], halted: ""})
        return {ok: cases.every(c => c.ok), cases: cases}
    }

    function overlaps(a0, a1, b0, b1) { return a0 < b1 && b0 < a1 }

    function finish() {
        if (ended)
            return
        ended = true
        later.stop()
        stuck.stop()
        const windowInfo = Driver.windowInfo(root)
        Driver.restoreCursor()
        const lines = Probe.logLines()
        const lateBeats = Probe.lateBeats()
        Probe.stopBeat()
        // A gui_stall is logged when the beat after it runs: it spans [t - ms - 20, t] (the 20 ms
        // beat plus its lateness). A gui_stall_stack is logged while the stall passes 250 ms.
        const stalls = lines.filter(l => l.event === "gui_stall").map(l => ({from: l.t_ms - l.ms - 20, to: l.t_ms, ms: l.ms}))
        const stacks = lines.filter(l => l.event === "gui_stall_stack").map(l => ({at: l.t_ms, ms: l.ms, frames: l.frames}))
        const execs = SpikeDrag.execs()
        const retrievals = SpikeDrag.retrievals()
        // A late beat [at - late - 4, at] overlaps a span.
        const beatIn = (b, x) => b.at_ms - b.late_ms - 4 < x.end_ms && b.at_ms > x.start_ms
        const per = delays.map(d => {
            const ex = execs.filter(e => e.delay_ms === d)
            const rs = retrievals.filter(r => r.delay_ms === d)
            const inExec = s => ex.some(e => overlaps(s.from, s.to, e.start_ms, e.end_ms))
            const inRetrieve = s => rs.some(r => overlaps(s.from, s.to, r.start_ms, r.end_ms))
            return {
                delay_ms: d,
                // Per exec: its length and the longest late beat inside it.
                execs: ex.map(e => ({ms: e.end_ms - e.start_ms, action: e.action,
                                     longest_late_beat_ms: Math.max(0, ...lateBeats.filter(b => beatIn(b, e)).map(b => b.late_ms)),
                                     retrieve_ms_inside: rs.filter(r => r.start_ms >= e.start_ms && r.end_ms <= e.end_ms)
                                                           .reduce((s, r) => s + (r.end_ms - r.start_ms), 0)})),
                retrievals: rs.map(r => ({mime: r.mime, type: r.type, ms: r.end_ms - r.start_ms, at_ms: r.start_ms,
                                          thread_is_gui: r.thread_is_gui,
                                          inside_exec: ex.some(e => r.start_ms >= e.start_ms && r.end_ms <= e.end_ms)})),
                watchdog_stalls_in_exec: stalls.filter(inExec).map(s => s.ms),
                watchdog_stalls_in_retrieve: stalls.filter(inRetrieve).map(s => s.ms),
                watchdog_stacks_in_exec: stacks.filter(s => ex.some(e => s.at >= e.start_ms && s.at <= e.end_ms)).length,
                watchdog_stacks_in_retrieve: stacks.filter(s => rs.some(r => s.at >= r.start_ms && s.at <= r.end_ms + 30)).length,
                late_beats_in_exec: lateBeats.filter(b => ex.some(e => beatIn(b, e))).map(b => b.late_ms),
                max_late_beat_in_exec_ms: Math.max(0, ...lateBeats.filter(b => ex.some(e => beatIn(b, e))).map(b => b.late_ms)),
                late_beats_in_retrieve: lateBeats.filter(b => rs.some(r => beatIn(b, r))).map(b => b.late_ms),
                entered: notes.some(n => n.what === "entered" && n.delay_ms === d),
                dropped: notes.some(n => n.what === "dropped" && n.delay_ms === d)
            }
        })
        const anyExec = per.filter(p => p.execs.length > 0)
        const zero = per.find(p => p.delay_ms === 0 && p.execs.length > 0)
        const out = {
            mode: selfTest ? "drag-selftest" : "drag",
            platform: Probe.platformName(),
            dpr: root.screen ? root.screen.devicePixelRatio : 0,
            window: windowInfo,
            delays: delays,
            start_wait_ms: delays.map(d => ({delay_ms: d, ms: startWaitFor(d)})),
            per_delay: per,
            drags: selfTest ? selfTestDrags : ledger.records,
            notes: notes,
            stalls_all: stalls,
            stacks_all: stacks.length,
            answer: {
                halted: selfTest ? "" : ledger.halted,
                drags_run: anyExec.length,
                execs_per_drag: anyExec.map(p => ({delay_ms: p.delay_ms, execs: p.execs.length})),
                drops_received: per.filter(p => p.dropped).length,
                watchdog_fires_during_exec_at_delay_0: zero ? zero.watchdog_stalls_in_exec.length > 0 : null,
                watchdog_fires_during_exec_any: anyExec.length ? anyExec.some(p => p.watchdog_stalls_in_exec.length > 0) : null,
                watchdog_fires_during_retrieve: per.map(p => ({delay_ms: p.delay_ms, fired: p.watchdog_stalls_in_retrieve.length > 0})),
                // With no delay (retrieveData takes no time), did the GUI thread run no Qt timer for
                // most of QDrag::exec: its longest late beat inside the exec covers at least 80 % of
                // it? At the other delays retrieveData's own blocking would answer for it.
                qt_timers_blocked_in_exec_at_delay_0: zero ? zero.execs.some(e => e.longest_late_beat_ms >= 0.8 * e.ms) : null,
                exec_at_delay_0: zero ? zero.execs.map(e => ({ms: e.ms, longest_late_beat_ms: e.longest_late_beat_ms})) : null
            }
        }
        if (selfTest)
            out.ledger_check = ledgerCheck()
        Probe.writeText(root.outPath, JSON.stringify(out, null, 1))
        Probe.quit(0)
    }

    Component.onCompleted: {
        ledger = makeLedger(delays, last => {
            stuck.stop()
            if (last)
                return finish()
            after(1000, nextDrag)
        })
        Probe.startBeat(root)
        if (selfTest)
            return after(500, selfTestNext)
        // Give the window time to show and settle (no person needed), then drive.
        after(1500, () => {
            root.requestActivate()
            root.raise()
            after(500, nextDrag)
        })
    }
}
