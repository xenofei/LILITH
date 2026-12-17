// NotesBridge (plan 4e, Task 8): a finished pick becomes a saved draft with its window's picture,
// a crop per pick, the context, the recent events, the build stamp and, when the core answers, its
// recent diagnostics; the list model shows it, and the owner's moves go through lil-notes. CMake
// runs this suite at QT_SCALE_FACTOR=1.5 on a large offscreen screen, so the crops and picture
// rects are checked in device pixels and a 2400 x 1350 window fits.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim

TestCase {
    id: tc
    name: "NotesCapture"
    when: windowShown

    Component {
        id: fakeComponent
        FakeCore {
            sourceCommit: "0123456789abcdef0123456789abcdef01234567"
            sourceDirty: true
            planBranch: "plan-4e"
            sourceStamped: true
        }
    }

    Component {
        id: unstampedComponent
        FakeCore {}
    }

    Component {
        id: logComponent
        EventLogModel {}
    }

    Component {
        id: bridgeComponent
        NotesBridge {}
    }

    // A window with a button-like text and a picture, at logical (20, 30) 200 x 100 for the
    // picture, and a picture that fails to load.
    Component {
        id: smallWindow
        Window {
            width: 400
            height: 300
            visible: true
            color: "white"
            property alias picture: picture
            property alias label: label
            property alias swatch: swatch
            Rectangle { id: swatch; width: 64; height: 32; color: "#c04080" }
            Image { id: picture; x: 20; y: 30; width: 200; height: 100 }
            // A picture that never loads: not one of the window's pictures.
            Image { x: 250; y: 30; width: 40; height: 40; source: "missing-picture.png" }
            Text { id: label; x: 20; y: 200; text: "Save the take" }
        }
    }

    // The timing test's window: 2400 x 1350 logical (3600 x 2025 at 1.5), full of rows of text,
    // with a picture.
    Component {
        id: largeWindow
        Window {
            width: 2400
            height: 1350
            visible: true
            color: "#16181d"
            property alias picture: picture
            property alias firstLabel: grid.firstLabel
            Image { id: picture; x: 1200; y: 100; width: 1000; height: 1000; fillMode: Image.Stretch }
            Grid {
                id: grid
                property Item firstLabel: repeater.count > 0 ? repeater.itemAt(0) : null
                columns: 6
                spacing: 8
                Repeater {
                    id: repeater
                    model: 240
                    Text { text: "Row " + index + ": a line of text"; color: "#e3e5ea"; width: 180 }
                }
            }
        }
    }

    // A PNG of `swatch` in a new folder, for an Image to show.
    function swatchFile(w) {
        const path = TestFiles.newDir("swatch") + "/swatch.png"
        let saved = false
        w.swatch.grabToImage(r => { saved = r.saveToFile(path) })
        tryVerify(() => saved, 2000, "the swatch was written")
        return "file:///" + path.replace(/\\/g, "/")
    }

    function make(unstamped) {
        const core = createTemporaryObject(unstamped ? unstampedComponent : fakeComponent, tc)
        const log = createTemporaryObject(logComponent, tc, {core: core})
        const dir = TestFiles.newDir("notes")
        const logDir = TestFiles.newDir("logs")
        const notes = createTemporaryObject(bridgeComponent, tc,
                                            {core: core, eventLog: log, shim: LilShim, dir: dir, logDir: logDir})
        return {core: core, log: log, notes: notes, dir: dir}
    }

    function context() {
        return {visiblePanels: ["browser", "inspector"], workspaceId: "ws_example",
                selection: {assetId: "as_one", version: "v2"}, reviewView: null, filter: null,
                theme: "dark", window: {w: 400, h: 300, scale: 1.5}}
    }

    function test_capture_saves_a_draft_with_crops_and_context() { // spec: QA-093
        const t = make()
        for (let i = 0; i < 60; ++i)
            t.core.emit("jobs", "event", {kind: "job", job: {job_id: "j" + i, status: "queued"}})
        const w = createTemporaryObject(smallWindow, tc)
        w.picture.source = swatchFile(w)
        tryVerify(() => w.picture.status === Image.Ready, 2000)
        waitForRendering(w.contentItem)
        compare(w.picture.Screen.devicePixelRatio, 1.5, "the suite runs at QT_SCALE_FACTOR=1.5")

        const picks = [LilShim.describeItem(w.label), LilShim.describeItem(w.picture)]
        const id = t.notes.capture(JSON.stringify(picks), JSON.stringify(context()), "change")
        verify(id.startsWith("dn_"), id)
        compare(t.notes.error, "")

        // The pictures: the window and a crop per pick, in the draft's folder.
        const files = TestFiles.list(t.dir + "/" + id)
        for (const f of ["note.json", "state.json", "window-1.png", "pick-1.png", "pick-2.png"])
            verify(files.indexOf(f) >= 0, f + " in " + files)
        compare(files.filter(f => f.endsWith(".tmp")), [], "each picture is renamed into place")

        let saved = JSON.parse(t.notes.noteJson(id))
        const note = saved.note
        compare(saved.state.state, "draft")
        compare(note.kind, "change")
        compare(note.capture_failed, false)
        compare(note.windows.length, 1)
        compare(note.windows[0].file, "window-1.png")
        // The picture's rect in device pixels: logical (20, 30) 200 x 100 times 1.5.
        compare(note.windows[0].picture_rects, [{x: 30, y: 45, width: 300, height: 150}])
        compare(note.picks.length, 2)
        compare(note.picks[0].qml_type, "Text")
        compare(note.picks[0].visible_text, "Save the take")
        compare(note.picks[0].window, 1)
        compare(note.picks[0].crop, "pick-1.png")
        compare(note.picks[1].qml_type, "Image")
        compare(note.picks[1].rect, {x: 30, y: 45, width: 300, height: 150})
        compare(note.picks[1].crop, "pick-2.png")
        // P4e-R4a: the file: URL of a file in the checkout maps to its repo path.
        compare(note.picks[0].source.file, "apps/lil-ui-kit/tests/tst_notes_capture.qml")
        compare(note.picks[0].source.unmapped, false)

        // The context in note.json's names, the build stamp from the core, the last 50 events.
        compare(note.context.visible_panels, ["browser", "inspector"])
        compare(note.context.workspace_id, "ws_example")
        compare(note.context.selection, {asset_id: "as_one", version: "v2"})
        compare(note.context.theme, "dark")
        compare(note.context.window, {w: 400, h: 300, scale: 1.5})
        compare(note.build.commit, "0123456789abcdef0123456789abcdef01234567")
        compare(note.build.dirty, true)
        compare(note.build.plan_branch, "plan-4e")
        compare(note.recent.events.length, 50)
        verify(JSON.stringify(note.recent.events[49]).indexOf("j59") >= 0, "the newest event is last")
        compare(note.recent.log, null, "only a broken note takes the app log")

        // The core is asked for its recent diagnostics; the answer lands in the draft.
        const asked = t.core.calls.filter(c => c.name === "diagnostics.recent")
        compare(asked.length, 1)
        compare(asked[0].args, {limit: 20})
        t.core.respond(asked[0].id, {status: "ok", structured: {errors: [{code: "e.one", message: "it broke"}]}})
        saved = JSON.parse(t.notes.noteJson(id))
        compare(saved.note.recent.diagnostics, [{code: "e.one", message: "it broke"}])

        // The list model shows the draft.
        compare(t.notes.rowCount(), 1)
        compare(t.notes.get(0).noteId, id)
        compare(t.notes.get(0).state, "draft")

        // The owner's text as written, then send.
        verify(t.notes.save(id, "Make this button say Keep", "change", "small"), t.notes.error)
        compare(JSON.parse(t.notes.noteJson(id)).note.text, "Make this button say Keep")
        verify(t.notes.send(id), t.notes.error)
        compare(JSON.parse(t.notes.noteJson(id)).state.state, "queued")
        compare(t.notes.get(0).state, "queued")
        // A move the state machine refuses is refused, in words.
        verify(!t.notes.approve(id))
        verify(t.notes.error !== "")
    }

    function test_a_gone_window_still_saves_the_note() { // spec: QA-093
        const t = make()
        const w = createTemporaryObject(smallWindow, tc)
        waitForRendering(w.contentItem)
        const picks = [LilShim.describeItem(w.label)]
        w.destroy()
        wait(50)
        const id = t.notes.capture(JSON.stringify(picks), JSON.stringify(context()), "broken")
        verify(id.startsWith("dn_"), id)
        verify(t.notes.error !== "", "the failure is said")
        const note = JSON.parse(t.notes.noteJson(id)).note
        compare(note.capture_failed, true)
        compare(note.windows[0].file, "")
        compare(note.picks[0].crop, null)
        verify(t.notes.save(id, "It froze", "broken", "small"), t.notes.error)
        verify(t.notes.send(id), t.notes.error)
    }

    // ARCH-121: the Claude Code profile labels and folders the app gives are scrubbed too.
    function test_profile_labels_given_are_scrubbed() { // spec: ARCH-121
        const t = make()
        t.notes.profileLabels = ["Work account"]
        t.notes.profileFolders = ["D:/claude/work-cfg"]
        const w = createTemporaryObject(smallWindow, tc)
        w.label.text = "Work account in D:/claude/work-cfg/settings.json"
        waitForRendering(w.contentItem)
        const id = t.notes.capture(JSON.stringify([LilShim.describeItem(w.label)]), JSON.stringify(context()), "change")
        verify(id.startsWith("dn_"), id)
        compare(JSON.parse(t.notes.noteJson(id)).note.picks[0].visible_text, "<redacted> in <redacted>/settings.json")
    }

    // QA-097: a build with no source stamp makes every note big, whatever the panel asks for.
    function test_an_unstamped_build_makes_every_note_big() { // spec: QA-097
        const t = make(true)
        compare(t.core.sourceCommit, "")
        const w = createTemporaryObject(smallWindow, tc)
        waitForRendering(w.contentItem)
        const id = t.notes.capture(JSON.stringify([LilShim.describeItem(w.label)]), JSON.stringify(context()), "change")
        let note = JSON.parse(t.notes.noteJson(id)).note
        compare(note.build.commit, null)
        compare(note.size, "big")
        verify(note.size_reason.indexOf("no source stamp") >= 0, note.size_reason)
        verify(t.notes.save(id, "Keep it", "change", "small"), t.notes.error)
        const saved = JSON.parse(t.notes.noteJson(id))
        compare(saved.note.size, "big")
        compare(saved.state.size, "big")
    }

    // The note's state.json set by hand (the worker's or the orchestrator's moves, test only).
    function putState(dir, id, state) {
        const path = dir + "/" + id + "/state.json"
        const record = JSON.parse(TestFiles.read(path))
        record.state = state
        record.by = "worker"
        verify(TestFiles.write(path, JSON.stringify(record)), path)
    }

    // "Resend with pictures masked" blacks out exactly the picture rects, in the window's picture
    // and in each crop, and requeues the note masked; the app's other moves stay the owner's.
    function test_resend_masked_blacks_only_the_picture_rects() { // spec: QA-093, QA-092
        const t = make()
        const w = createTemporaryObject(smallWindow, tc)
        w.picture.source = swatchFile(w)
        tryVerify(() => w.picture.status === Image.Ready, 2000)
        waitForRendering(w.contentItem)
        const id = t.notes.capture(JSON.stringify([LilShim.describeItem(w.label), LilShim.describeItem(w.picture)]),
                                   JSON.stringify(context()), "change")
        verify(t.notes.save(id, "Fix it", "change", "small"), t.notes.error)
        verify(t.notes.send(id), t.notes.error)
        const folder = t.dir + "/" + id
        // The picture is at device (30, 45) 300 x 150.
        const black = 0xff000000
        const inside = [100, 100], outside = [500, 400]
        compare(TestFiles.pixel(folder + "/window-1.png", inside[0], inside[1]), 0xffc04080)
        compare(TestFiles.pixel(folder + "/window-1.png", outside[0], outside[1]), 0xffffffff)

        // Not refused yet: refused, and nothing written.
        verify(!t.notes.resendMasked(id))
        verify(t.notes.error !== "")
        compare(TestFiles.list(folder).filter(f => f.indexOf("masked") >= 0), [])

        putState(t.dir, id, "refused")
        verify(t.notes.resendMasked(id), t.notes.error)
        compare(TestFiles.pixel(folder + "/window-1.masked.png", inside[0], inside[1]), black)
        compare(TestFiles.pixel(folder + "/window-1.masked.png", 30, 45), black)
        compare(TestFiles.pixel(folder + "/window-1.masked.png", 329, 194), black)
        compare(TestFiles.pixel(folder + "/window-1.masked.png", 100, 195), 0xffffffff)
        compare(TestFiles.pixel(folder + "/window-1.masked.png", outside[0], outside[1]), 0xffffffff)
        // The picture's crop is all picture; the label's has none.
        compare(TestFiles.pixel(folder + "/pick-2.masked.png", 5, 5), black)
        compare(TestFiles.pixel(folder + "/pick-1.masked.png", 1, 1), TestFiles.pixel(folder + "/pick-1.png", 1, 1))
        verify(TestFiles.pixel(folder + "/pick-1.png", 1, 1) !== black)
        const state = JSON.parse(t.notes.noteJson(id)).state
        compare(state.state, "queued")
        compare(state.masked, true)
        compare(state.by, "app")

        // The worker's and the orchestrator's moves are refused, and the note left as it was.
        verify(!t.notes.approve(id))
        verify(t.notes.error !== "")
        putState(t.dir, id, "running")
        verify(!t.notes.makeBig(id), "making a running note big is the worker's move")
        compare(JSON.parse(t.notes.noteJson(id)).state.state, "running")
        const big = t.notes.capture("[]", JSON.stringify(context()), "idea")
        verify(t.notes.save(big, "Later", "idea", "big"), t.notes.error)
        verify(t.notes.send(big), t.notes.error)
        verify(!t.notes.reject(big), "dropping a queued big note is the orchestrator's move")
        verify(t.notes.error.indexOf("orchestrator") >= 0, t.notes.error)
        compare(JSON.parse(t.notes.noteJson(big)).state.state, "queued")
    }

    // P4e-R8: while `polling`, a change another program makes is seen within about 3 s; after,
    // none is.
    function test_polling_sees_changes_only_while_on() { // spec: QA-092
        const dir = TestFiles.newDir("notes")
        const watcher = createTemporaryObject(bridgeComponent, tc, {dir: dir})
        const writer = createTemporaryObject(bridgeComponent, tc, {dir: dir})
        compare(watcher.rowCount(), 0)
        watcher.polling = true
        writer.capture("[]", JSON.stringify(context()), "idea")
        const t0 = Date.now()
        tryVerify(() => watcher.rowCount() === 1, 3000, "the new note is seen")
        verify(Date.now() - t0 <= 3000)
        watcher.polling = false
        writer.capture("[]", JSON.stringify(context()), "idea")
        wait(2600)
        compare(watcher.rowCount(), 1, "nothing is read while polling is off")
    }

    function test_a_destroyed_polling_bridge_leaves_no_call_behind() { // spec: QA-092
        failOnWarning(/./)
        const dir = TestFiles.newDir("notes")
        const bridge = bridgeComponent.createObject(tc, {dir: dir})
        bridge.polling = true
        bridge.destroy()
        wait(2600)
        const other = createTemporaryObject(bridgeComponent, tc, {dir: dir})
        compare(other.rowCount(), 0)
    }

    // A broken note asks the event log for its newest 200 rows; a change for 50.
    function test_broken_takes_200_events() { // spec: QA-093
        const t = make()
        for (let i = 0; i < 250; ++i)
            t.core.emit("jobs", "event", {kind: "job", job: {job_id: "j" + i, status: "queued"}})
        const broken = JSON.parse(t.notes.noteJson(t.notes.capture("[]", JSON.stringify(context()), "broken"))).note
        compare(broken.recent.events.length, 200)
        verify(JSON.stringify(broken.recent.events[0]).indexOf("j50") >= 0, "the oldest kept is the 51st")
        const change = JSON.parse(t.notes.noteJson(t.notes.capture("[]", JSON.stringify(context()), "change"))).note
        compare(change.recent.events.length, 50)
    }

    // The machine is under load when 10 timers of 20 ms come late by more than 15 ms on average.
    function lateness() {
        let late = 0
        for (let i = 0; i < 10; ++i) {
            const t0 = Date.now()
            wait(20)
            late += Date.now() - t0 - 20
        }
        return late / 10
    }

    function test_capture_of_a_large_window_is_under_one_second() { // spec: QA-093
        const t = make()
        const w = createTemporaryObject(largeWindow, tc)
        const small = createTemporaryObject(smallWindow, tc)
        w.picture.source = swatchFile(small)
        tryVerify(() => w.picture.status === Image.Ready, 2000)
        tryVerify(() => w.firstLabel !== null, 2000)
        waitForRendering(w.contentItem)
        compare(w.width, 2400)
        compare(w.height, 1350)
        compare(w.contentItem.Screen.devicePixelRatio, 1.5)
        const picks = JSON.stringify([LilShim.describeItem(w.firstLabel), LilShim.describeItem(w.picture)])
        let best = Infinity
        for (let i = 0; i < 3; ++i) {
            const t0 = Date.now()
            const id = t.notes.capture(picks, JSON.stringify(context()), "change")
            best = Math.min(best, Date.now() - t0)
            verify(id.startsWith("dn_"), id)
            compare(t.notes.error, "")
        }
        console.log("NotesCapture: a capture of a 3600 x 2025 window took " + best + " ms (best of 3)")
        if (best >= 1000) {
            const late = lateness()
            if (late > 15)
                skip("the machine is under load (timers late by " + late + " ms on average): the capture took " + best + " ms")
        }
        verify(best < 1000, "the capture took " + best + " ms")
    }
}
