// grab_libraries: the Libraries panel (APP-078, Appendix J "Libraries") offscreen, saved as
// <grab dir>/libraries-<state>.png (LIL_GRAB_DIR, else CMake's build/<preset>/grabs) for the reviewer,
// on FakeCore's scripted answers: the panel alone at the shell's 1280 x 800 with a swatch selected and
// its data shown, with a rename under way, with no workspace open (personal resources), with its list
// read failed, with a kind that has none, with Delete's confirmation open, and the panel opened from
// the shell (the Default layout leaves it closed, so it comes up in a window of its own). Each grab
// must have its window's size (the shell's 1280 x 800 but for that last one) and not be one flat
// colour.
import QtQuick
import QtTest
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "GrabLibraries"
    when: windowShown
    width: 200
    height: 100

    Component {
        id: fakeComponent
        FakeCore {
            project: "sketchbook"
        }
    }

    Component {
        id: shimComponent
        QtObject {
            function showInExplorer(path) { return true }
        }
    }

    Component {
        id: panelComponent
        Window {
            id: host
            required property var core
            readonly property alias panel: libraries
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            LibrariesPanel {
                id: libraries
                anchors.fill: parent
                core: host.core
                title: "Libraries"
                shim: shimComponent.createObject(host)
                personalRoot: "C:/lil-test/roaming/LILITH-test/resources"
            }
        }
    }

    Component {
        id: shellComponent
        ShellWindow {}
    }

    property var answered: ({})

    readonly property var rows: [
        {kind: "swatch", id: "harbour-teal", name: "Harbour teal", scope: "workspace", updated: "2026-11-30T09:15:00Z"},
        {kind: "swatch", id: "sand", name: "Wet sand", scope: "workspace", updated: "2026-11-29T16:02:00Z"},
        {kind: "swatch", id: "sea", name: "Sea glass", scope: "workspace", updated: "2026-11-27T11:40:00Z"},
        {kind: "swatch", id: "sea", name: "Sea glass (mine)", scope: "personal", updated: "2026-11-28T18:40:00Z"},
        {kind: "palette", id: "dusk", name: "Dusk over the harbour", scope: "workspace", updated: "2026-11-26T20:10:00Z"},
        {kind: "palette", id: "night", name: "Night market", scope: "personal", updated: "2026-11-20T21:00:00Z"},
        {kind: "style_preset", id: "ink-wash", name: "Ink wash", scope: "personal", updated: "2026-11-18T10:30:00Z"},
        {kind: "model_profile", id: "sdxl-base", name: "SDXL base", scope: "personal", updated: "2026-11-02T08:00:00Z"},
        {kind: "workflow", id: "upscale-2x", name: "Upscale 2x", scope: "workspace", updated: "2026-11-12T14:22:00Z"}
    ]
    readonly property var tealData: ({hex: "#2f8f8a", rgb: [47, 143, 138], space: "srgb",
                                      notes: "Picked from the harbour series, plate 3.", tags: ["cool", "sea", "harbour"]})

    function init() {
        answered = {}
        tryVerify(() => {
            const kddw = JSON.parse(DockLayout.serialize())
            return DockLayout.mainWindows().length === 0
                   && !(Array.isArray(kddw.allDockWidgets) && kddw.allDockWidgets.length > 0)
        }, 5000, "the earlier shell's docks are gone")
    }

    function answer(core, name, outcome) {
        let call = null
        tryVerify(() => (call = core.calls.find(c => c.name === name && !answered[c.id]) || null) !== null, 5000, name)
        answered[call.id] = true
        verify(core.respond(call.id, outcome))
        return call
    }

    function getAnswer(r, data) {
        return Shapes.tool({resource: {schema_version: 1, kind: r.kind, id: r.id, name: r.name, created: "2026-11-01T08:00:00Z",
                                       updated: r.updated, data: data},
                            path: r.kind + "/" + r.id + ".json", scope: r.scope})
    }

    function distinctColours(img) {
        const seen = {}
        let n = 0
        for (let y = 0; y < img.height; y += 7) {
            for (let x = 0; x < img.width; x += 7) {
                const c = String(img.pixel(x, y))
                if (!seen[c]) {
                    seen[c] = true
                    ++n
                }
            }
        }
        return n
    }

    function save(win, state, anySize) {
        wait(300)
        if (!anySize)
            compare(win.width, 1280)
        const img = grabImage(win.contentItem)
        const dpr = win.devicePixelRatio
        compare(img.width, Math.round(win.width * dpr))
        compare(img.height, Math.round(win.height * dpr))
        verify(distinctColours(img) >= 3, "not one flat colour")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/libraries-" + state + ".png")
        verify(TestFiles.list(dir).indexOf("libraries-" + state + ".png") >= 0)
    }

    function makeCore(workspace) {
        return fakeComponent.createObject(tc, {workspace: workspace})
    }

    // The panel's window, active, so the keyboard focus shows its ring as it does on screen.
    function makeHost(core) {
        const host = createTemporaryObject(panelComponent, tc, {core: core})
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the window is active")
        return host
    }

    // The panel shown, its list in, and the first row selected with its data.
    function selected(core, listRows) {
        const host = makeHost(core)
        host.panel.shown = true
        answer(core, "resource.list", Shapes.tool({resources: listRows}))
        tryVerify(() => host.panel.fresh, 5000)
        const first = host.panel.kindRows[0]
        host.panel.select(first)
        answer(core, "resource.get", getAnswer(first, tealData))
        tryVerify(() => host.panel.detail !== null, 5000)
        host.panel.resourceList.forceActiveFocus(Qt.TabFocusReason)
        return host
    }

    function test_grab_selected() { // spec: APP-078
        const core = makeCore({id: "ws1", path: "D:/art/harbor"})
        save(selected(core, rows), "selected")
    }

    function test_grab_renaming() { // spec: APP-078
        const core = makeCore({id: "ws1", path: "D:/art/harbor"})
        const host = selected(core, rows)
        host.panel.view.startRename()
        host.panel.view.nameField.text = "Harbour teal, plate 3"
        save(host, "renaming")
    }

    function test_grab_no_workspace() { // spec: APP-078
        const core = makeCore(null)
        save(selected(core, rows.filter(r => r.scope === "personal")), "no-workspace")
    }

    function test_grab_read_failed() { // spec: APP-078
        const core = makeCore({id: "ws1", path: "D:/art/harbor"})
        const host = makeHost(core)
        host.panel.shown = true
        answer(core, "resource.list", Shapes.refusal("store.io", "The resources folder can't be read now."))
        tryVerify(() => host.panel.readAgainButton.visible, 5000)
        save(host, "read-failed")
    }

    function test_grab_kind_with_none() { // spec: APP-078
        const core = makeCore({id: "ws1", path: "D:/art/harbor"})
        const host = makeHost(core)
        host.panel.shown = true
        answer(core, "resource.list", Shapes.tool({resources: rows}))
        tryVerify(() => host.panel.fresh, 5000)
        host.panel.chooseKind("prompt_brief")
        save(host, "kind-with-none")
    }

    function test_grab_delete_confirmation() { // spec: APP-078, APP-082
        const core = makeCore({id: "ws1", path: "D:/art/harbor"})
        const host = selected(core, rows)
        host.panel.askDelete()
        tryVerify(() => host.panel.deleteDialog.opened, 5000)
        // Cancel holds the keyboard. Offscreen, the window hands it the focus after onOpened with
        // Qt.ActiveWindowFocusReason, which shows no ring, so the keyboard goes to "Move to the trash"
        // and back, as Tab and Shift+Tab do on screen.
        tryVerify(() => host.panel.cancelDeleteButton.activeFocus, 5000, "Cancel holds the keyboard")
        keyClick(Qt.Key_Tab)
        tryVerify(() => host.panel.confirmDeleteButton.activeFocus, 5000, "Tab moves on")
        keyClick(Qt.Key_Backtab, Qt.ShiftModifier)
        tryVerify(() => host.panel.cancelDeleteButton.visualFocus, 5000, "Cancel shows its focus ring")
        save(host, "delete")
    }

    function test_grab_opened_from_the_shell() { // spec: APP-078
        const core = makeCore({id: "ws1", path: "D:/art/harbor"})
        const shell = createTemporaryObject(shellComponent, tc, {core: core})
        shell.visible = true
        tryVerify(() => shell.layoutSettled, 5000)
        shell.showPanel("libraries")
        tryVerify(() => shell.docks.libraries.isOpen && shell.docks.libraries.content.shown, 5000)
        const panel = shell.docks.libraries.content
        panel.shim = shimComponent.createObject(shell)
        answer(core, "resource.list", Shapes.tool({resources: rows}))
        tryVerify(() => panel.fresh, 5000)
        panel.select(panel.kindRows[0])
        answer(core, "resource.get", getAnswer(panel.kindRows[0], tealData))
        tryVerify(() => panel.detail !== null, 5000)
        // The Default layout leaves Libraries closed, so it opens in a window of its own: that window.
        const own = panel.Window.window
        verify(own, "the panel's window")
        save(own, "opened", own !== shell)
    }
}
