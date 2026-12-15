// bench_gui_stalls (label bench; APP-135): the whole shell under the fake feed: Jobs with 8 running
// jobs, each with a 512 x 512 JPEG preview and a progress event at 10 Hz (2 of the 8 previews are on
// screen at 1280 x 800; the others are fed and decoded), Hardware live with a telemetry sample a
// second, Home in front, and Diagnostics and Settings loaded behind their tabs (a docked panel's
// Loader never unloads). For MeasureS seconds it measures the GUI thread's 4 ms heartbeat lateness
// and the shell window's frame interval (BenchProbe, the runner's: a precise timer and
// `frameSwapped`).
//
// The events reach the shell as Core's do: through BenchPump, the runner's stand-in for the session's
// event pump, which runs the bridge's own event step (a preview's base64 and JPEG decode, inline) on a
// thread of its own and then signals each event on the GUI thread, in order. So the GUI thread does
// what it does in the app, and the decode's own cost is printed beside it (the Task 17 and 23 carry).
//
// What it can show: offscreen, Qt Quick renders with its software backend (the scene graph logs
// "Loading backend software", graphics API 1), not on the GPU. So this bench measures the CPU and the
// GUI thread only; under ComfyUI's load (Task 29 Step 4) the load reaches it only as CPU contention,
// never as a GPU stall, and there the idle reference below is measured under the load too, so the
// relative frame bound hides the load's effect on frames. Of its figures, the heartbeat p99 is the
// useful CPU and GUI-thread one. APP-135 (GUI-thread stalls under ComfyUI on a display) rests on spike
// 10's S0.6 for plan 4a, not on this bench.
//
// Pass: heartbeat lateness p99 under LIL_BUDGET_GUI_STALL_P99_MS (test-params.toml's
// gui_stall_p99_ms), and frame interval p99 under max(the budget, the idle p99 + half the budget,
// 8 ms at 16) (plan 4a ruling, 2026-11-01). The reason: offscreen there is no display, so the frame
// interval is the platform's own timer pace, not a vsync, and its idle p99 is already near 25 ms here
// with nothing to do; a flat 16 ms would fail whatever the app did. So the feed may add at most half
// the budget to the platform's own idle p99. The idle figures are measured first, with the same small
// animation running. The 4 ms heartbeat runs at about 100 Hz under the offscreen platform, and its
// idle lateness, printed first, is the timer's own floor.
//
// Then the grid flick (plan 4c Task 14): the feed stopped, the Asset browser brought to the front
// over 2,000 assets of 160 px tiles (each thumbnail answered ready with one PNG), and its grid
// scrolled at a fixed 167 assets a second (spike 13's S0.2 rate; Qt's own flick velocity is left as
// it is) for FlickS seconds, its pages answered as the view asks for them. Its pass is the Global
// Constraint's for a scroll (spike 13's S0.2): heartbeat lateness p99 under the budget. Its frame
// interval is printed, not bounded: every frame of a scroll repaints the whole grid, and offscreen
// the software renderer does that on the GUI thread, so the interval measures the renderer more than
// the app (S0.2's chosen setting had a frame interval p99 of 21.75 ms at 96 px with a lateness p99
// of 12.67 ms).
//
// Set LIL_BENCH_MEASURE_S to measure for longer (the run under ComfyUI's load, Task 29 Step 4).
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "../tests"
import "../tests/CoreShapes.js" as Shapes
import "../tests/ShellScene.js" as ShellScene

