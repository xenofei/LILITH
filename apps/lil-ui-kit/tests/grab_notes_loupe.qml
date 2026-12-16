// grab_notes_loupe: region notes in Review's Loupe (APP-165, P4c-R9; Appendix J "Notes in Review and
// the Inspector") offscreen, saved as <grab dir>/notes-loupe.png and notes-loupe-editor.png
// (LIL_GRAB_DIR, else CMake's build/<preset>/grabs) for the reviewer, on FakeCore's scripted answers:
// the panel alone at the shell's 1280 x 800, the Loupe on take 2 of an open round at fit with four
// note pins (an open point of yours, selected; an agent's rectangle; a resolved point; a two-digit
// number), then the same with a new point placed and its editor open with text typed. The pictures
// are PNGs drawn here. Each grab must have its window's size and not be one flat colour.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "GrabNotesLoupe"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    readonly property string assetRef: ws + "harbor/chr_crane"
    readonly property string run: "r_20261201_0900"

    property var answered: ({})
    property string bigPng
    property string smallPng

    Component {
        id: fakeComponent
        FakeCore {
            project: "harbor"
            workspace: ({id: "0123456789abcdef", path: "D:/art/harbor"})
        }
    }

    Component {
        id: selectionComponent
        Selection {}
    }

    Component {
        id: hostComponent
        Window {
            id: host
            required property var core
            readonly property alias panel: panel
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            ReviewPanel {
                id: panel
                anchors.fill: parent
                core: host.core
                title: "Review"
                shown: true
            }
        }
    }

    // The picture drawn for the renders: sky, sea, a sun and a crane's wing.
    Window {
        id: maker
        visible: true
        width: 120
        height: 80
        Rectangle {
            id: canvas
            width: 120
            height: 80
            gradient: Gradient {
                GradientStop { position: 0; color: "#7aa2f7" }
                GradientStop { position: 0.6; color: "#c0caf5" }
                GradientStop { position: 0.61; color: "#2ac3de" }
                GradientStop { position: 1; color: "#1a1b26" }
            }
            Rectangle { x: 80; y: 12; width: 18; height: 18; radius: 9; color: "#e0af68" }
            Rectangle { x: 30; y: 30; width: 40; height: 14; rotation: -20; color: "#f7768e" }
        }
    }

    function makePng(name, w, h) {
        const file = TestFiles.newDir("grab-notes") + "/" + name + ".png"
        let saved = false
        canvas.grabToImage(r => { saved = r.saveToFile(file) }, Qt.size(w, h))
        tryVerify(() => saved, 10000, "made " + name)
        return file
    }

    function initTestCase() {
        bigPng = makePng("render", 1024, 683)
        smallPng = makePng("small", 192, 128)
    }

    function init() {
        answered = {}
    }

    function cleanup() {
        Thumbs.core = null
    }

    function detail() {
        const f = (name, extra) => Shapes.runFile(run, name, extra)
        const take = {run_id: run, file: "wing_2.png"}
        const note = (n, extra) => Object.assign({id: "n_" + ("0000000" + n.toString(16)).slice(-8), target: take,
                                                  text: "note", state: "open", by: {kind: "owner"},
                                                  utc: "2026-12-01T10:00:00Z"}, extra)
        const runs = [
            Shapes.candidateRun("r_20261101_0900", "selected", "2026-11-01T09:00:00Z",
                                [Shapes.runFile("r_20261101_0900", "crane_a.png")],
                                {selected: ["crane_a.png"], signed_off: {by: "user", date: "2026-11-01", version: "1.0.0"}}),
            Shapes.candidateRun(run, "open", "2026-12-01T09:00:00Z", [
                f("wing_1.png", {take: 1, primary: true, rating: 2}),
                f("wing_2.png", {take: 2, primary: true, flag: "pick", rating: 4}),
                f("wing_3.png", {take: 3, primary: true, flag: "reject"})
            ])
        ]
        return Shapes.tool(Object.assign(Shapes.assetGetResult("harbor", "chr_crane"), {
            candidate_runs: runs, version: "1.0.0", approved_version: "1.0.0",
            notes: [note(1, {text: "Darken the sky here", region: {kind: "point", x: 0.72, y: 0.18}}),
                    note(2, {text: "The wing's edge is cut", by: {kind: "claude_code"},
                             region: {kind: "rect", x: 0.22, y: 0.32, w: 0.36, h: 0.26}}),
                    note(3, {text: "Fixed", state: "resolved", region: {kind: "point", x: 0.12, y: 0.82}}),
                    note(12, {text: "More foam", region: {kind: "point", x: 0.55, y: 0.8}})]
        }))
    }

    function answerOpen(core) {
        for (const c of core.calls) {
            if (answered[c.id] || !(c.id in core._open))
                continue
            if (c.name === "asset.get") {
                answered[c.id] = true
                core.respond(c.id, detail())
            } else if (c.name === "app/thumbs.request") {
                const px = c.args.large_px || Math.min(2048, Math.round(c.args.tier * (c.args.scale || 1)))
                // As the core answers: `image@2`, and above 512 px the original's size (the render's).
                const thumbs = (c.args.items || []).map(i => Object.assign(
                    {path: i.path, sha256: "a".repeat(64), media_kind: "image", renderer: "image@2", state: "ready",
                     px: px, file: c.args.large_px ? bigPng : smallPng},
                    px > 512 ? {original: {w: 1024, h: 683}} : {}))
                answered[c.id] = true
                core.respond(c.id, {status: "ok", thumbs: thumbs})
            }
        }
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

    function save(host, core, name) {
        for (let i = 0; i < 10; ++i) {
            answerOpen(core)
            wait(60)
        }
        compare(host.width, 1280)
        const img = grabImage(host.contentItem)
        const dpr = host.devicePixelRatio
        compare(img.width, Math.round(host.width * dpr))
        compare(img.height, Math.round(host.height * dpr))
        verify(distinctColours(img) >= 3, "not one flat colour")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/" + name + ".png")
        verify(TestFiles.list(dir).indexOf(name + ".png") >= 0)
    }

    function test_grab_notes_loupe() { // spec: APP-165, P4c-R9
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        host.panel.selection = selectionComponent.createObject(host)
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the window is active")
        const panel = host.panel
        panel.showView({ref: assetRef, view: "grid"}, true)
        tryVerify(() => {
            answerOpen(core)
            return panel.detail.loaded && panel.grid.rounds.length === 1
        }, 5000, "the asset is in")
        tryVerify(() => panel.grid.activeFocus, 2000)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_E)
        tryVerify(() => {
            answerOpen(core)
            return !!panel.loupe && panel.loupe.zoomView.pictureState === "ready"
        }, 5000, "the Loupe's picture shows")
        panel.selectedNoteId = "n_00000001"
        save(host, core, "notes-loupe")
        // A new point placed, its editor open.
        const zoom = panel.loupe.zoomView
        zoom.forceActiveFocus()
        keyClick(Qt.Key_A)
        tryVerify(() => !!panel.noteEditor, 2000)
        const editor = panel.noteEditor
        wait(50)
        mouseClick(editor, 0.4 * editor.width, 0.62 * editor.height)
        tryVerify(() => editor.phase === "editing" && editor.field.activeFocus, 2000)
        for (const ch of "Add a gull here")
            keyClick(ch)
        save(host, core, "notes-loupe-editor")
    }
}
