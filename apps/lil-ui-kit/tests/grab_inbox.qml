// grab_inbox: the Asset browser's Inbox (CORE-179, APP-010; Appendix J "Asset browser" and "Shared
// dialogs") offscreen, saved as <grab dir>/inbox-<state>.png (LIL_GRAB_DIR, else CMake's
// build/<preset>/grabs) for the reviewer, on FakeCore's scripted answers: the panel alone at the
// shell's 1280 x 800 on the Inbox, its bar (the watch line on a made-up neutral folder, New / Kept /
// Dismissed, "Keep…" and "Dismiss"), new items with one refused ("not copied"), and "Save to
// project" open on the current item. Every thumbnail is one fixture PNG. Each grab must have its
// window's size and not be one flat colour.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "GrabInbox"
    when: windowShown
    width: 200
    height: 100

    // One of the spec tests' fixtures, as grab_browser's thumbnails.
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

            BrowserPanel {
                id: panel
                anchors.fill: parent
                core: host.core
                title: "Asset browser"
                shown: true
            }
        }
    }

    function cleanup() {
        Thumbs.core = null
    }

    function iid(n) {
        return "in_" + n.toString(16).padStart(16, "0")
    }

    // ComfyUI's own names, and one refused (too large, so never copied).
    function entries() {
        const list = []
        for (let i = 1; i <= 14; ++i)
            list.push(Shapes.inboxEntry(iid(i), "ComfyUI_" + String(i).padStart(5, "0") + "_.png"))
        list.splice(2, 0, Shapes.inboxEntry(iid(99), "harbor_flythrough.mov",
                                            {sha256: null, refused: "too_large", media_kind: "video", size: 2147483648,
                                             metadata: undefined, metadata_state: "none"}))
        return list
    }

    function answerOpen(core, list) {
        for (const c of core.calls) {
            if (!(c.id in core._open))
                continue
            if (c.name === "projects.list") {
                core.respond(c.id, Shapes.projectsList([{project: "harbor", name: "Harbor", status: "active", assets: 12},
                                                        {project: "sketchbook", name: "Sketchbook", status: "active", assets: 3}]))
            } else if (c.name === "collections.list") {
                core.respond(c.id, Shapes.collectionsList([Shapes.quickCollection()]))
            } else if (c.name === "inbox.list") {
                core.respond(c.id, Shapes.inboxListPage(list.slice(0, c.args.limit || 100), null,
                                                        {state: "on", folder: "D:\\ComfyUI\\output"}))
            } else if (c.name === "assets.query") {
                core.respond(c.id, core.assetsQueryAnswer(c.args, [Shapes.assetSummary("sketchbook", "chr_crane"),
                                                                   Shapes.assetSummary("harbor", "brief_dock", {type: "prompt_brief"})]))
            } else if (c.name === "app/thumbs.request") {
                const views = {}
                for (const i of c.args.items || [])
                    views[i.path] = {state: "ready", sha256: i.sha256 || "b".repeat(64), file: pngFile}
                core.answerThumbs(views)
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

    function save(host, core, list, state) {
        for (let i = 0; i < 10; ++i) {
            answerOpen(core, list)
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
        img.save(dir + "/inbox-" + state + ".png")
        verify(TestFiles.list(dir).indexOf("inbox-" + state + ".png") >= 0)
    }

    function makeHost(list) {
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        host.panel.selection = selectionComponent.createObject(host)
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the window is active")
        host.panel.chooseSource("inbox")
        tryVerify(() => {
            answerOpen(core, list)
            return host.panel.assets.loaded && host.panel.grid.count === list.length && host.panel.watchLine
                   && host.panel.watchLine.text !== ""
        }, 5000, "the Inbox is in")
        return [host, core]
    }

    function test_grab_inbox() { // spec: CORE-179
        const list = entries()
        const [host, core] = makeHost(list)
        const g = host.panel.grid
        g.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => g.activeFocus, 2000)
        g.selectRow(2, "only")
        save(host, core, list, "refused")
    }

    function test_grab_save_to_project() { // spec: APP-010, CORE-179
        const list = entries()
        const [host, core] = makeHost(list)
        const g = host.panel.grid
        g.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => g.activeFocus, 2000)
        g.selectRow(0, "only")
        keyClick(Qt.Key_P)
        tryVerify(() => host.panel.keepDialog && host.panel.keepDialog.opened, 2000, "the dialog opens")
        tryVerify(() => {
            answerOpen(core, list)
            return host.panel.keepDialog.types.length > 0 && host.panel.keepDialog.chosenProject === "sketchbook"
        }, 3000, "its lists are read")
        save(host, core, list, "save-to-project")
    }
}
