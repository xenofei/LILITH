// The grid (S0.1, S0.2, S0.3): a GridView over AssetModel (10,000 canned rows), OD-16's tiles,
// one mode a process (main.cpp's --mode), each writing its JSON to outPath and quitting.
//
// - first-page (S0.1): one untimed run, then `runs` timed runs: empty the model, wait, choose the
//   source (parse page 1, reset) and take the time of the first frame in which every tile in view
//   of the first page exists with its name and badges; then, recorded, the frame in which their
//   pictures are all shown. Each run uses other thumbnail files, so none is in Qt's pixmap cache.
// - thumbs (S0.3): the same at 96 px in a window of 20 x 10 tiles (200 in view); the series is the
//   time to all pictures shown; then the grab's pixel against the PNG's colour, and the graphics API.
// - scroll (S0.2): 3 s idle measure, then the whole list scrolled at a steady speed (it passes in
//   `scrollSeconds`), every frame, fetching the next page within three screens of the loaded end:
//   the heartbeat's lateness, the frame interval, the watchdog's stalls, delegates and parses.
// - memory (S0.3): the scroll, with the process's memory before, after, 5 s later and after a GC.
import QtQuick
import Lilith.UiKit
import BrowseBridge
import SpikeProbe

Window {
    id: root

    required property string mode
    required property string outPath
    required property string thumbDir
    required property int tileSize
    required property bool reuse
    required property int cacheScreens
    required property int runs
    required property real scrollSeconds

    readonly property int cellW: tileSize + 16
    readonly property int cellH: tileSize + 16 + 22
    readonly property int total: 10000

    width: mode === "thumbs" ? 20 * cellW : 1280
    height: mode === "thumbs" ? 10 * cellH : 800
    visible: true
    color: Theme.bg
    title: "LILITH spike 13: grid"

    property int created: 0
    property int reused: 0
    property int pooled: 0
    property int createdThisRun: 0
    property real lastCreatedMs: 0
    property real speed: 0
    property var result: ({})

    AssetModel {
        id: assets
        thumbDir: root.thumbDir
    }

    GridView {
        id: grid
        anchors.fill: parent
        model: assets
        cellWidth: root.cellW
        cellHeight: root.cellH
        reuseItems: root.reuse
        cacheBuffer: root.cacheScreens * root.height
        clip: true
        activeFocusOnTab: true
        boundsBehavior: Flickable.StopAtBounds
        Accessible.role: Accessible.List
        Accessible.name: "Assets"

        function tileCreated(t) {
            ++root.created
            ++root.createdThisRun
            root.lastCreatedMs = Probe.nowMs()
        }
        function tilePooled() { ++root.pooled }
        function tileReused() { ++root.reused }

        delegate: Tile {
            size: root.tileSize
        }
    }

    // ---- helpers --------------------------------------------------------------------------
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

    // The first frame (frameSwapped) at which cond() holds; fn(ms, true), or fn(now, false) after
    // timeoutMs.
    property var waiter: null
    Timer {
        id: waiterTimeout
        onTriggered: {
            const w = root.waiter
            root.waiter = null
            if (w)
                w.fn(Probe.nowMs(), false)
        }
    }
    function waitFrame(cond, timeoutMs, fn) {
        waiter = {cond: cond, fn: fn}
        waiterTimeout.interval = timeoutMs
        waiterTimeout.restart()
    }
    Connections {
        target: Probe
        function onSwapped(ms) {
            const w = root.waiter
            if (!w || !w.cond())
                return
            root.waiter = null
            waiterTimeout.stop()
            w.fn(ms, true)
        }
    }

    function tilesInView() {
        const out = []
        const top = grid.contentY
        const bottom = grid.contentY + grid.height
        const kids = grid.contentItem.children
        for (let i = 0; i < kids.length; ++i) {
            const c = kids[i]
            if (c.isTile && c.visible && c.y < bottom && c.y + c.height > top)
                out.push(c)
        }
        return out
    }
    function columns() { return Math.max(1, Math.floor(grid.width / root.cellW)) }
    function expectedInView() {
        return Math.min(assets.loaded, columns() * Math.ceil(grid.height / root.cellH))
    }
    function firstPageShown() {
        const want = expectedInView()
        if (want <= 0)
            return false
        let named = 0
        for (const t of tilesInView()) {
            if (t.index < 200 && t.name !== "")
                ++named
        }
        return named >= want
    }
    function picturesShown() {
        const tiles = tilesInView()
        if (tiles.length < expectedInView())
            return false
        for (const t of tiles) {
            if (!t.pictureReady && !t.pictureFailed)
                return false
        }
        return true
    }

    function environment() {
        return {
            platform: Probe.platformName(),
            graphics_api: Probe.graphicsApi(root),
            gui_thread_frames: Probe.guiThreadFrames,
            window: [root.width, root.height],
            grid: [grid.width, grid.height],
            tile_size: root.tileSize,
            cell: [root.cellW, root.cellH],
            columns: columns(),
            in_view: expectedInView(),
            reuse_items: grid.reuseItems,
            cache_buffer: grid.cacheBuffer,
            env: {
                QT_QPA_PLATFORM: Probe.env("QT_QPA_PLATFORM") !== "" ? "offscreen (configfile)" : "",
                QT_QUICK_BACKEND: Probe.env("QT_QUICK_BACKEND"),
                QSG_RHI_BACKEND: Probe.env("QSG_RHI_BACKEND"),
                QSG_RENDER_LOOP: Probe.env("QSG_RENDER_LOOP")
            }
        }
    }

    function finish(extra) {
        const out = Object.assign({mode: root.mode, environment: environment(),
                                   watchdog: Probe.stallCounts()}, extra)
        Probe.writeText(root.outPath, JSON.stringify(out, null, 1))
        Probe.quit(0)
    }

    // ---- S0.1 and S0.3's first part ---------------------------------------------------------
    function runPages() {
        const pageBytes = assets.prepare(root.total)
        const parseBench = JSON.parse(assets.parseBench(100))
        const runs = []
        let k = 0
        const one = () => {
            if (k === root.runs + 1)
                return finishPages(pageBytes, parseBench, runs)
            assets.clear()
            after(250, () => {
                assets.thumbOffset = ((k + 1) * 200) % root.total
                root.createdThisRun = 0
                root.lastCreatedMs = 0
                const t0 = Probe.nowMs()
                const parseMs = assets.chooseSource()
                const tChosen = Probe.nowMs()
                waitFrame(firstPageShown, 5000, (ms, ok) => {
                    const r = {run: k, warmup: k === 0, shown_ok: ok, ms: ms - t0, parse_ms: parseMs,
                               choose_ms: tChosen - t0, last_tile_created_ms: root.lastCreatedMs - t0,
                               tiles_created: root.createdThisRun, tiles_in_view: tilesInView().length}
                    waitFrame(picturesShown, 10000, (ms2, ok2) => {
                        r.pictures_ok = ok2
                        r.pictures_shown_ms = ms2 - t0
                        runs.push(r)
                        ++k
                        one()
                    })
                })
            })
        }
        one()
    }

    function series(values) {
        const v = values.slice().sort((a, b) => a - b)
        const at = q => v.length ? v[Math.min(v.length - 1, Math.floor(q * v.length))] : 0
        return {n: v.length, p50: at(0.5), p95: at(0.95), p99: at(0.99), max: v.length ? v[v.length - 1] : 0}
    }

    function finishPages(pageBytes, parseBench, runs) {
        const timed = runs.filter(r => !r.warmup)
        const extra = {
            page_bytes: pageBytes,
            parse_200_rows_ms: Object.assign(series(parseBench), {samples: parseBench}),
            first_page_ms: series(timed.map(r => r.ms)),
            pictures_shown_ms: series(timed.map(r => r.pictures_shown_ms)),
            all_shown_ok: timed.every(r => r.shown_ok),
            all_pictures_ok: timed.every(r => r.pictures_ok),
            warmup: runs.length ? runs[0] : null,
            runs: runs
        }
        if (root.mode === "thumbs") {
            // The backend question: the centre of tile 0's picture against its PNG's colour.
            const t = tilesInView().find(x => x.index === 0)
            if (t) {
                const p = t.mapToItem(root.contentItem, 8 + root.tileSize / 2, 8 + root.tileSize / 2)
                const got = Probe.grabPixel(root, Math.round(p.x), Math.round(p.y))
                const want = Probe.thumbCenter(assets.thumbOffset % root.total)
                const near = (a, b) => a.length === 7 && [1, 3, 5].every(i => Math.abs(parseInt(a.substr(i, 2), 16) - parseInt(b.substr(i, 2), 16)) <= 12)
                extra.backend_check = {pixel: got, expected: want, matches: near(got, want),
                                       picture_status_ready: t.pictureReady}
            } else {
                extra.backend_check = {error: "tile 0 not in view"}
            }
        }
        finish(extra)
    }

    // ---- S0.2 and S0.3's memory part --------------------------------------------------------
    property var scrollState: ({})
    FrameAnimation {
        id: scroller
        running: false
        onTriggered: {
            if (assets.loaded < assets.total && grid.contentY + 3 * grid.height >= grid.contentHeight)
                assets.fetchNow()
            const maxY = Math.max(0, grid.contentHeight - grid.height)
            const next = grid.contentY + root.speed * frameTime
            if (assets.loaded >= assets.total && next >= maxY) {
                grid.contentY = maxY
                running = false
                root.scrollDone()
                return
            }
            grid.contentY = Math.min(next, maxY)
        }
    }

    function runScroll() {
        assets.prepare(root.total)
        assets.thumbOffset = 0
        assets.chooseSource()
        waitFrame(firstPageShown, 5000, () => waitFrame(picturesShown, 10000, () => after(1000, () => {
            const s = {mem_before: Probe.memory()}
            Probe.startBeat(root)
            after(3000, () => {
                s.idle = Probe.stopBeat()
                s.stalls0 = Probe.stallCounts()
                s.created0 = root.created
                s.reused0 = root.reused
                s.pooled0 = root.pooled
                const travel = Math.ceil(root.total / columns()) * root.cellH - grid.height
                root.speed = travel / root.scrollSeconds
                s.travel_px = travel
                s.start = Probe.nowMs()
                root.scrollState = s
                Probe.startBeat(root)
                scroller.running = true
            })
        })))
    }

    function scrollDone() {
        const s = root.scrollState
        const load = Probe.stopBeat()
        const seconds = (Probe.nowMs() - s.start) / 1000
        const stalls = Probe.stallCounts()
        const lateBeats = Probe.lateBeats()
        const parses = JSON.parse(assets.parseTimesJson())
        const out = {
            idle: s.idle,
            load: load,
            late_beats_over_10ms: lateBeats.length,
            watchdog_stalls_during_scroll: stalls.stalls - s.stalls0.stalls,
            seconds: seconds,
            px_per_s: root.speed,
            assets_per_s: root.total / seconds,
            travel_px: s.travel_px,
            fetches: assets.fetches,
            loaded: assets.loaded,
            page_parse_ms: Object.assign(series(parses), {samples: parses}),
            delegates: {created: root.created - s.created0, reused: root.reused - s.reused0,
                        pooled: root.pooled - s.pooled0, created_total: root.created},
            mem_before: s.mem_before,
            mem_after: Probe.memory()
        }
        if (root.mode !== "memory")
            return finish(out)
        waitFrame(picturesShown, 10000, () => {
            out.mem_after_pictures = Probe.memory()
            after(5000, () => {
                out.mem_after_5s = Probe.memory()
                gc()
                after(1000, () => {
                    out.mem_after_gc = Probe.memory()
                    finish(out)
                })
            })
        })
    }

    Component.onCompleted: {
        Probe.watchSwaps(root)
        after(500, () => {
            if (root.mode === "first-page" || root.mode === "thumbs")
                runPages()
            else
                runScroll()
        })
    }
}
