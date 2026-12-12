// bench_browser_first_page (label bench; APP-138, P4c-R23): the Asset browser's first page. From the
// moment a source of 10,000 assets is chosen to the frame in which the first page's tiles (200 rows,
// those in view made) show with their names and badges, not counting the wait for the core's answer
// (canned pages), thumbnails already in the cache, offscreen; p95 of 20 runs (the probe's rule: the
// sample at index floor(0.95 n), so the slowest of 20).
//
// BrowserPanel alone fills the 1280 x 800 offscreen screen, at the smallest tile size (96 px), and
// fails when its p95 reaches LIL_BUDGET_ASSET_BROWSER_FIRST_PAGE_10000_MS (test-params.toml's
// asset_browser_first_page_10000_ms; the owner's decision). It also prints, ungated, the p95 at the
// default tile size (160 px) and with 200 tiles in view (a window 20 tiles wide and 10 high).
//
// A run: the project is set to none (the list empties), a few frames pass, then the clock starts and
// the project is chosen. FakeCore's calls are answered on the next turn of the event loop
// (Qt.callLater; the code under test sees an answer only after its call has returned, as with Core),
// and the first page's wait from its call to its answer is taken off the run's time. The facets read
// is answered the same way and its cost counts, and so are the source list's reads (5 projects, 10
// collections of which 2 are saved searches, and 3 new Inbox entries; they land in the untimed run,
// so the list is drawn as in the app). Each answer's JSON text is made once, before the
// timed runs, and signalled as Core signals it (FakeCore's callFinished), so the fake's own work (its
// filter over 10,000 assets, its facet counts, its JSON) is not the app's time. The run ends at the first `frameSwapped` after which
// every tile in view exists with its name and badges drawn (AssetTile.shownReady). One untimed run
// first fills the thumbnail cache (every thumbnail answered ready with one PNG). The JavaScript heap is
// collected between runs, before the clock starts.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "../tests"
import "../tests/CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "BenchBrowserFirstPage"
    when: windowShown
    width: 200
    height: 100

    readonly property real budgetMs: Number(TestFiles.env("LIL_BUDGET_ASSET_BROWSER_FIRST_PAGE_10000_MS"))
    readonly property int runs: 20
    readonly property int assetCount: 10000
    // One of the spec tests' fixtures, as tst_thumb_image's thumbnails.
    readonly property url pngUrl: Qt.resolvedUrl("../../../crates/lil-spec-tests/fixtures/sample-workspace/projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png")
    readonly property string pngFile: decodeURIComponent(pngUrl.toString().replace(/^file:\/\/\//, ""))

    Component {
        id: fakeComponent
        FakeCore {
            project: ""
            workspace: ({id: "ws1", path: "D:/art/harbor"})
        }
    }

    Component {
        id: hostComponent
        Window {
            id: host
            required property var core
            property int tilePx: 96
            readonly property alias panel: panel
            visible: true
            color: Theme.bg

            BrowserPanel {
                id: panel
                anchors.fill: parent
                core: host.core
                title: "Asset browser"
                shown: true
                tilePx: host.tilePx
            }
        }
    }

    // At each frame of the measured window: (frame time) => nothing.
    property var onFrame: null
    // The calls answered, by id; the first page's call and answer times of the run.
    property var answered: ({})
    property var pageWait: null

    Connections {
        id: frames
        target: null
        function onFrameSwapped() {
            if (tc.onFrame)
                tc.onFrame(BenchProbe.nowMs())
        }
    }

    function percentile(values, q) {
        const v = values.slice().sort((a, b) => a - b)
        return v.length ? v[Math.min(v.length - 1, Math.floor(q * v.length))] : 0
    }

    // 10,000 assets of project p, with the badges real tiles carry spread among them.
    function assets() {
        const statuses = ["draft", "candidate", "in_review", "approved", "stale", "blocked", "in_progress"]
        const list = []
        for (let i = 0; i < assetCount; ++i) {
            const status = statuses[i % statuses.length]
            list.push(Shapes.assetSummary("p", "asset_" + String(i).padStart(5, "0"), {
                status: status,
                approved_version: status === "approved" || i % 5 === 0 ? "1." + (i % 9) + ".0" : null,
                runs_waiting: status === "in_review" ? 2 : 0,
                open_notes: i % 6 === 0 ? 3 : 0,
                rating: i % 4,
                label: i % 3 === 0 ? "green" : null,
                working_doc: i % 8 === 0,
                external: i % 9 === 0,
                needs_repair: i % 17 === 0
            }))
        }
        return list
    }

    // Each answer's JSON text, by the call's arguments.
    property var answerText: ({})

    // The source list's reads, answered as Core signals them (the JSON text, made once).
    readonly property var listText: {
        const text = outcome => {
            const out = Object.assign({}, outcome)
            delete out.status
            return JSON.stringify(out)
        }
        const projects = ["p", "q", "r", "s", "t"].map(slug => ({project: slug, name: "Project " + slug, status: "active",
                                                                 assets: slug === "p" ? assetCount : 40}))
        const id = i => "11111111-2222-4333-8444-" + String(i).padStart(12, "0")
        const collections = [Shapes.quickCollection()]
        for (let i = 1; i <= 7; ++i)
            collections.push(Shapes.collection(id(i), "Collection " + i, ["p/asset_0000" + i]))
        collections.push(Shapes.savedSearch(id(8), "Approved", {status: ["approved"], project: "p"}))
        collections.push(Shapes.savedSearch(id(9), "Old ones", {deprecated: "show"}))
        const entries = [1, 2, 3].map(i => Shapes.inboxEntry("imp_" + i, "render_" + i + ".png"))
        return {"projects.list": text(Shapes.projectsList(projects)),
                "collections.list": text(Shapes.collectionsList(collections)),
                "inbox.list": text(Shapes.inboxPage(entries, null))}
    }

    // Answers the open calls on the next turn: the source list's reads, the pages over `all`, the
    // thumbnails ready.
    function answerSoon(core, all) {
        for (const c of core.calls) {
            if (answered[c.id] || !(c.name in listText))
                continue
            answered[c.id] = true
            const text = listText[c.name]
            Qt.callLater(() => {
                delete core._open[c.id]
                core.callFinished(c.id, text)
            })
        }
        for (const c of core.calls) {
            if (answered[c.id] || c.name !== "assets.query")
                continue
            answered[c.id] = true
            const asked = BenchProbe.nowMs()
            const first = !c.args.cursor && c.args.limit !== 1
            const key = JSON.stringify(c.args)
            if (!(key in answerText)) {
                const out = Object.assign({}, core.assetsQueryAnswer(c.args, all))
                delete out.status
                answerText[key] = JSON.stringify(out)
            }
            const text = answerText[key]
            Qt.callLater(() => {
                const at = BenchProbe.nowMs()
                if (first && pageWait === null)
                    pageWait = at - asked
                // FakeCore.respond's ok path, with the text made before.
                delete core._open[c.id]
                core.callFinished(c.id, text)
            })
        }
        const views = {}
        let any = false
        for (const c of core.calls) {
            if (answered[c.id] || c.name !== "app/thumbs.request")
                continue
            answered[c.id] = true
            for (const i of c.args.items || []) {
                views[i.path] = {state: "ready", sha256: i.sha256 || "a".repeat(64), file: pngFile}
                any = true
            }
        }
        if (any)
            Qt.callLater(() => core.answerThumbs(views))
    }

    // The rows in view, [first, last], and whether each has its tile with name and badges.
    function inView(panel) {
        const g = panel.grid
        const firstRow = Math.max(0, Math.floor(g.contentY / g.cellHeight))
        const lastRow = Math.ceil((g.contentY + g.height) / g.cellHeight) - 1
        const first = firstRow * g.columns
        const last = Math.min(g.count - 1, (lastRow + 1) * g.columns - 1)
        return [first, last]
    }

    function allShown(panel) {
        const g = panel.grid
        if (g.count < Math.min(200, assetCount))
            return false
        const [first, last] = inView(panel)
        for (let i = first; i <= last; ++i) {
            const t = g.itemAtIndex(i)
            if (!t || !t.shownReady)
                return false
        }
        return true
    }

    // One window of `w` x `h` at `tilePx` (with `rows`, its height made to fit that many rows of
    // tiles in the grid): an untimed run, then `runs` timed. {times, inView}.
    function measure(tilePx, w, h, rows) {
        const core = fakeComponent.createObject(tc)
        Thumbs.core = core
        const all = assets()
        answered = {}
        answerText = {}
        const answerAll = () => answerSoon(core, all)
        core.callsChanged.connect(answerAll)
        const host = hostComponent.createObject(tc, {core: core, tilePx: tilePx, width: w, height: h})
        frames.target = host
        tryVerify(() => host.panel.grid.width > 0, 5000, "laid out")
        const panel = host.panel
        tryVerify(() => panel.sources.projectsRead && panel.sources.collectionsRead && panel.sources.inboxCount === 3, 5000,
                  "the source list is read")
        if (rows) {
            host.height += rows * panel.grid.cellHeight - panel.grid.height
            tryVerify(() => Math.abs(panel.grid.height - rows * panel.grid.cellHeight) < 1, 5000, "the grid holds " + rows + " rows")
        }
        const times = []
        let shownTiles = 0
        for (let run = -1; run < runs; ++run) {
            core.project = ""
            tryVerify(() => panel.grid.count === 0, 5000, "the list is empty")
            // The harness's own garbage (10,000 assets, the answers' text) collected before the
            // clock starts, so a collection of it doesn't land in a run.
            gc()
            wait(run < 0 ? 50 : 120)
            pageWait = null
            let done = -1
            onFrame = at => {
                if (done < 0 && allShown(panel))
                    done = at
            }
            const t0 = BenchProbe.nowMs()
            core.project = "p"
            tryVerify(() => done >= 0, 5000, "the first page is shown")
            onFrame = null
            verify(pageWait !== null, "the first page was answered")
            const [first, last] = inView(panel)
            shownTiles = last - first + 1
            if (run >= 0)
                times.push(done - t0 - pageWait)
            else
                wait(800)    // the thumbnails answered and drawn once: the cache is warm
        }
        core.callsChanged.disconnect(answerAll)
        frames.target = null
        host.destroy()
        Thumbs.core = null
        wait(50)
        core.destroy()
        return {times: times, inView: shownTiles}
    }

    function test_first_page_of_10000_assets() { // spec: APP-138
        verify(budgetMs > 0, "LIL_BUDGET_ASSET_BROWSER_FIRST_PAGE_10000_MS is set (CMake passes test-params.toml's budgets)")
        const ms = v => Number(v).toFixed(2)
        const line = (what, r) => {
            const sorted = r.times.slice().sort((a, b) => a - b)
            console.log("bench: browser first page, " + what + ", " + r.inView + " tiles in view: p50 "
                        + ms(percentile(r.times, 0.5)) + " ms, p95 " + ms(percentile(r.times, 0.95))
                        + " ms (nearest-rank " + ms(sorted[Math.ceil(0.95 * sorted.length) - 1]) + "), max "
                        + ms(sorted[sorted.length - 1]) + " ms over " + r.times.length + " runs")
        }
        // The gated figure: 96 px tiles on the 1280 x 800 screen.
        const gated = measure(96, 1280, 800)
        line("96 px at 1280 x 800 (gated, budget " + budgetMs + " ms)", gated)
        // Ungated: the default tile size.
        const at160 = measure(160, 1280, 800)
        line("160 px at 1280 x 800 (not gated)", at160)
        // Ungated: 200 tiles in view (20 x 10 of 96 px), the left column beside them.
        const cellW = 96 + 2 * Theme.spacing
        const big = measure(96, Theme.sideColumnWidth + 20 * cellW + Theme.spacing, 800, 10)
        line("96 px with about 200 in view (not gated)", big)
        verify(gated.times.length === runs && gated.inView > 0, "measured")
        const p95 = percentile(gated.times, 0.95)
        verify(p95 < budgetMs, "first page p95 " + ms(p95) + " ms, budget " + budgetMs + " ms")
    }
}
