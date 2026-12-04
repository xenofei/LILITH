// grab_hardware_memory: the Hardware panel's GPU memory, per-engine load and spill alert offscreen
// at 1280 x 800, saved for the reviewer in the grab folder (LIL_GRAB_DIR, else CMake's
// build/<preset>/grabs): hardware-memory.png (a 16 GiB card nearly full, several GiB spilled into
// shared memory, three engines and the "Spilling to system RAM" alert) and
// hardware-memory-unread.png (the counters can't be read: no memory card, no engine strip, NVML's
// load as the headline). Each grab must have the window's size and not be one flat colour. The
// data is a fixture; the core is FakeCore.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit

TestCase {
    id: tc
    name: "GrabHardwareMemory"
    when: windowShown
    width: 200
    height: 100

    Component {
        id: fakeComponent
        FakeCore {}
    }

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

    // A machine generating: the card's 16 GiB nearly full and 5.2 GiB spilled into shared memory,
    // the compute engine busiest.
    function snapshot(ts) {
        const cores = []
        for (let i = 0; i < 16; ++i)
            cores.push(Math.round(120 + 600 * Math.abs(Math.sin(i * 1.7))))
        return {
            ts: new Date(ts).toISOString(),
            gpu: {name: "Test GPU", driver: "999.99", util_pct: 91, power_mw: 301000, temp_c: 74,
                  sm_clock_mhz: 2610, mem_clock_mhz: 10501, fan_pct: 58, throttle: ["sw_power_cap"],
                  vram_total_mib: 16384, vram_used_mib: 15872, measured: true,
                  memory: {dedicated_used_mib: 15770, shared_used_mib: 5340},
                  engines: [{engtype: "3D", util_permille: 120}, {engtype: "Copy", util_permille: 340},
                            {engtype: "Compute 0", util_permille: 940}],
                  headline_util: {permille: 940, source: "engines"}},
            processes: [],
            cpu: {util_permille: 240, per_core_permille: cores, package_power_mw: 71000, measured: true},
            ram: {total_mib: 65536, used_mib: 47104},
            disks: [{volume: "C:\\", free_mib: 122880}, {volume: "D:\\", free_mib: 512000}],
            sizes: {workspace_mib: 12288, models_mib: 175104},
            net: [{adapter: "Ethernet", rx_bps: 1200000, tx_bps: 40000}],
            system_power_mw: 446000,
            system_parts: [{part: "gpu", mw: 301000, measured: "measured"},
                           {part: "cpu", mw: 71000, measured: "measured"},
                           {part: "rest", mw: 74000, measured: "estimated"}],
            alerts: [{id: "gpu_spill", kind: "spill", value: 4988, since: new Date(ts - 40000).toISOString(),
                      job_id: "j_7f3a9c21", pid: 4100, above_idle_mib: 4988, margin_mib: 512}],
            gpu_users: [{pid: 4100, name: "comfyui", vram_local_mib: 14800, sm_permille: 930, role: "comfyui"},
                        {pid: Hardware.pid, name: "app", vram_local_mib: 512, role: "app"}]
        }
    }

    // Each metric over the call's range, a wave.
    function series(args) {
        const from = Date.parse(args.from), to = Date.parse(args.to)
        const step = args.resolution === "1s" ? 1000 : 60000
        const scale = {"gpu.util": 100, "gpu.vram_used": 16384, "gpu.temp": 90, "gpu.power": 350000,
                       "cpu.util": 1000, "cpu.power": 120000, "ram.used": 65536, "system.power": 550000,
                       "net.rx": 3000000, "net.tx": 400000}
        return {series: args.metrics.map((m, k) => {
            const points = []
            for (let ts = from, i = 0; ts <= to; ts += step, ++i) {
                const v = scale[m] * (0.55 + 0.25 * Math.sin(i / (25 + 7 * k)) + 0.08 * Math.sin(i / 3.1))
                points.push([new Date(ts).toISOString(), Math.round(v * 0.9), Math.round(v), Math.round(Math.min(scale[m], v * 1.05))])
            }
            return {metric: m, points: points}
        })}
    }

    function energyOf(args) {
        const span = Date.parse(args.to) - Date.parse(args.from)
        const mj = Math.round(span / 1000 * 446000)
        return {from: args.from, to: args.to, gpu_mj: Math.round(mj * 0.67), cpu_mj: Math.round(mj * 0.16),
                system_mj: mj, measured: {gpu: true, cpu: true}}
    }

    function answerAll(fake, tool, make) {
        for (const c of fake.calls.filter(c => c.name === tool))
            fake.respond(c.id, {status: "ok", structured: make(c.args)})
    }

    function distinctColours(img) {
        const seen = {}
        let n = 0
        for (let gy = 0; gy < 32; ++gy) {
            for (let gx = 0; gx < 32; ++gx) {
                const key = String(img.pixel(Math.floor((gx + 0.5) * img.width / 32),
                                             Math.floor((gy + 0.5) * img.height / 32)))
                if (!seen[key]) {
                    seen[key] = true
                    ++n
                }
            }
        }
        return n
    }

    function save(w, name) {
        wait(300)
        compare(Qt.application.font.family, Theme.fontFamily, "the grab shows the theme's face")
        const img = grabImage(w.contentItem)
        compare(img.width, Math.round(w.width * w.devicePixelRatio))
        compare(img.height, Math.round(w.height * w.devicePixelRatio))
        const colours = distinctColours(img)
        verify(colours >= 4, "the grab has " + colours + " distinct colours")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/" + name)
        verify(TestFiles.list(dir).indexOf(name) >= 0, "saved in " + dir)
    }

    function show(s) {
        const fake = createTemporaryObject(fakeComponent, tc)
        const w = createTemporaryObject(panelWindow, tc, {core: fake})
        tryVerify(() => w.panel.width > 0)
        answerAll(fake, "telemetry.snapshot", () => s)
        answerAll(fake, "telemetry.series", series)
        answerAll(fake, "telemetry.energy", energyOf)
        answerAll(fake, "telemetry.jobs", () => ({jobs: []}))
        return w
    }

    function test_grab_hardware_memory() { // spec: APP-127, APP-132
        save(show(snapshot(Date.now())), "hardware-memory.png")
    }

    function test_grab_hardware_memory_unread() { // spec: APP-127, APP-132
        const s = snapshot(Date.now())
        s.gpu.memory = null
        s.gpu.engines = null
        s.gpu.headline_util = {permille: 910, source: "nvml"}
        s.alerts = []
        save(show(s), "hardware-memory-unread.png")
    }
}
