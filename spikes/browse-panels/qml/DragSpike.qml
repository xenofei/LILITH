// S0.5 (P4c-R19): QDrag::exec from QML through the shim, while the app's stall watchdog runs.
//
// drag (a real window; only under the hands-off pop-up, which run-spike.ps1 shows itself): one drag
// per delay in `delays`. Driver plays the person's part with real input: onto the tile, press,
// move to the drop target, hover, release. It checks before each press that the cursor is on the
// tile and that this window is the one under the tile and under the drop target, and stops if the
// cursor leaves its path; a refusal or an abort ends the run early (`halted`, INCOMPLETE). The
// tile's press-and-move calls SpikeDrag.exec (QDrag::exec), whose payload is a LazyUrlMime:
// retrieveData makes the file URL after `delay` ms. The drop target, in this process, reads the
// URLs (a drop onto another program is not covered).
// drag-selftest (offscreen): the same analysis with no drag: retrieveData asked directly. It never
// calls the driver, so it sends no input.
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
    property var drags: []
    property var notes: []
    // Why the run stopped early (the driver refused a press or aborted a drag); empty if it didn't.
    property string halted: ""
    property bool inExec: false
    property bool execThisDrag: false
    property bool ended: false
    function note(what, extra) {
        notes.push(Object.assign({what: what, at_ms: Probe.processMs(), delay_ms: currentDelay}, extra || {}))
    }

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
            property bool dragging: false
            onPressed: mouse => {
                at = Qt.point(mouse.x, mouse.y)
                root.note("pressed")
            }
            onPositionChanged: mouse => {
                if (!pressed || dragging || Math.hypot(mouse.x - at.x, mouse.y - at.y) <= Qt.styleHints.startDragDistance)
                    return
                dragging = true
                root.note("exec_called")
                root.execThisDrag = true
                root.inExec = true
                const action = SpikeDrag.exec(tile, root.fileUrl, root.currentDelay)
                root.inExec = false
                dragging = false
                root.dragEnded(action)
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

    // A drag that has not ended within 12 s: released (only the driver's own press; Escape only into
    // this window). The record is left to QDrag::exec's return, or to the driver's outcome below;
    // the hard limit ends the run if neither comes.
    Timer {
        id: stuck
        interval: 12000
        onTriggered: {
            Driver.releaseNow()
            root.note("stuck")
        }
    }

    // The driver's outcome of each drive. A refusal or an abort ends the whole run (INCOMPLETE); a
    // drive that pressed but started no drag is recorded here; otherwise exec's return records it.
    Connections {
        target: Driver
        function onFinished(result) {
            root.note("drive_finished", {result: result})
            if (result !== "done") {
                root.halted = result
                stuck.stop()
                if (!root.inExec)
                    root.finish()
                return  // inside exec: dragEnded finishes once exec returns
            }
            if (!root.execThisDrag && !root.inExec) {
                stuck.stop()
                root.drags.push({delay_ms: root.currentDelay, action: "no drag started"})
                ++root.index
                root.after(1000, root.nextDrag)
            }
        }
    }

    property int index: 0
    function nextDrag() {
        if (halted || index >= delays.length)
            return finish()
        currentDelay = delays[index]
        execThisDrag = false
        const from = tile.mapToItem(root.contentItem, tile.width / 2, tile.height / 2)
        const to = target.mapToItem(root.contentItem, target.width / 2, target.height / 2)
        const started = Driver.drive(root, from, to, 400)
        note("drive", {started: started})
        if (!started) {
            halted = "not started (a drive running, the button already down, or the hard limit reached)"
            return finish()
        }
        stuck.restart()
    }
    function dragEnded(action) {
        stuck.stop()
        drags.push({delay_ms: currentDelay, action: action})
        ++index
        if (halted)
            return finish()
        after(1000, nextDrag)
    }

    function selfTestNext() {
        if (index >= delays.length)
            return after(300, finish)
        currentDelay = delays[index]
        after(400, () => {
            const n = SpikeDrag.retrieveDirect(root.fileUrl, currentDelay)
            drags.push({delay_ms: currentDelay, action: "direct", urls: n})
            ++index
            selfTestNext()
        })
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
        const per = delays.map(d => {
            const ex = execs.filter(e => e.delay_ms === d)
            const rs = retrievals.filter(r => r.delay_ms === d)
            const inExec = s => ex.some(e => overlaps(s.from, s.to, e.start_ms, e.end_ms))
            const inRetrieve = s => rs.some(r => overlaps(s.from, s.to, r.start_ms, r.end_ms))
            const beatIn = (b, spans) => spans.some(x => b.at_ms - b.late_ms - 4 < x.end_ms && b.at_ms > x.start_ms)
            return {
                delay_ms: d,
                execs: ex.map(e => ({ms: e.end_ms - e.start_ms, action: e.action})),
                retrievals: rs.map(r => ({mime: r.mime, type: r.type, ms: r.end_ms - r.start_ms,
                                          thread_is_gui: r.thread_is_gui,
                                          inside_exec: ex.some(e => r.start_ms >= e.start_ms && r.end_ms <= e.end_ms)})),
                watchdog_stalls_in_exec: stalls.filter(inExec).map(s => s.ms),
                watchdog_stalls_in_retrieve: stalls.filter(inRetrieve).map(s => s.ms),
                watchdog_stacks_in_exec: stacks.filter(s => ex.some(e => s.at >= e.start_ms && s.at <= e.end_ms)).length,
                watchdog_stacks_in_retrieve: stacks.filter(s => rs.some(r => s.at >= r.start_ms && s.at <= r.end_ms + 30)).length,
                late_beats_in_exec: lateBeats.filter(b => beatIn(b, ex)).map(b => b.late_ms),
                max_late_beat_in_exec_ms: Math.max(0, ...lateBeats.filter(b => beatIn(b, ex)).map(b => b.late_ms)),
                late_beats_in_retrieve: lateBeats.filter(b => beatIn(b, rs)).map(b => b.late_ms),
                dropped: notes.some(n => n.what === "dropped" && n.delay_ms === d)
            }
        })
        const anyExec = per.filter(p => p.execs.length > 0)
        const out = {
            mode: selfTest ? "drag-selftest" : "drag",
            platform: Probe.platformName(),
            dpr: root.screen ? root.screen.devicePixelRatio : 0,
            window: windowInfo,
            delays: delays,
            per_delay: per,
            drags: drags,
            notes: notes,
            stalls_all: stalls,
            stacks_all: stacks.length,
            answer: {
                halted: halted,
                drags_run: anyExec.length,
                drops_received: per.filter(p => p.dropped).length,
                watchdog_fires_during_exec_at_delay_0: per.length > 0 && per[0].execs.length > 0
                                                         ? per[0].watchdog_stalls_in_exec.length > 0 : null,
                watchdog_fires_during_exec_any: anyExec.length ? anyExec.some(p => p.watchdog_stalls_in_exec.length > 0) : null,
                watchdog_fires_during_retrieve: per.map(p => ({delay_ms: p.delay_ms, fired: p.watchdog_stalls_in_retrieve.length > 0})),
                // The GUI thread ran no Qt timer for most of a drag: its longest late beat in the
                // drag covers at least 80 % of QDrag::exec.
                qt_timers_blocked_in_exec: anyExec.length ? anyExec.some(p => p.execs.some(e => p.max_late_beat_in_exec_ms >= 0.8 * e.ms)) : null
            }
        }
        Probe.writeText(root.outPath, JSON.stringify(out, null, 1))
        Probe.quit(0)
    }

    Component.onCompleted: {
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