TestCase {
    id: tc
    name: "BenchGuiStalls"
    when: windowShown
    width: 200
    height: 100

    readonly property real budgetMs: Number(TestFiles.env("LIL_BUDGET_GUI_STALL_P99_MS"))
    readonly property int measureS: Number(TestFiles.env("LIL_BENCH_MEASURE_S")) || 30
    readonly property int jobCount: 8
    readonly property int flickS: Math.max(10, Math.round(measureS / 3))
    readonly property real flickAssetsPerS: 167
    // One of the spec tests' fixtures, every thumbnail of the flick.
    readonly property url pngUrl: Qt.resolvedUrl("../../../crates/lil-spec-tests/fixtures/sample-workspace/projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png")
    readonly property string pngFile: decodeURIComponent(pngUrl.toString().replace(/^file:\/\/\//, ""))

    Component {
        id: fakeComponent
        FakeCore {
            project: "sketchbook"
            workspace: ({id: "ws1", path: "D:/art/harbor"})
        }
    }

    Component {
        id: fakeSetupComponent
        QtObject {
            property bool busy: false
            property bool appMissing: false
            property string appPath
            signal finished(string reportJson)
            function run() { return false }
        }
    }

    Component {
        id: shellComponent
        ShellWindow {
            shim: QtObject {
                function activate(window, takeFocus) {}
            }
        }
    }

    // A 512 x 512 frame of 64 x 64 coloured cells, grabbed and saved as a JPEG (a noisy image, so
    // the file is as big as a real preview's, not a flat one's).
    Component {
        id: frameWindow
        Window {
            property alias grid: grid
            width: 512
            height: 512
            visible: true
            Grid {
                id: grid
                columns: 64
                property int seed: 0
                Repeater {
                    model: 64 * 64
                    Rectangle {
                        required property int index
                        // A hash of the cell and the seed: neighbouring cells differ, as noise does.
                        readonly property int h: ((index + 1) * 2654435761 + grid.seed * 40503) >>> 0
                        width: 8
                        height: 8
                        color: Qt.rgba((h & 255) / 255, ((h >>> 8) & 255) / 255, ((h >>> 16) & 255) / 255, 1)
                    }
                }
            }
        }
    }

    // Keeps frames coming at the platform's own pace, as the spike's scrolled list did.
    Component {
        id: spinner
        Rectangle {
            width: 2
            height: 2
            color: Theme.surface
            NumberAnimation on opacity { from: 0.2; to: 1; duration: 500; loops: Animation.Infinite }
        }
    }

    property var answered: ({})

    function framesB64() {
        const dir = TestFiles.newDir("frames")
        const w = createTemporaryObject(frameWindow, tc)
        const out = []
        for (let i = 0; i < 2; ++i) {
            w.grid.seed = i + 1
            waitForRendering(w.contentItem)
            const img = grabImage(w.contentItem)
            const path = dir + "/frame" + i + ".jpg"
            img.save(path)
            out.push(TestFiles.readBase64(path))
            verify(out[i].length > 30000, "a real frame: " + out[i].length + " base64 characters")
        }
        w.destroy()
        return out
    }

    function job(n) {
        return Shapes.job("j_00000000000000" + (10 + n), "running", {progress: {value: 0, max: 1000},
                                                                    started: new Date(Date.now() - 5000).toISOString()})
    }

    function test_the_shell_under_the_fake_feed_holds_the_gui_thread_to_a_frame() { // spec: APP-135
        verify(budgetMs > 0, "LIL_BUDGET_GUI_STALL_P99_MS is set (CMake passes test-params.toml's budgets)")
        const frames = framesB64()
        // Each frame's event text made once: in the app the bytes never reach JavaScript, so the
        // bench mustn't make 4 MB a second of garbage strings for the GUI thread to collect.
        const previewJson = frames.map(f => JSON.stringify({format: "jpeg", data_b64: f}))
        const core = fakeComponent.createObject(tc)
        const shell = shellComponent.createObject(tc, {core: core, stateDir: "", setup: fakeSetupComponent.createObject(tc)})
        shell.visible = true
        tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
        const jobs = []
        for (let n = 0; n < jobCount; ++n)
            jobs.push(job(n))
        const browserAssets = []
        for (let i = 0; i < 2000; ++i)
            browserAssets.push(Shapes.assetSummary("sketchbook", "asset_" + String(i).padStart(4, "0"),
                                                   {status: i % 3 === 0 ? "approved" : "in_review",
                                                    approved_version: i % 3 === 0 ? "1.0.0" : null,
                                                    runs_waiting: i % 3 === 0 ? 0 : 1, open_notes: i % 5 === 0 ? 2 : 0,
                                                    rating: i % 4, label: i % 2 === 0 ? "blue" : null}))
        const s = ShellScene.scene({jobs: jobs, desktop: Shapes.desktopSettings(), browserAssets: browserAssets,
                                    thumbFile: pngFile})
        // Every panel once in front, so each has loaded; then Home, Jobs and Hardware in front.
        for (const id of ["confirmations", "usage", "diagnostics", "settings", "home", "jobs", "hardware"]) {
            shell.docks[id].setAsCurrentTab()
            tryVerify(() => {
                ShellScene.answerOpen(core, answered, s)
                return shell.docks[id].content.visible && shell.docks[id].content.width > 0
            }, 5000, id + " is in front")
        }
        const panel = shell.docks.jobs.content
        tryVerify(() => {
            ShellScene.answerOpen(core, answered, s)
            return panel.liveView.count === jobCount
        }, 5000, "Jobs shows the running jobs")
        spinner.createObject(shell.contentItem)
        wait(500)
        ShellScene.answerOpen(core, answered, s)

        // What the bridge's step costs a frame by itself (the base64 and the JPEG decode, on the pump's
        // thread in the app), timed here on a job no row shows; its frame is dropped after.
        let t0 = BenchProbe.nowMs()
        for (let i = 0; i < 50; ++i)
            BridgeHook.event("preview:j_calibration", "event", JSON.stringify({format: "jpeg", data_b64: frames[i % 2]}))
        const decodeEach = (BenchProbe.nowMs() - t0) / 50
        BridgeHook.event("job:j_calibration", "event",
                         JSON.stringify({kind: "status", job: {job_id: "j_calibration", status: "succeeded"}}))

        // The idle frame interval, with only the animation.
        BenchProbe.start(shell)
        wait(3000)
        const idle = BenchProbe.stop()

        // The feed, through the pump: every 25 ms two jobs' progress and preview, so each job's at
        // 10 Hz; a telemetry sample a second. The GUI thread's time on each delivered event is counted.
        const cost = {progress: 0, preview: 0, telemetry: 0, answers: 0}
        const seqs = {}
        const deliver = (topic, kind, json, posted) => {
            seqs[topic] = (seqs[topic] || 0) + 1
            const t = BenchProbe.nowMs()
            core.coreEvent(topic, kind, seqs[topic], json)
            const spent = BenchProbe.nowMs() - t
            if (topic.startsWith("preview:"))
                cost.preview += spent
            else if (topic === "telemetry")
                cost.telemetry += spent
            else
                cost.progress += spent
        }
        BenchPump.delivered.connect(deliver)
        let tick = 0
        let sent = 0
        const feed = Qt.createQmlObject("import QtQuick; Timer { interval: 25; repeat: true }", tc)
        feed.triggered.connect(() => {
            for (let k = 0; k < 2; ++k) {
                const n = (tick * 2 + k) % jobCount
                const id = jobs[n].job_id
                BenchPump.post("job:" + id, "event", JSON.stringify({kind: "progress", value: (tick >> 2) % 1000, max: 1000}))
                BenchPump.post("preview:" + id, "event", previewJson[tick % 2])
                ++sent
            }
            if (tick % 40 === 0)
                BenchPump.post("telemetry", "event", JSON.stringify(Shapes.sample(Shapes.gpu({util_pct: 50 + tick % 40}))))
            const t = BenchProbe.nowMs()
            ShellScene.answerOpen(core, answered, s)
            cost.answers += BenchProbe.nowMs() - t
            ++tick
        })
        BenchProbe.start(shell)
        feed.start()
        wait(measureS * 1000)
        feed.stop()
        const load = BenchProbe.stop()
        feed.destroy()
        wait(200)
        BenchPump.delivered.disconnect(deliver)

        // The grid flick: the browser in front, its first page in, then a fixed scroll rate.
        const browser = shell.docks.browser
        browser.setAsCurrentTab()
        tryVerify(() => {
            ShellScene.answerOpen(core, answered, s)
            return browser.content && browser.content.visible && browser.content.grid.count >= 200
        }, 5000, "the browser is in front with its first page")
        const grid = browser.content.grid
        wait(500)
        ShellScene.answerOpen(core, answered, s)
        const pxPerMs = flickAssetsPerS / grid.columns * grid.cellHeight / 1000
        const y0 = grid.contentY
        let flickStart = 0
        let flickAnswers = 0
        const flick = Qt.createQmlObject("import QtQuick; Timer { interval: 8; repeat: true }", tc)
        flick.triggered.connect(() => {
            const t = BenchProbe.nowMs()
            ShellScene.answerOpen(core, answered, s)
            flickAnswers += BenchProbe.nowMs() - t
            const end = grid.originY + Math.max(0, grid.contentHeight - grid.height)
            grid.contentY = Math.min(end, y0 + (BenchProbe.nowMs() - flickStart) * pxPerMs)
        })
        BenchProbe.start(shell)
        flickStart = BenchProbe.nowMs()
        flick.start()
        wait(flickS * 1000)
        flick.stop()
        const flicked = BenchProbe.stop()
        flick.destroy()
        const passed = Math.floor((grid.contentY - y0) / grid.cellHeight) * grid.columns

        const ms = v => Number(v).toFixed(2)
        const frameBound = Math.max(budgetMs, idle.frames.p99 + budgetMs / 2)
        console.log("bench: gui stalls, idle: heartbeat lateness p99 " + ms(idle.lateness.p99) + " ms; frame interval p50 "
                    + ms(idle.frames.p50) + " ms, p99 " + ms(idle.frames.p99) + " ms over " + idle.frames.n + " frames")
        console.log("bench: gui stalls, " + measureS + " s of " + jobCount + " jobs at 10 Hz (" + sent
                    + " previews and progress events): heartbeat lateness p99 " + ms(load.lateness.p99) + " ms, max "
                    + ms(load.lateness.max) + " ms over " + load.lateness.n + " beats; frame interval p50 "
                    + ms(load.frames.p50) + " ms, p99 " + ms(load.frames.p99) + " ms, max " + ms(load.frames.max)
                    + " ms over " + load.frames.n + " frames (bounds " + budgetMs + " and " + ms(frameBound) + " ms)")
        console.log("bench: gui stalls, GUI-thread time on the delivered events: previews " + ms(cost.preview)
                    + " ms (" + ms(cost.preview / Math.max(1, sent)) + " ms each), progress " + ms(cost.progress) + " ms ("
                    + ms(cost.progress / Math.max(1, sent)) + " ms each), telemetry " + ms(cost.telemetry)
                    + " ms, the fake's answers " + ms(cost.answers) + " ms, of " + (measureS * 1000)
                    + " ms; on the pump's thread, the bridge's decode of a preview: " + ms(decodeEach) + " ms each ("
                    + ms(decodeEach * sent / (measureS * 10)) + " % of that thread)")
        // The 4 ms timer runs at about 100 Hz under the offscreen platform, which sets the
        // heartbeat's floor: its idle lateness is printed first.
        verify(load.lateness.n > measureS * 50, "the heartbeat ran: " + load.lateness.n + " beats")
        verify(load.frames.n > measureS * 10, "frames were drawn: " + load.frames.n)
        verify(load.lateness.p99 < budgetMs, "heartbeat lateness p99 " + ms(load.lateness.p99) + " ms, budget " + budgetMs)
        verify(load.frames.p99 < frameBound, "frame interval p99 " + ms(load.frames.p99) + " ms, bound " + ms(frameBound))
        verify(panel.rowFor(jobs[0].job_id).progressValue > 0, "the rows took the progress")
        console.log("bench: gui stalls, the grid flicked " + flickS + " s at " + flickAssetsPerS + " assets a second ("
                    + grid.columns + " columns of 160 px, " + passed + " assets passed, " + grid.count + " listed): heartbeat lateness p99 "
                    + ms(flicked.lateness.p99) + " ms, max " + ms(flicked.lateness.max) + " ms over " + flicked.lateness.n
                    + " beats; frame interval p50 " + ms(flicked.frames.p50) + " ms, p99 " + ms(flicked.frames.p99) + " ms, max "
                    + ms(flicked.frames.max) + " ms over " + flicked.frames.n + " frames; the fake's answers " + ms(flickAnswers) + " ms")
        verify(passed >= flickAssetsPerS * flickS * 0.9, "the grid scrolled: " + passed + " assets")
        verify(flicked.lateness.p99 < budgetMs, "flick: heartbeat lateness p99 " + ms(flicked.lateness.p99) + " ms, budget " + budgetMs)
        verify(flicked.frames.n > flickS * 10, "flick: frames were drawn: " + flicked.frames.n)
        shell.destroy()
        wait(100)
    }
}
