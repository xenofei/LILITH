// The Hardware panel (APP-127 to APP-129, APP-131, APP-132; P4a-R17): live values from the
// telemetry snapshot, no CPU temperature, the 15-minute to 24-hour charts, the energy table by
// period, the alerts strip, "who's using the GPU", the GPU memory and per-engine load (and the
// spill alert) with and without their counters, the estimated and missing labels, its state
// kept through a float and re-dock (ARCH-116), and the accessibility walk. The core is FakeCore.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit

TestCase {
    id: tc
    name: "Hardware"
    when: windowShown
    width: 200
    height: 100

    A11yWalk { id: walk }

    Component {
        id: fakeComponent
        FakeCore {}
    }

    // The panel alone in a window of its own, as large as the offscreen screen.
    Component {
        id: panelWindow
        Window {
            id: win
            property alias panel: panel
            required property var core
            width: 1280
            height: 800
            visible: true
            HardwarePanel {
                id: panel
                anchors.fill: parent
                core: win.core
                title: "Hardware"
            }
        }
    }

    Component {
        id: shellComponent
        ShellWindow {}
    }

    // The shell of a test before deletes its docks later (KDDockWidgets' names are
    // process-wide): wait until they are gone.
    function init() {
        tryVerify(() => {
            const kddw = JSON.parse(DockLayout.serialize())
            return DockLayout.mainWindows().length === 0
                   && !(Array.isArray(kddw.allDockWidgets) && kddw.allDockWidgets.length > 0)
        }, 5000, "an earlier shell's docks are gone")
    }

    function snapshot(over) {
        const cores = []
        for (let i = 0; i < 16; ++i)
            cores.push(100 + 10 * i)
        const s = {
            ts: "2026-10-28T12:00:00.000Z",
            gpu: {name: "Test GPU", driver: "999.99", util_pct: 63, power_mw: 285000, temp_c: 71,
                  sm_clock_mhz: 1905, mem_clock_mhz: 10501, fan_pct: 45, throttle: ["sw_power_cap"],
                  vram_total_mib: 16384, vram_used_mib: 9728, measured: true},
            processes: [],
            cpu: {util_permille: 180, per_core_permille: cores, package_power_mw: 64000, measured: true},
            ram: {total_mib: 65536, used_mib: 41984},
            disks: [{volume: "C:\\", free_mib: 122880}, {volume: "D:\\", free_mib: 512000}],
            sizes: {workspace_mib: 12288, models_mib: 175104},
            net: [{adapter: "Ethernet", rx_bps: 1200000, tx_bps: 40000}],
            system_power_mw: 412000,
            system_parts: [{part: "gpu", mw: 285000, measured: "measured"},
                           {part: "cpu", mw: 64000, measured: "measured"},
                           {part: "rest", mw: 63000, measured: "estimated"}],
            alerts: [],
            gpu_users: []
        }
        return Object.assign(s, over || {})
    }

    // What the core sends before its first sample (telemetry::Snapshot::empty): nothing read, every
    // part unknown.
    function emptySnapshot() {
        const part = name => ({part: name, mw: 0, measured: "unknown"})
        return {ts: "2026-10-28T11:59:59.000Z", processes: [],
                cpu: {util_permille: 0, per_core_permille: [], package_power_mw: 0, measured: false},
                ram: {total_mib: 0, used_mib: 0}, disks: [], sizes: {}, net: [], system_power_mw: 0,
                system_parts: [part("gpu"), part("cpu"), part("rest")], alerts: [], gpu_users: []}
    }

    function makePanel() {
        const fake = createTemporaryObject(fakeComponent, tc)
        const w = createTemporaryObject(panelWindow, tc, {core: fake})
        verify(w, "the panel's window")
        tryVerify(() => w.panel.width > 0)
        return {fake: fake, w: w, panel: w.panel}
    }

    function callsTo(fake, tool) {
        return fake.calls.filter(c => c.name === tool)
    }

    function answer(fake, tool, structured) {
        const open = callsTo(fake, tool)
        verify(open.length > 0, "a " + tool + " call")
        verify(fake.respond(open[open.length - 1].id, {status: "ok", structured: structured}), tool + " answered")
    }

    function texts(root) {
        const out = []
        visitAll(root, item => {
            if (item.visible && typeof item.text === "string" && String(item).startsWith("QQuickText"))
                out.push(item.text)
        })
        return out
    }

    function visitAll(item, fn) {
        fn(item)
        for (let i = 0; i < item.children.length; ++i)
            visitAll(item.children[i], fn)
    }

    function find(root, test) {
        if (test(root))
            return root
        for (let i = 0; i < root.children.length; ++i) {
            const found = find(root.children[i], test)
            if (found)
                return found
        }
        return null
    }

    function named(root, name) {
        return find(root, item => item.objectName === name)
    }

    function shows(root, text) {
        return texts(root).some(t => t.indexOf(text) >= 0)
    }

    function verifyShows(root, text, where) {
        verify(shows(root, text), (where || "the panel") + " shows \"" + text + "\": " + JSON.stringify(texts(root)))
    }

    function test_live_values_from_the_snapshot() { // spec: APP-127
        const t = makePanel()
        compare(t.fake.subscribed.indexOf("telemetry") >= 0, true, "the panel follows telemetry")
        answer(t.fake, "telemetry.snapshot", snapshot())
        const gpu = named(t.panel, "gpuCard")
        verifyShows(gpu, "63 %", "GPU")
        verifyShows(gpu, "9.5 / 16 GiB", "GPU")
        verifyShows(gpu, "71 °C", "GPU")
        verifyShows(gpu, "285 W", "GPU")
        verifyShows(gpu, "1,905 MHz", "GPU")
        verifyShows(gpu, "10,501 MHz", "GPU")
        verifyShows(gpu, "45 %", "GPU")
        verifyShows(gpu, "Power cap", "GPU")
        const cpu = named(t.panel, "cpuCard")
        verifyShows(cpu, "18 %", "CPU")
        verifyShows(cpu, "64 W", "CPU")
        const bars = []
        visitAll(cpu, item => { if (item.objectName === "coreBar" && item.visible) bars.push(item) })
        compare(bars.length, 16, "a load bar per core")
        compare(LilShim.accessibleOf(bars[0]).name, "Core 1: 10 %")
        verifyShows(named(t.panel, "ramCard"), "41 / 64 GiB", "RAM")
        const disks = named(t.panel, "disksCard")
        verifyShows(disks, "120 GiB free", "Disks")
        verifyShows(disks, "500 GiB free", "Disks")
        verifyShows(disks, "12 GiB", "Disks")
        verifyShows(disks, "171 GiB", "Disks")
        const net = named(t.panel, "networkCard")
        verifyShows(net, "Ethernet", "Network")
        verifyShows(net, "1.2 MB/s", "Network")
        verifyShows(net, "40 kB/s", "Network")
        verifyShows(t.panel, "412 W", "the panel")

        // A sample replaces the state; an older one, overtaken, is dropped.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:02.000Z",
            gpu: Object.assign(snapshot().gpu, {util_pct: 88})})})
        verifyShows(gpu, "88 %", "GPU after a sample")
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:01.000Z"})})
        verifyShows(gpu, "88 %", "GPU after an older sample")
        verify(!shows(gpu, "63 %"), "the older sample isn't applied")

        // No GPU: said so, nothing guessed.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:03.000Z", gpu: undefined})})
        verifyShows(gpu, "No GPU reading", "GPU")
    }

    function test_cpu_temperature_is_never_shown() { // spec: APP-128
        const t = makePanel()
        // Even a snapshot that carried one.
        const s = snapshot()
        s.cpu.temp_c = 83
        answer(t.fake, "telemetry.snapshot", s)
        const cpu = named(t.panel, "cpuCard")
        verify(texts(cpu).length > 0, "the CPU card shows its values")
        for (const text of texts(cpu))
            verify(text.indexOf("°C") < 0 && !/temperature/i.test(text), "the CPU card shows no temperature: " + text)
        for (const text of texts(t.panel)) {
            verify(text.indexOf("83") < 0, "no CPU temperature anywhere: " + text)
            verify(!/CPU temp/i.test(text), "no CPU temperature anywhere: " + text)
        }
        for (const tile of t.panel.chartTiles)
            verify(!/CPU temp/i.test(tile.label), "no CPU temperature chart: " + tile.label)
    }

    function test_opens_on_15_minutes_and_zooms_to_24_hours() { // spec: APP-129
        const t = makePanel()
        compare(t.panel.windowS, 15 * 60, "the panel opens on 15 minutes")
        let calls = callsTo(t.fake, "telemetry.series")
        compare(calls.length, 1, "one series call for every chart")
        let args = calls[0].args
        compare(args.resolution, "1s")
        compare(Date.parse(args.to) - Date.parse(args.from), 15 * 60 * 1000 - 2000,
                "15 minutes of 1-second points, two short of the tool's cap at an hour")
        verify(args.metrics.indexOf("gpu.util") >= 0 && args.metrics.indexOf("ram.used") >= 0, JSON.stringify(args.metrics))
        verify(args.metrics.indexOf("cpu.temp") < 0)

        // The answer reaches the charts, and live samples follow.
        const to = Date.parse(args.to)
        const points = []
        for (let i = 0; i < 900; ++i) {
            const ts = new Date(to - (899 - i) * 1000).toISOString()
            points.push([ts, 40, 50, i === 450 ? 99 : 60])
        }
        answer(t.fake, "telemetry.series", {series: [{metric: "gpu.util", points: points}]})
        const tile = t.panel.chartTiles.find(c => c.metric === "gpu.util")
        verify(tile, "the GPU load chart")
        verify(tile.series.pointCount > 0, "the chart has points")
        verify(tile.series.pointCount <= tile.plotWidth, "no more points than pixels: "
               + tile.series.pointCount + " for " + tile.plotWidth)
        compare(tile.series.upperPaths.length, 1, "one line: the series has no hole")
        compare(tile.series.upperPaths[0].length, tile.series.pointCount, "a point per pixel at most")
        // The spike reaches the polyline drawn: its highest point is at 99 % of the plot (the
        // load's scale is 100).
        const top = Math.min(...tile.series.upperPaths[0].map(p => p.y))
        fuzzyCompare(top, tile.series.heightPx * (1 - 0.99), 0.01, "the spike is drawn")
        verify(/peak 99 %/.test(LilShim.accessibleOf(tile).name), LilShim.accessibleOf(tile).name)
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: new Date(to + 1000).toISOString()})})
        compare(tile.series.latest, 63, "a live sample is appended")
        verify(/chart/.test(LilShim.accessibleOf(tile).name), LilShim.accessibleOf(tile).name)

        // Zoom out to 24 hours: 1-minute points.
        const day = find(t.panel, item => String(item).startsWith("LButton") && item.text === "24 h")
        verify(day, "the 24 h button")
        mouseClick(day)
        compare(t.panel.windowS, 24 * 3600)
        compare(tile.series.windowS, 24 * 3600, "the charts follow the window")
        calls = callsTo(t.fake, "telemetry.series")
        compare(calls.length, 2)
        args = calls[1].args
        compare(args.resolution, "1m")
        compare(Date.parse(args.to) - Date.parse(args.from), 24 * 3600 * 1000 - 2 * 60 * 1000)
        verify(day.checked, "24 h is the window shown")
        const quarter = find(t.panel, item => String(item).startsWith("LButton") && item.text === "15 min")
        verify(!quarter.checked)
        mouseClick(quarter)
        compare(t.panel.windowS, 15 * 60)
        compare(callsTo(t.fake, "telemetry.series")[2].args.resolution, "1s")
    }

    function test_energy_table_calls_telemetry_energy_for_each_period() { // spec: APP-131
        const t = makePanel()
        const calls = callsTo(t.fake, "telemetry.energy")
        compare(calls.length, 4, "one call per period")
        const to = calls[0].args.to
        for (const c of calls)
            compare(c.args.to, to, "every period ends now")
        const now = new Date(Date.parse(to))
        const day = new Date(now); day.setHours(0, 0, 0, 0)
        const month = new Date(now.getFullYear(), now.getMonth(), 1)
        const year = new Date(now.getFullYear(), 0, 1)
        verify(Date.parse(calls[0].args.from) <= Date.parse(to), "the session began before now")
        compare(calls[1].args.from, day.toISOString(), "today, from local midnight")
        compare(calls[2].args.from, month.toISOString(), "this month, from its local 1st")
        compare(calls[3].args.from, year.toISOString(), "this year, from its local 1 January")
        verify(callsTo(t.fake, "telemetry.jobs").length === 1, "the recent jobs' energy")

        const measured = {gpu: true, cpu: true}
        // 999.96 Wh: a kWh once rounded.
        t.fake.respond(calls[0].id, {status: "ok", structured: {from: calls[0].args.from, to: to,
            gpu_mj: 3600000, cpu_mj: 1800000, system_mj: 3599856000, measured: measured}})
        t.fake.respond(calls[1].id, {status: "ok", structured: {from: calls[1].args.from, to: to,
            gpu_mj: 360000000, cpu_mj: 36000000, system_mj: 1800000000, measured: measured,
            energy_cost: {amount: "0.42", currency: "EUR"}}})
        t.fake.respond(calls[2].id, {status: "ok", structured: {from: calls[2].args.from, to: to,
            gpu_mj: 36000000000, cpu_mj: 3600000000, system_mj: 54000000000, measured: measured,
            energy_cost: {amount: "12.60", currency: "EUR"}}})
        t.fake.respond(calls[3].id, {status: "ok", structured: {from: calls[3].args.from, to: to,
            gpu_mj: 0, cpu_mj: 0, system_mj: 10709000000000, measured: measured}})
        answer(t.fake, "telemetry.jobs", {jobs: [{job_id: "j_0123456789", workspace: "loose",
            from: "2026-10-28T11:00:00.000Z", to: "2026-10-28T11:05:00.000Z", gpu_mj_gross: 36000000,
            gpu_mj_above_idle: 18000000, cpu_mj_gross: 3600000, cpu_mj_above_idle: 1800000,
            system_mj: 54000000, gpu_seconds_milli: 250000, measured: measured}]})

        const table = named(t.panel, "energyTable")
        verify(table, "the energy table")
        const row = p => named(table, "energyRow:" + p)
        verifyShows(row("session"), "This session", "the session row")
        verifyShows(row("session"), "1.00 kWh", "the session row")
        verifyShows(row("session"), "1.0 Wh", "the session row")
        verifyShows(table, "Whole system (estimated)", "the whole system is always an estimate")
        verify(/whole system 500 Wh \(estimated\)/.test(LilShim.accessibleOf(row("day")).name),
               LilShim.accessibleOf(row("day")).name)
        verifyShows(row("day"), "Today", "the day row")
        verifyShows(row("day"), "500 Wh", "the day row")
        verifyShows(row("day"), "100 Wh", "the day row")
        verifyShows(row("day"), "0.42 EUR", "the day row's cost")
        verifyShows(row("month"), "15.00 kWh", "the month row")
        verifyShows(row("month"), "12.60 EUR", "the month row's cost")
        verifyShows(row("year"), "This year", "the year row")
        verifyShows(row("year"), "0.0 Wh", "a measured nothing is 0")
        verifyShows(row("year"), "2,974.72 kWh", "thousands are grouped")
        compare(LilShim.accessibleOf(row("day")).role, Accessible.Row)
        verify(/Today/.test(LilShim.accessibleOf(row("day")).name) && /0\.42 EUR/.test(LilShim.accessibleOf(row("day")).name),
               LilShim.accessibleOf(row("day")).name)
        verifyShows(table, "15 Wh", "the job's whole-system energy")

        // Without a rate, no cost column.
        const u = makePanel()
        const c2 = callsTo(u.fake, "telemetry.energy")
        for (const c of c2)
            u.fake.respond(c.id, {status: "ok", structured: {from: c.args.from, to: c.args.to,
                gpu_mj: 0, cpu_mj: 0, system_mj: 0, measured: measured}})
        verify(!shows(named(u.panel, "energyTable"), "Cost"), "no cost column without a rate")
        verifyShows(named(t.panel, "energyTable"), "Cost", "a cost column with a rate")

        // Hidden (closed, or behind another tab), it stops reading every minute.
        verify(table.refreshing)
        t.panel.visible = false
        verify(!table.refreshing, "no reads while hidden")
        t.panel.visible = true
        verify(table.refreshing)
    }

    function test_alerts_show_and_clear() { // spec: APP-132
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot())
        const strip = named(t.panel, "alertsStrip")
        verify(strip, "the alerts strip")
        verify(!strip.visible, "no alerts, no strip")
        // A cleared alert is held a minute; shortened here.
        strip.holdMs = 300
        t.fake.emit("telemetry", "event", {kind: "alert", alert: {id: "gpu_temperature", kind: "temperature",
                                                                 value: 88, since: "2026-10-28T12:00:05.000Z"}})
        tryVerify(() => strip.visible, 2000, "an alert shows the strip")
        verifyShows(strip, "88 °C", "the alert")
        t.fake.emit("telemetry", "event", {kind: "alert", alert: {id: "gpu_throttle_thermal", kind: "throttle_thermal",
                                                                 value: 64, since: "2026-10-28T12:00:06.000Z"}})
        verifyShows(strip, "slowing down", "the throttle alert")
        const banners = []
        visitAll(strip, item => { if (String(item).startsWith("LBanner") && item.visible) banners.push(item) })
        compare(banners.length, 2)
        compare(LilShim.accessibleOf(banners[0]).role, Accessible.AlertMessage)
        t.fake.emit("telemetry", "event", {kind: "alert_cleared", id: "gpu_temperature"})
        verifyShows(strip, "Cleared at", "the cleared alert says so while it is held")
        compare(strip.activeKinds(), ["throttle_thermal"])
        verifyShows(strip, "slowing down", "the other stays")
        tryVerify(() => !shows(strip, "88 °C"), 3000, "the cleared alert goes after its hold")
        // The next sample's alerts are the state.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:09.000Z", alerts: []})})
        tryVerify(() => !strip.visible, 3000, "all cleared, no strip")
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:10.000Z",
            alerts: [{id: "gpu_throttle_power_brake", kind: "throttle_power_brake", value: 128, since: "2026-10-28T12:00:10.000Z"}]})})
        tryVerify(() => strip.visible, 2000)
        verifyShows(strip, "power brake", "an alert from a sample")
        // An alert event that overtook an older sample (the throttle holds samples, not alerts):
        // that sample's alerts don't clear it.
        t.fake.emit("telemetry", "event", {kind: "alert", alert: {id: "gpu_temperature", kind: "temperature",
                                                                 value: 86, since: "2026-10-28T12:00:20.000Z"}})
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:15.000Z",
            alerts: [{id: "gpu_throttle_power_brake", kind: "throttle_power_brake", value: 128, since: "2026-10-28T12:00:10.000Z"}]})})
        compare(strip.activeKinds().sort(), ["temperature", "throttle_power_brake"])
    }

    function banners(strip) {
        const out = []
        visitAll(strip, item => { if (String(item).startsWith("LBanner") && item.visible) out.push(item) })
        return out
    }

    function test_a_flapping_alert_keeps_one_banner_announced_once() { // spec: APP-132, APP-156
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot())
        const strip = named(t.panel, "alertsStrip")
        const raise = s => t.fake.emit("telemetry", "event", {kind: "alert", alert: {id: "gpu_throttle_thermal",
            kind: "throttle_thermal", value: 64, since: "2026-10-28T12:00:0" + s + ".000Z"}})
        const clear = () => t.fake.emit("telemetry", "event", {kind: "alert_cleared", id: "gpu_throttle_thermal"})
        // A GPU at its thermal limit: the bit flips sample to sample.
        raise(1)
        const first = banners(strip)[0]
        verify(first, "a banner")
        for (let s = 2; s < 7; ++s) {
            clear()
            raise(s)
        }
        clear()
        const now = banners(strip)
        compare(now.length, 1, "one banner for the kind")
        verify(now[0] === first, "the same banner, updated in place")
        compare(strip.announcements, 1, "announced once")
        verifyShows(strip, "Cleared at", "held, cleared")
        raise(8)
        verify(!shows(strip, "Cleared at"), "raised again in place")
        compare(strip.announcements, 1, "and not announced again within the minute")
        // A minute on (shortened here): the held banner goes, and the next raise is announced.
        strip.holdMs = 200
        strip.announceEveryMs = 200
        clear()
        tryVerify(() => !strip.visible, 3000, "the cleared alert goes after its hold")
        raise(9)
        compare(strip.announcements, 2)
    }

    function test_gpu_users_list_names_the_app_and_engines() { // spec: APP-127
        const t = makePanel()
        // An untracked process's name is untrusted: shown through Core.shownText (P4a-R8).
        const longName = "Night Racer " + "x".repeat(80) + ".exe"
        answer(t.fake, "telemetry.snapshot", snapshot({gpu_users: [
            {pid: 4100, name: "comfyui", vram_local_mib: 6144, sm_permille: 900, role: "comfyui"},
            {pid: 3300, name: longName, vram_local_mib: 2048},
            {pid: Hardware.pid, name: "app", vram_local_mib: 512, role: "app"},
            {pid: Hardware.pid + 1, name: "app", vram_local_mib: 256, role: "app"}
        ]}))
        const users = named(t.panel, "gpuUsers")
        verify(users, "the GPU users list")
        const rows = []
        visitAll(users, item => { if (item.objectName === "gpuUser" && item.visible) rows.push(item) })
        compare(rows.length, 4)
        verifyShows(rows[3], "LILITH app", "another LILITH app's row")
        verify(!shows(rows[3], "this app"), "isn't this app")
        verifyShows(rows[0], "ComfyUI", "the engine's row")
        verifyShows(rows[0], "6,144 MiB", "the engine's row")
        verifyShows(rows[0], "90 %", "the engine's SM share")
        verifyShows(rows[1], "Night Racer", "the game's row")
        verifyShows(rows[1], "2,048 MiB", "the game's row")
        verify(shows(rows[1], t.fake.shownText(longName, 48)), "the untrusted name is shown through shownText")
        verify(!shows(rows[1], longName), "never as it came")
        verifyShows(rows[2], "LILITH (this app)", "the app's row")
        verifyShows(rows[2], "512 MiB", "the app's row")
        compare(LilShim.accessibleOf(rows[0]).name, "ComfyUI: 6,144 MiB, 90 % of the GPU")
    }

    function test_estimated_and_missing_parts_are_labelled() { // spec: APP-127, APP-131
        const t = makePanel()
        const s = snapshot()
        s.gpu.measured = false
        delete s.gpu.fan_pct
        s.cpu.measured = false
        s.cpu.package_power_mw = 65000
        delete s.sizes.models_mib
        s.system_parts = [{part: "gpu", mw: 285000, measured: "measured"},
                          {part: "cpu", mw: 65000, measured: "estimated"},
                          {part: "rest", mw: 0, measured: "unknown"}]
        answer(t.fake, "telemetry.snapshot", s)
        verifyShows(named(t.panel, "gpuCard"), "last reading", "a lost GPU")
        verifyShows(named(t.panel, "gpuCard"), "not reported", "no fan reading")
        verifyShows(named(t.panel, "cpuCard"), "65 W (estimated)", "the CPU's estimate")
        verifyShows(named(t.panel, "disksCard"), "not measured", "no model-folder size")
        const parts = named(t.panel, "systemParts")
        verifyShows(parts, "CPU 65 W estimated", "the parts")
        verifyShows(parts, "rest of system not set", "the parts")
        verifyShows(named(t.panel, "systemPower"), "412 W (estimated)", "the whole system is an estimate")
        const chart = m => t.panel.chartTiles.find(c => c.metric === m)
        verify(/CPU power \(estimated\) chart/.test(LilShim.accessibleOf(chart("cpu.power")).name),
               LilShim.accessibleOf(chart("cpu.power")).name)
        verify(/System power \(estimated\) chart/.test(LilShim.accessibleOf(chart("system.power")).name),
               LilShim.accessibleOf(chart("system.power")).name)
        verifyShows(chart("cpu.power"), "CPU power (estimated)", "the CPU power chart")
        verify(!/estimated/.test(LilShim.accessibleOf(chart("gpu.power")).name), "the GPU power is measured")
        // A GPU power taken from its energy counter is an estimate.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: Object.assign({}, s, {ts: "2026-10-28T12:00:00.500Z",
            system_parts: [{part: "gpu", mw: 285000, measured: "estimated"}, s.system_parts[1], s.system_parts[2]]})})
        verifyShows(named(t.panel, "gpuCard"), "285 W (estimated)", "an estimated GPU power")
        verify(/GPU power \(estimated\) chart/.test(LilShim.accessibleOf(chart("gpu.power")).name))
        // An unknown CPU power is unknown, not 0 W.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: Object.assign(s, {ts: "2026-10-28T12:00:01.000Z",
            cpu: Object.assign({}, s.cpu, {package_power_mw: 0})})})
        verifyShows(named(t.panel, "cpuCard"), "unknown", "an unknown CPU power")
        verify(!shows(named(t.panel, "cpuCard"), "0 W"))

        const calls = callsTo(t.fake, "telemetry.energy")
        for (const c of calls)
            t.fake.respond(c.id, {status: "ok", structured: {from: c.args.from, to: c.args.to,
                gpu_mj: 3600000, cpu_mj: 3600000, system_mj: 7200000, measured: {gpu: true, cpu: false}}})
        const day = named(named(t.panel, "energyTable"), "energyRow:day")
        verifyShows(day, "1.0 Wh (estimated)", "the CPU's estimated energy")
        verify(!shows(named(day, "energyGpu"), "estimated"), "the measured GPU energy isn't labelled")
    }

    // The visible Text items showing `text`; each must render it as plain text.
    function verifyLiteral(root, text, what) {
        const items = []
        visitAll(root, item => {
            if (item.visible && String(item).startsWith("QQuickText") && typeof item.text === "string"
                    && item.text.indexOf(text) >= 0)
                items.push(item)
        })
        verify(items.length > 0, what + " is shown: " + JSON.stringify(texts(root)))
        for (const item of items)
            compare(item.textFormat, Text.PlainText, what + " shows as plain text, never markup: " + item.text)
    }

    function test_markup_in_untrusted_text_shows_literally() { // spec: APP-127, APP-132
        const t = makePanel()
        // The core's error message: through shownText (cut here, at 200), as plain text.
        const message = "<u>bad</u> " + "y".repeat(300)
        verify(t.fake.respond(callsTo(t.fake, "telemetry.snapshot")[0].id,
                              {status: "error", error: {code: "x.failed", message: message}}))
        verifyLiteral(t.panel, "<u>bad</u>", "the error message")
        verify(!shows(t.panel, message), "the message is shown through shownText")
        // The GPU's name.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({
            gpu: Object.assign(snapshot().gpu, {name: "<b>MARK</b> GPU"})})})
        verifyLiteral(named(t.panel, "gpuCard"), "<b>MARK</b>", "the GPU's name")
        // An alert kind this build doesn't know.
        const kind = "<i>KIND</i>" + "z".repeat(60)
        t.fake.emit("telemetry", "event", {kind: "alert", alert: {id: "gpu_new", kind: kind, value: 1,
                                                                 since: "2026-10-28T12:00:05.000Z"}})
        verifyLiteral(named(t.panel, "alertsStrip"), "<i>KIND</i>", "an unknown alert kind")
        verify(!shows(named(t.panel, "alertsStrip"), kind), "the kind is shown through shownText")
    }

    function test_missing_energy_parts_show_as_not_measured() { // spec: APP-131
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot({gpu: undefined}))
        const calls = callsTo(t.fake, "telemetry.energy")
        const answerPeriod = (i, e) => t.fake.respond(calls[i].id, {status: "ok", structured: Object.assign(
            {from: calls[i].args.from, to: calls[i].args.to}, e)})
        // The session: no samples yet. Today: no GPU, the CPU measured. This month: the CPU
        // unknown. This year: only the rest of the system's baseline.
        answerPeriod(0, {gpu_mj: 0, cpu_mj: 0, system_mj: 0, measured: {gpu: false, cpu: false}})
        answerPeriod(1, {gpu_mj: 0, cpu_mj: 36000000, system_mj: 72000000, measured: {gpu: false, cpu: true}})
        answerPeriod(2, {gpu_mj: 360000000, cpu_mj: 0, system_mj: 500000000, measured: {gpu: true, cpu: false}})
        answerPeriod(3, {gpu_mj: 0, cpu_mj: 0, system_mj: 3600000, measured: {gpu: false, cpu: false}})
        const table = named(t.panel, "energyTable")
        const row = p => named(table, "energyRow:" + p)
        const cell = (p, c) => named(row(p), c).text
        for (const p of ["session", "day", "month", "year"])
            verify(!shows(row(p), "0.0 Wh"), p + ": what wasn't measured is never 0 Wh: " + JSON.stringify(texts(row(p))))
        compare([cell("session", "energySystem"), cell("session", "energyGpu"), cell("session", "energyCpu")],
                ["—", "—", "—"], "a period with no samples")
        verify(/no data yet/.test(LilShim.accessibleOf(row("session")).name), LilShim.accessibleOf(row("session")).name)
        compare(cell("day", "energyGpu"), "—", "no GPU")
        verify(/GPU not measured/.test(LilShim.accessibleOf(row("day")).name), LilShim.accessibleOf(row("day")).name)
        compare(cell("day", "energyCpu"), "10 Wh")
        compare(cell("month", "energyCpu"), "—", "an unknown CPU")
        compare(cell("year", "energySystem"), "1.0 Wh", "the rest of the system's estimate")
        compare([cell("year", "energyGpu"), cell("year", "energyCpu")], ["—", "—"])
    }

    function test_a_cleared_alert_isnt_raised_again_by_an_older_sample() { // spec: APP-132
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot())
        const strip = named(t.panel, "alertsStrip")
        const alert = {id: "gpu_temperature", kind: "temperature", value: 88, since: "2026-10-28T12:00:05.000Z"}
        // Each event with its own seq, as Core delivers them after the throttle.
        const send = (seq, data) => t.fake.coreEvent("telemetry", "event", seq, JSON.stringify(data))
        send(10, {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:05.000Z", alerts: [alert]})})
        compare(strip.activeKinds(), ["temperature"])
        // The clear (seq 12) overtakes an older sample the throttle held (seq 11), which still
        // carries the alert.
        send(12, {kind: "alert_cleared", id: "gpu_temperature"})
        send(11, {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:06.000Z", alerts: [alert]})})
        compare(strip.activeKinds(), [], "the older sample doesn't raise it again")
        verifyShows(strip, "Cleared at", "the banner stays cleared")
        // A sample after the clear that has it raises it again.
        send(13, {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:07.000Z", alerts: [alert]})})
        compare(strip.activeKinds(), ["temperature"])
        // After a resync the seqs start again: a sample with a low seq is current again.
        send(14, {kind: "alert_cleared", id: "gpu_temperature"})
        t.fake.coreEvent("telemetry", "resync_required", 0, "null")
        send(1, {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:09.000Z", alerts: [alert]})})
        compare(strip.activeKinds(), ["temperature"], "the old seqs don't hold after a resync")
    }

    function test_parts_no_source_can_measure_say_so() { // spec: APP-131
        // No NVIDIA GPU, no Energy Meter and no TDP, no rest of system set: nothing on this PC
        // can be measured, however many samples there are.
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot({gpu: undefined, system_power_mw: 0,
            system_parts: [{part: "gpu", mw: 0, measured: "unknown"}, {part: "cpu", mw: 0, measured: "unknown"},
                           {part: "rest", mw: 0, measured: "unknown"}]}))
        for (const c of callsTo(t.fake, "telemetry.energy"))
            t.fake.respond(c.id, {status: "ok", structured: {from: c.args.from, to: c.args.to,
                gpu_mj: 0, cpu_mj: 0, system_mj: 0, measured: {gpu: false, cpu: false}}})
        compare(named(t.panel, "systemPower").text, "unknown", "the headline is never 0 W (estimated) here")
        const table = named(t.panel, "energyTable")
        for (const p of ["session", "day", "month", "year"]) {
            const name = LilShim.accessibleOf(named(table, "energyRow:" + p)).name
            verify(/not measured on this PC/.test(name), p + ": " + name)
            verify(!/no data yet/.test(name), p + ": " + name)
        }
        // The rest of the system set: an estimate again. A measured nothing stays a figure.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:01.000Z", gpu: undefined,
            system_power_mw: 10000,
            system_parts: [{part: "gpu", mw: 0, measured: "unknown"}, {part: "cpu", mw: 0, measured: "unknown"},
                           {part: "rest", mw: 9000, measured: "estimated"}]})})
        compare(named(t.panel, "systemPower").text, "10 W (estimated)")
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:02.000Z",
            system_power_mw: 0,
            system_parts: [{part: "gpu", mw: 0, measured: "measured"}, {part: "cpu", mw: 0, measured: "unknown"},
                           {part: "rest", mw: 0, measured: "unknown"}]})})
        compare(named(t.panel, "systemPower").text, "0 W (estimated)")
        // Only the GPU can't be measured here: the CPU is, and today's row says which.
        const u = makePanel()
        answer(u.fake, "telemetry.snapshot", snapshot({gpu: undefined,
            system_parts: [{part: "gpu", mw: 0, measured: "unknown"}, {part: "cpu", mw: 64000, measured: "measured"},
                           {part: "rest", mw: 63000, measured: "estimated"}]}))
        const calls = callsTo(u.fake, "telemetry.energy")
        u.fake.respond(calls[1].id, {status: "ok", structured: {from: calls[1].args.from, to: calls[1].args.to,
            gpu_mj: 0, cpu_mj: 36000000, system_mj: 72000000, measured: {gpu: false, cpu: true}}})
        const day = LilShim.accessibleOf(named(named(u.panel, "energyTable"), "energyRow:day")).name
        verify(/GPU not measured on this PC/.test(day), day)
        verify(/CPU 10 Wh/.test(day), day)
    }

    function test_cost_shows_through_money_text_and_says_it_is_estimated() { // spec: APP-120, APP-131
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot())
        const calls = callsTo(t.fake, "telemetry.energy")
        const measured = {gpu: true, cpu: true}
        const answerPeriod = (i, e) => t.fake.respond(calls[i].id, {status: "ok", structured: Object.assign(
            {from: calls[i].args.from, to: calls[i].args.to}, e)})
        // The session: a rate is set and nothing is in the period yet. The rest: real costs.
        answerPeriod(0, {gpu_mj: 0, cpu_mj: 0, system_mj: 0, measured: {gpu: false, cpu: false},
                         energy_cost: {amount: "0", currency: "USD"}})
        answerPeriod(1, {gpu_mj: 3600000, cpu_mj: 0, system_mj: 7200000, measured: measured,
                         energy_cost: {amount: "0.031234", currency: "EUR"}})
        answerPeriod(2, {gpu_mj: 3600000, cpu_mj: 0, system_mj: 7200000, measured: measured,
                         energy_cost: {amount: "0.004", currency: "USD"}})
        answerPeriod(3, {gpu_mj: 0, cpu_mj: 0, system_mj: 0, measured: measured,
                         energy_cost: {amount: "0", currency: "USD"}})
        const table = named(t.panel, "energyTable")
        const row = p => named(table, "energyRow:" + p)
        const cost = p => named(row(p), "energyCost")
        const name = p => LilShim.accessibleOf(row(p)).name
        compare(cost("session").text, "—", "a period with no figures has no cost")
        verify(!/cost/.test(name("session")), name("session"))
        compare(cost("day").text, "0.03 EUR (estimated)", "shown to the currency's minor unit")
        verify(name("day").indexOf("cost 0.03 EUR (estimated)") >= 0, name("day"))
        compare(cost("month").text, "< 0.01 USD (estimated)", "under one minor unit")
        compare(cost("month").textFormat, Text.PlainText, "the \"<\" is never taken for markup")
        verify(name("month").indexOf("cost < 0.01 USD (estimated)") >= 0, name("month"))
        compare(cost("year").text, "0.00 USD (estimated)", "a measured nothing costs nothing")

        // The label is never cut off, with the four columns and the longest figures.
        const u = makePanel()
        for (const c of callsTo(u.fake, "telemetry.energy"))
            u.fake.respond(c.id, {status: "ok", structured: {from: c.args.from, to: c.args.to,
                gpu_mj: 10709000000000, cpu_mj: 10709000000000, system_mj: 21418000000000,
                measured: {gpu: false, cpu: false}, energy_cost: {amount: "1234567.89", currency: "USD"}}})
        const day = named(named(u.panel, "energyTable"), "energyRow:day")
        for (const name of ["energyGpu", "energyCpu", "energyCost"]) {
            const cell = named(day, name)
            verify(cell.text.indexOf("(estimated)") > 0, cell.text)
            verify(!cell.truncated, name + " is cut off: " + cell.text + " in " + cell.width)
        }
    }

    function test_a_job_with_no_energy_figures_shows_a_dash() { // spec: APP-131
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot())
        const job = (id, gpu, system, measured) => ({job_id: id, workspace: "loose", from: "2026-10-28T11:00:00.000Z",
            to: "2026-10-28T11:05:00.000Z", gpu_mj_gross: gpu, gpu_mj_above_idle: gpu, cpu_mj_gross: 0,
            cpu_mj_above_idle: 0, system_mj: system, gpu_seconds_milli: 0, measured: measured})
        answer(t.fake, "telemetry.jobs", {jobs: [job("j_none", 0, 0, {gpu: false, cpu: false}),
                                                 job("j_zero", 0, 0, {gpu: true, cpu: true}),
                                                 job("j_est", 3600000, 3600000, {gpu: false, cpu: true})]})
        const table = named(t.panel, "energyTable")
        const jobRow = id => named(table, "energyJob:" + id)
        const line = id => named(jobRow(id), "energyJobText").text
        compare(line("j_none"), "—", "no figures, not 0.0 Wh")
        compare(LilShim.accessibleOf(jobRow("j_none")).name, "Job j_none: not measured")
        verify(line("j_zero").indexOf("GPU 0.0 Wh above idle") >= 0, "a measured zero stays measured: " + line("j_zero"))
        verify(line("j_est").indexOf("1.0 Wh (estimated)  ·  GPU 1.0 Wh (estimated) above idle") >= 0, line("j_est"))
    }

    function test_a_failed_energy_read_says_so_and_tries_again() { // spec: APP-131
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot())
        const table = named(t.panel, "energyTable")
        const notice = named(table, "energyNotice")
        const row = p => named(table, "energyRow:" + p)
        const failure = {status: "error", error: {code: "store.io", message: "<b>the read</b> failed"}}
        verify(!notice.visible, "no notice before a failure")
        const open = () => ({energy: callsTo(t.fake, "telemetry.energy").slice(-4),
                             jobs: callsTo(t.fake, "telemetry.jobs").slice(-1)[0]})
        const figures = {gpu_mj: 3600000, cpu_mj: 3600000, system_mj: 7200000, measured: {gpu: true, cpu: true}}
        const answerAll = calls => {
            for (const c of calls.energy)
                t.fake.respond(c.id, {status: "ok", structured: Object.assign({from: c.args.from, to: c.args.to}, figures)})
            t.fake.respond(calls.jobs.id, {status: "ok", structured: {jobs: [{job_id: "j_1", gpu_mj_above_idle: 3600000,
                system_mj: 7200000, measured: {gpu: true, cpu: true}}]}})
        }
        // The first read fails: no "…" left behind.
        let calls = open()
        for (const c of calls.energy)
            t.fake.respond(c.id, failure)
        t.fake.respond(calls.jobs.id, failure)
        verify(notice.visible, "a failed read says so")
        compare(notice.textFormat, Text.PlainText)
        verify(!shows(table, "…"), JSON.stringify(texts(table)))
        compare(named(row("day"), "energySystem").text, "—")
        verify(/can't be read/.test(LilShim.accessibleOf(row("day")).name), LilShim.accessibleOf(row("day")).name)
        verify(!shows(table, "the read"), "the core's message isn't the notice")

        // The minute's re-read goes on (shortened here); its answer takes the notice away.
        table.refreshMs = 50
        const before = callsTo(t.fake, "telemetry.energy").length
        tryVerify(() => callsTo(t.fake, "telemetry.energy").length > before, 2000, "it reads again")
        table.refreshMs = 60000
        verify(notice.visible, "the notice stays until a read succeeds")
        calls = open()
        answerAll(calls)
        verify(!notice.visible, "the figures are in")
        compare(named(row("day"), "energySystem").text, "2.0 Wh")
        verifyShows(table, "j_1", "the job")

        // A later read fails: the old figures don't stay and look current.
        table.reload()
        calls = open()
        compare(named(row("day"), "energySystem").text, "2.0 Wh", "they stay while the read is open")
        t.fake.respond(calls.energy[1].id, failure)
        verify(notice.visible, "one period failed")
        compare(named(row("day"), "energySystem").text, "—", "its old figure is gone")
        compare(named(row("day"), "energyGpu").text, "—")
        verify(!shows(row("day"), "Wh"), JSON.stringify(texts(row("day"))))
        t.fake.respond(calls.jobs.id, failure)
        verify(!shows(table, "j_1"), "nor do the old jobs")
    }

    function test_a_hole_breaks_the_line_and_a_stopped_series_says_so() { // spec: APP-129
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot())
        const args = callsTo(t.fake, "telemetry.series")[0].args
        const to = Date.parse(args.to)
        // 15 minutes with a 10-minute hole: the core was stopped.
        const points = []
        for (let i = 0; i < 898; ++i) {
            if (i < 200 || i >= 800)
                points.push([new Date(to - (897 - i) * 1000).toISOString(), 40, 50, 60])
        }
        answer(t.fake, "telemetry.series", {series: [{metric: "gpu.util", points: points},
                                                     {metric: "cpu.util", points: points}]})
        const chart = m => t.panel.chartTiles.find(c => c.metric === m)
        compare(chart("gpu.util").series.upperPaths.length, 2, "the hole breaks the line")
        // The GPU is lost; the CPU goes on.
        for (let k = 1; k <= 30; ++k)
            t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: new Date(to + k * 1000).toISOString(),
                                                                                  gpu: undefined})})
        const gpu = chart("gpu.util")
        verify(gpu.series.stale, "the GPU's chart has stopped")
        verify(!chart("cpu.util").series.stale, "the CPU's goes on")
        const lines = gpu.series.upperPaths
        const right = lines[lines.length - 1][lines[lines.length - 1].length - 1].x
        verify(right < gpu.plotWidth - 5, "its right edge is empty: " + right + " of " + gpu.plotWidth)
        const since = "No data since " + Qt.formatTime(new Date(to), "HH:mm")
        verifyShows(gpu, since, "the stopped chart")
        verify(LilShim.accessibleOf(gpu).name.indexOf(since) >= 0, LilShim.accessibleOf(gpu).name)
        verify(!shows(chart("cpu.util"), "No data since"))
    }

    function test_reloads_on_resync_a_snapshot_and_a_first_load_that_failed() { // spec: APP-127
        const t = makePanel()
        const count = tool => callsTo(t.fake, tool).length
        // A first load that failed (the session wasn't connected yet): `ready` loads again.
        verify(t.fake.respond(callsTo(t.fake, "telemetry.snapshot")[0].id,
                              {status: "error", error: {code: "core.unreachable", message: "not connected"}}))
        t.fake.connection = "connecting"
        t.fake.connection = "ready"
        compare(count("telemetry.snapshot"), 2, "loaded again once ready")
        answer(t.fake, "telemetry.snapshot", snapshot())
        // Loaded: a later `ready` loads nothing.
        t.fake.connection = "reconnecting"
        t.fake.connection = "ready"
        compare(count("telemetry.snapshot"), 2, "no reload on ready")
        // resync_required: everything again.
        const series = count("telemetry.series"), energy = count("telemetry.energy")
        t.fake.emit("telemetry", "resync_required", null)
        compare(count("telemetry.snapshot"), 3)
        compare(count("telemetry.series"), series + 1)
        compare(count("telemetry.energy"), energy + 4)
        // A snapshot of the topic: its state, then the series and the energy again.
        t.fake.emit("telemetry", "snapshot", snapshot({ts: "2026-10-28T12:05:00.000Z",
                                                      gpu: Object.assign(snapshot().gpu, {util_pct: 12})}))
        verifyShows(named(t.panel, "gpuCard"), "12 %", "the snapshot's state")
        compare(count("telemetry.series"), series + 2)
        compare(count("telemetry.energy"), energy + 8)
        // A window change gives up the series call still open: its answer would be the old window.
        const open = callsTo(t.fake, "telemetry.series").slice(-1)[0]
        t.panel.windowS = 3600
        verify(t.fake.cancelled.indexOf(open.id) >= 0, "the old window's call is cancelled")
        compare(callsTo(t.fake, "telemetry.series").slice(-1)[0].args.resolution, "1s")
    }

    function valueRow(card, label) {
        return find(card, item => item.label === label)
    }

    function test_cpu_load_and_ram_wait_for_the_first_sample() { // spec: APP-127
        const t = makePanel()
        const cpu = named(t.panel, "cpuCard"), ram = named(t.panel, "ramCard")
        // Before the first sample the core's snapshot has no per-core load and no RAM total: a 0 % and a
        // 0 / 0 GiB would be readings that were never made.
        answer(t.fake, "telemetry.snapshot", emptySnapshot())
        verify(valueRow(cpu, "Load"), "the CPU card has a Load row")
        verify(!valueRow(cpu, "Load").visible, "no CPU load before a sample")
        verify(!valueRow(ram, "In use").visible, "no RAM figure before a sample")
        verify(!shows(t.panel, "0 / 0 GiB"), JSON.stringify(texts(t.panel)))
        // The rest of the snapshot still shows.
        verify(valueRow(cpu, "Package power").visible)
        verifyShows(t.panel, "unknown", "the whole system")
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot()})
        verify(valueRow(cpu, "Load").visible, "the CPU load shows after one sample")
        verify(valueRow(ram, "In use").visible, "and the RAM")
        verifyShows(cpu, "18 %", "CPU")
        verifyShows(ram, "41 / 64 GiB", "RAM")
    }

    function test_nothing_is_read_before_the_core_is_connected() { // spec: APP-127
        const fake = createTemporaryObject(fakeComponent, tc, {connection: "connecting"})
        const w = createTemporaryObject(panelWindow, tc, {core: fake})
        verify(w, "the panel's window")
        tryVerify(() => w.panel.width > 0)
        const count = tool => callsTo(fake, tool).length
        // A cold start: the calls would fail, and the panel would warn of a fault that is only the
        // connecting.
        compare(count("telemetry.snapshot"), 0)
        compare(count("telemetry.series"), 0)
        compare(count("telemetry.energy"), 0)
        compare(count("telemetry.jobs"), 0)
        compare(w.panel.problem, "")
        fake.connection = "ready"
        compare(count("telemetry.snapshot"), 1, "ready reads the snapshot")
        compare(count("telemetry.series"), 1)
        compare(count("telemetry.energy"), 4)
        compare(count("telemetry.jobs"), 1)
        answer(fake, "telemetry.snapshot", snapshot())
        answer(fake, "telemetry.series", {series: []})
        // And loaded, with the history in, a later ready reads nothing again.
        fake.connection = "reconnecting"
        fake.connection = "ready"
        compare(count("telemetry.snapshot"), 1)
        compare(count("telemetry.series"), 1)
    }

    function test_a_resync_before_ready_is_read_when_ready_comes() { // spec: APP-127
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot())
        answer(t.fake, "telemetry.series", {series: []})
        const count = tool => callsTo(t.fake, tool).length
        const before = {snapshot: count("telemetry.snapshot"), series: count("telemetry.series"),
                        energy: count("telemetry.energy"), jobs: count("telemetry.jobs")}
        // The event pump and the state watcher are separate: the new core's resync can arrive before
        // its ready, and nothing is read for it then.
        t.fake.connection = "reconnecting"
        t.fake.emit("telemetry", "resync_required", null)
        compare(count("telemetry.snapshot"), before.snapshot, "nothing is read while it isn't ready")
        t.fake.connection = "ready"
        compare(count("telemetry.snapshot"), before.snapshot + 1, "ready reads the snapshot")
        compare(count("telemetry.series"), before.series + 1, "and the history")
        compare(count("telemetry.energy"), before.energy + 4)
        compare(count("telemetry.jobs"), before.jobs + 1)
        // Read, so a later ready reads nothing again.
        answer(t.fake, "telemetry.snapshot", snapshot())
        answer(t.fake, "telemetry.series", {series: []})
        t.fake.connection = "reconnecting"
        t.fake.connection = "ready"
        compare(count("telemetry.snapshot"), before.snapshot + 1)
        compare(count("telemetry.series"), before.series + 1)
    }

    function test_history_that_failed_during_an_outage_is_read_again_when_the_core_is_back() { // spec: APP-129
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot())
        const count = () => callsTo(t.fake, "telemetry.series").length
        compare(count(), 1)
        // The connection drops with the history read open, and it fails.
        t.fake.connection = "reconnecting"
        verify(t.fake.respond(callsTo(t.fake, "telemetry.series")[0].id,
                              {status: "error", error: {code: "core.unreachable", message: "not connected"}}))
        verify(t.panel.problem.indexOf("The hardware history can't be read now") === 0, t.panel.problem)
        verifyShows(t.panel, "The hardware history can't be read now", "the banner")
        // The same core comes back: the history is read again, and the warning goes with it.
        t.fake.connection = "ready"
        compare(count(), 2, "ready reads the history again")
        answer(t.fake, "telemetry.series", {series: []})
        compare(t.panel.problem, "")
        verify(!shows(t.panel, "The hardware history"), "the banner is gone")
        // A history that landed is not read again on the next ready.
        t.fake.connection = "reconnecting"
        t.fake.connection = "ready"
        compare(count(), 2)
    }

    function test_a_window_picked_during_an_outage_reads_when_the_core_is_back() { // spec: APP-129
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot())
        answer(t.fake, "telemetry.series", {series: []})
        const count = () => callsTo(t.fake, "telemetry.series").length
        t.fake.connection = "reconnecting"
        t.panel.windowS = 3600
        // The connection banner says it: no call that would fail, and no warning on top of it.
        compare(count(), 1)
        compare(t.panel.problem, "")
        t.fake.connection = "ready"
        compare(count(), 2, "ready reads the window that was picked")
        const args = callsTo(t.fake, "telemetry.series")[1].args
        compare(args.resolution, "1s")
        compare(Date.parse(args.to) - Date.parse(args.from), 3600 * 1000 - 2000)
        answer(t.fake, "telemetry.series", {series: []})
        compare(t.panel.problem, "")
    }

    function test_a_snapshot_that_lands_does_not_hide_the_history_failing() { // spec: APP-129
        const t = makePanel()
        answer(t.fake, "telemetry.series", {series: []})
        t.panel.windowS = 3600
        verify(t.fake.respond(callsTo(t.fake, "telemetry.series")[1].id,
                              {status: "error", error: {code: "store.io", message: "no history"}}))
        verify(t.panel.problem !== "")
        answer(t.fake, "telemetry.snapshot", snapshot())
        verify(t.panel.problem !== "", "the history is still missing")
    }

    function test_a_snapshot_read_that_failed_after_the_first_load_clears_with_a_sample() { // spec: APP-127
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot())
        // A resync reads everything again, and the snapshot fails.
        t.fake.emit("telemetry", "resync_required", null)
        const reads = callsTo(t.fake, "telemetry.snapshot")
        compare(reads.length, 2)
        verify(t.fake.respond(reads[1].id, {status: "error", error: {code: "core.unreachable", message: "not connected"}}))
        verify(t.panel.problem.indexOf("The hardware can't be read now") === 0, t.panel.problem)
        // An older sample isn't a reading: the warning stays.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T11:59:00.000Z"})})
        verify(t.panel.problem !== "", "an older sample is no reading")
        // Samples are flowing again: the warning doesn't stay over live figures.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:05.000Z"})})
        compare(t.panel.problem, "")
        verify(!shows(t.panel, "The hardware can't be read now"), "the banner is gone")
    }

    function test_cards_claim_nothing_before_the_first_sample() { // spec: APP-127
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", emptySnapshot())
        const card = name => named(t.panel, name)
        for (const name of ["gpuCard", "ramCard", "disksCard", "networkCard"])
            verifyShows(card(name), "…", name)
        // A screen reader isn't left with an ellipsis: each says what it is.
        const words = {gpuCard: "GPU", ramCard: "RAM", disksCard: "Disks", networkCard: "Network"}
        for (const name in words) {
            const dots = find(card(name), item => item.visible && item.text === "…")
            verify(dots, name + " has its ellipsis")
            compare(LilShim.accessibleOf(dots).name, words[name] + ": not read yet", name)
            compare(dots.text, "…", "the visible text stays")
        }
        verify(!shows(card("gpuCard"), "No GPU reading"), "no GPU claim")
        verify(!shows(card("networkCard"), "No network adapter"), "no adapter claim")
        verify(!shows(card("disksCard"), "not measured"), "no size claim")
        // The first sample: the readings, and a PC with no GPU and no adapter says so.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({gpu: undefined, net: [],
                                                                            sizes: {}, ts: "2026-10-28T12:00:05.000Z"})})
        for (const name of ["gpuCard", "ramCard", "disksCard", "networkCard"])
            verify(!shows(card(name), "…"), name + " has its reading: " + JSON.stringify(texts(card(name))))
        verifyShows(card("gpuCard"), "No GPU reading", "GPU")
        verifyShows(card("networkCard"), "No network adapter reported.", "Network")
        verifyShows(card("disksCard"), "not measured", "Disks")
        verifyShows(card("ramCard"), "41 / 64 GiB", "RAM")
    }

    function test_the_keyboard_scrolls_the_figures() { // spec: APP-156
        const t = makePanel()
        t.w.height = 300
        answer(t.fake, "telemetry.snapshot", snapshot())
        const flick = named(t.panel, "figures")
        verify(flick, "the figures' scroll area")
        tryVerify(() => flick.contentHeight > 2 * flick.height + 40, 3000, "there is more than fits")
        verify(flick.activeFocusOnTab, "one tab stop")
        compare(LilShim.accessibleOf(flick).name, "Hardware figures")
        t.w.requestActivate()
        tryVerify(() => t.w.active, 3000)
        flick.forceActiveFocus()
        verify(named(t.panel, "figuresRing").visible, "the ring shows the scroll area has the focus")
        compare(flick.contentY, 0)
        keyClick(Qt.Key_Down)
        compare(flick.contentY, 40)
        keyClick(Qt.Key_Up)
        compare(flick.contentY, 0)
        keyClick(Qt.Key_PageDown)
        compare(flick.contentY, flick.height)
        keyClick(Qt.Key_End)
        compare(flick.contentY, flick.contentHeight - flick.height, "the energy table is reached")
        keyClick(Qt.Key_Home)
        compare(flick.contentY, 0)
    }

    function test_float_and_redock_keeps_hardware_state() { // spec: ARCH-116
        const fake = createTemporaryObject(fakeComponent, tc)
        const shell = createTemporaryObject(shellComponent, tc, {core: fake, stateDir: ""})
        shell.visible = true
        tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
        tryVerify(() => shell.docks.hardware.content && shell.docks.hardware.content.width > 0, 5000)
        const dock = shell.docks.hardware
        const panel = dock.content
        verify(String(panel).startsWith("HardwarePanel"), "the Hardware panel replaces its placeholder: " + panel)
        answer(fake, "telemetry.snapshot", snapshot())
        const zoom = find(panel, item => String(item).startsWith("LButton") && item.text === "24 h")
        panel.windowS = 24 * 3600
        verify(zoom.checked)
        const before = callsTo(fake, "telemetry.series").length
        dock.isFloating = true
        tryVerify(() => dock.isFloating && panel.Window.window && panel.Window.window !== shell, 5000,
                  "Hardware floats in its own window")
        verify(dock.content === panel, "the same panel item")
        compare(panel.windowS, 24 * 3600)
        verifyShows(named(panel, "gpuCard"), "63 %", "the floating panel")
        dock.isFloating = false
        tryVerify(() => panel.Window.window === shell, 5000, "Hardware docks back")
        verify(dock.content === panel, "still the same panel item")
        compare(panel.windowS, 24 * 3600)
        verifyShows(named(panel, "gpuCard"), "63 %", "the re-docked panel")
        compare(callsTo(fake, "telemetry.series").length, before, "nothing reloaded")
    }

    // The GPU with its PDH figures (telemetry::GpuView, Appendix H): a 16 GiB card nearly full, a
    // spill into shared memory, and three engines, the busiest of them the headline.
    function pdhGpu(over) {
        return Object.assign(snapshot().gpu, {
            memory: {dedicated_used_mib: 15565, shared_used_mib: 4300},
            engines: [{engtype: "3D", util_permille: 640}, {engtype: "Copy", util_permille: 20},
                      {engtype: "Compute 0", util_permille: 710}],
            headline_util: {permille: 710, source: "engines"}
        }, over || {})
    }

    function engineBars(root) {
        const out = []
        visitAll(root, item => { if (item.objectName === "engineBar" && item.visible) out.push(item) })
        return out
    }

    function test_memory_with_and_without_counters() { // spec: APP-127
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot({gpu: pdhGpu()}))
        const card = named(t.panel, "memoryCard")
        verify(card, "the GPU memory card")
        verify(card.visible, "shown with the counters read")
        compare(valueRow(card, "Dedicated").value, "15.2 / 16 GiB", "the dedicated memory of the card's total")
        compare(valueRow(card, "Shared").value, "4.2 GiB", "the shared memory in use")
        const bar = named(card, "dedicatedBar")
        compare(LilShim.accessibleOf(bar).role, Accessible.ProgressBar)
        compare(LilShim.accessibleOf(bar).name, "Dedicated GPU memory: 15.2 / 16 GiB")
        // One memory display: the GPU card's NVML Memory row gives way to the card.
        const gpu = named(t.panel, "gpuCard")
        verify(!valueRow(gpu, "Memory").visible, "no NVML Memory row beside the GPU memory card")
        verify(!shows(gpu, "9.5 / 16 GiB"), JSON.stringify(texts(gpu)))
        compare(walk.report(t.panel), [])

        // The counters can't be read: the card goes, nothing is guessed.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:01.000Z",
            gpu: pdhGpu({memory: null})})})
        verify(!card.visible, "hidden when the counters can't be read")
        verify(!shows(t.panel, "Shared"), JSON.stringify(texts(t.panel)))
        // NVML's Memory row is the memory again, so the figure is never lost.
        verify(valueRow(gpu, "Memory").visible, "the NVML Memory row without the counters")
        compare(valueRow(gpu, "Memory").value, "9.5 / 16 GiB")
        compare(walk.report(t.panel), [])
        // Read again.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:02.000Z",
            gpu: pdhGpu({memory: {dedicated_used_mib: 8192, shared_used_mib: 0}})})})
        verify(card.visible)
        verify(!valueRow(gpu, "Memory").visible)
        compare(valueRow(card, "Dedicated").value, "8 / 16 GiB")
        compare(valueRow(card, "Shared").value, "0 GiB", "a measured nothing is 0")
        // No GPU at all: no card either.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:03.000Z",
            gpu: undefined})})
        verify(!card.visible, "no GPU, no memory card")
    }

    function test_engine_strip_and_headline_source() { // spec: APP-127
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot({gpu: pdhGpu()}))
        const gpu = named(t.panel, "gpuCard")
        // The headline is the busiest engine's, not NVML's 63 %, and says so.
        compare(valueRow(gpu, "Load").value, "71 % (busiest engine)")
        const strip = named(gpu, "engineStrip")
        verify(strip && strip.visible, "the per-engine load strip")
        const bars = engineBars(strip)
        compare(bars.length, 3, "a bar per engine type, in the core's order")
        compare(LilShim.accessibleOf(bars[0]).role, Accessible.ProgressBar)
        compare(bars.map(b => LilShim.accessibleOf(b).name),
                ["3D engine: 64 %", "Copy engine: 2 %", "Compute 0 engine: 71 %"])
        verifyShows(strip, "Compute 0", "the strip")
        verifyShows(strip, "64 %", "the strip")
        compare(walk.report(t.panel), [])

        // An engine type is the system's text: through shownText, as plain text.
        const name = "<b>X</b>" + "q".repeat(60)
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:01.000Z",
            gpu: pdhGpu({engines: [{engtype: name, util_permille: 300}], headline_util: {permille: 300, source: "engines"}})})})
        compare(engineBars(strip).length, 1)
        verifyLiteral(strip, "<b>X</b>", "an engine type")
        verify(!shows(strip, name), "the engine type is shown through shownText")
        compare(valueRow(gpu, "Load").value, "30 % (busiest engine)")

        // The counters can't be read: NVML's utilisation is the headline, and there is no strip.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:02.000Z",
            gpu: pdhGpu({memory: null, engines: null, headline_util: {permille: 630, source: "nvml"}})})})
        compare(valueRow(gpu, "Load").value, "63 % (NVML)")
        verify(!strip.visible, "no strip without the engine counters")
        compare(engineBars(t.panel).length, 0)
        // The state where the counters can't be read passes the walk too.
        compare(walk.report(t.panel), [])
    }

    function test_spill_alert_raise_and_clear() { // spec: APP-132
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot({gpu: pdhGpu()}))
        const strip = named(t.panel, "alertsStrip")
        // A cleared alert is held a minute; shortened here.
        strip.holdMs = 300
        // The core's `gpu_spill` (telemetry::AlertView): its kind is `spill`.
        const spill = above => ({id: "gpu_spill", kind: "spill", value: above, since: "2026-10-28T12:00:05.000Z",
                                 job_id: "j_0123456789", pid: 4100, above_idle_mib: above, margin_mib: 512})
        t.fake.emit("telemetry", "event", {kind: "alert", alert: spill(4988)})
        tryVerify(() => strip.visible, 2000, "the alert shows the strip")
        verifyShows(strip, "Spilling to system RAM", "the alert")
        verifyShows(strip, "job j_0123456789", "the alert's job")
        verifyShows(strip, "4,988 MiB above idle", "how far above idle")
        compare(strip.activeKinds(), ["spill"])
        compare(banners(strip).length, 1)
        const a = LilShim.accessibleOf(banners(strip)[0])
        compare(a.role, Accessible.AlertMessage)
        verify(/^Spilling to system RAM: job j_0123456789, 4,988 MiB above idle/.test(a.name), a.name)
        compare(walk.report(t.panel), [])

        // Cleared by its event: held as cleared, then gone.
        t.fake.emit("telemetry", "event", {kind: "alert_cleared", id: "gpu_spill"})
        compare(strip.activeKinds(), [])
        verifyShows(strip, "Cleared at", "the cleared alert says so while it is held")
        tryVerify(() => !strip.visible, 3000, "the cleared alert goes after its hold")

        // Raised by a sample's alerts, the state.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:06.000Z",
            gpu: pdhGpu(), alerts: [spill(5120)]})})
        tryVerify(() => strip.visible, 2000)
        verifyShows(strip, "5,120 MiB above idle", "the alert from a sample")

        // The counters can't be read: no spill alert, even one the core still lists.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:07.000Z",
            gpu: pdhGpu({memory: null}), alerts: [spill(5120)]})})
        verify(!shows(t.panel, "Spilling"), JSON.stringify(texts(t.panel)))
        compare(strip.activeKinds(), [])
        verify(!strip.visible, "no strip for a hidden alert")
        t.fake.emit("telemetry", "event", {kind: "alert", alert: spill(5200)})
        verify(!shows(t.panel, "Spilling"), "nor from an alert event")
        // Read again: the next sample's alerts show it.
        t.fake.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-28T12:00:08.000Z",
            gpu: pdhGpu(), alerts: [spill(5200)]})})
        tryVerify(() => strip.visible, 2000)
        verifyShows(strip, "5,200 MiB above idle", "shown again with the counters")
    }

    function test_the_panel_passes_the_accessibility_walk() { // spec: APP-156
        const t = makePanel()
        answer(t.fake, "telemetry.snapshot", snapshot({
            alerts: [{id: "gpu_temperature", kind: "temperature", value: 88, since: "2026-10-28T12:00:05.000Z"}],
            gpu_users: [{pid: 4100, name: "comfyui", vram_local_mib: 6144, role: "comfyui"}]}))
        for (const c of callsTo(t.fake, "telemetry.energy"))
            t.fake.respond(c.id, {status: "ok", structured: {from: c.args.from, to: c.args.to,
                gpu_mj: 1, cpu_mj: 1, system_mj: 2, measured: {gpu: true, cpu: true}}})
        verify(walk.interactiveCount(t.panel) >= 14, "the walk visits the window buttons and the charts: "
               + walk.interactiveCount(t.panel))
        compare(walk.report(t.panel), [])
        verify(t.panel.chartTiles.length >= 8, t.panel.chartTiles.length + " charts")
        for (const tile of t.panel.chartTiles) {
            const a = LilShim.accessibleOf(tile)
            compare(a.role, Accessible.Chart, tile.label)
            verify(/ chart/.test(a.name), "the chart's name says chart: " + a.name)
        }
    }
}
