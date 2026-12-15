// grab_browser_facets: the Asset browser's left column (APP-157; Appendix J "Asset browser")
// offscreen, saved as <grab dir>/browser-<state>.png (LIL_GRAB_DIR, else CMake's
// build/<preset>/grabs) for the reviewer, on FakeCore's scripted answers: the panel at the shell's
// 1280 x 800 with its sources (two projects, the quick collection, a collection, a saved search,
// the Inbox and its count), the facets with the core's counts, two filter chips over the grid and
// a "Recently deleted" line ("facets"); and the collection dialog refusing a name in use
// ("collection-dialog"). Every thumbnail is one fixture PNG. Each grab must have its window's
// size and not be one flat colour.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "GrabBrowserFacets"
    when: windowShown
    width: 200
    height: 100

    // One of the spec tests' fixtures, as grab_browser's thumbnails.
    readonly property url pngUrl: Qt.resolvedUrl("../../../crates/lil-spec-tests/fixtures/sample-workspace/projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png")
    readonly property string pngFile: decodeURIComponent(pngUrl.toString().replace(/^file:\/\/\//, ""))
    readonly property string moodboard: "11111111-2222-4333-8444-555555555555"

    Component {
        id: fakeComponent
        FakeCore {
            project: "harbor"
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

    function s(id, over) {
        return Shapes.assetSummary("harbor", id, over)
    }

    function assets() {
        const list = []
        for (let i = 0; i < 18; ++i)
            list.push(s("bg_harbor_" + String(i + 1).padStart(2, "0"),
                        {status: "approved", approved_version: "1.0." + i, tags: ["sea"], rating: 3 + i % 3}))
        return list
    }

    // The core's facets for the harbor's assets, as `assets.query {facets: true}` gives them.
    function facets() {
        return {status: [{value: "approved", count: 18}, {value: "candidate", count: 9}, {value: "draft", count: 4},
                         {value: "in_review", count: 2}],
                type: [{value: "image", count: 30}, {value: "audio", count: 3}],
                tags: [{value: "sea", count: 18}, {value: "dusk", count: 7}, {value: "pier", count: 5},
                       {value: "boats", count: 3}],
                rating: [{value: 0, count: 6}, {value: 3, count: 6}, {value: 4, count: 6}, {value: 5, count: 6}],
                label: [{value: "green", count: 4}, {value: "red", count: 2}, {value: null, count: 27}],
                flag: [{value: "pick", count: 5}, {value: "reject", count: 1}, {value: null, count: 27}],
                notes: [{value: "open", count: 3}]}
    }

    // Answers what is open: the lists, the pages over `all` (the facets above), and every
    // thumbnail ready with the fixture.
    function answerOpen(core, all) {
        for (const c of core.calls.slice()) {
            if (!(c.id in core._open))
                continue
            if (c.name === "projects.list") {
                core.respond(c.id, Shapes.projectsList([{project: "harbor", name: "Harbor", status: "active", assets: 33},
                                                        {project: "sketchbook", name: "Sketchbook", status: "active", assets: 3}]))
            } else if (c.name === "collections.list") {
                core.respond(c.id, Shapes.collectionsList([Shapes.quickCollection(), Shapes.collection(moodboard, "Moodboard"),
                                                           Shapes.savedSearch("11111111-2222-4333-8444-666666666666",
                                                                              "Approved seascapes", {status: ["approved"], tags: ["sea"]})]))
            } else if (c.name === "inbox.list") {
                const entries = []
                for (let i = 0; i < 12; ++i)
                    entries.push(Shapes.inboxEntry("imp_" + i, "render_" + i + ".png"))
                core.respond(c.id, Shapes.inboxPage(entries))
            } else if (c.name === "assets.query") {
                const out = core.assetsQueryAnswer(c.args, all)
                if (c.args.facets)
                    out.structured.facets = facets()
                core.respond(c.id, out)
            } else if (c.name === "app/thumbs.request") {
                const views = {}
                for (const i of c.args.items || [])
                    views[i.path] = {state: "ready", sha256: i.sha256 || "a".repeat(64), file: pngFile}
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

    function save(host, core, all, state) {
        for (let i = 0; i < 10; ++i) {
            answerOpen(core, all)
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
        img.save(dir + "/browser-" + state + ".png")
        verify(TestFiles.list(dir).indexOf("browser-" + state + ".png") >= 0)
    }

    // The panel with its lists and first page in, the facets counted, two filters chosen and a
    // collection's earlier list in the trash.
    function makeHost(all) {
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        host.panel.selection = selectionComponent.createObject(host)
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the window is active")
        host.panel.setFilters({status: ["approved"], tags: ["sea"]})
        tryVerify(() => {
            answerOpen(core, all)
            return host.panel.assets.loaded && host.panel.grid.count === all.length && host.panel.facets.rows.length > 10
                   && host.panel.sources.inboxCount === 12
        }, 5000, "the lists and the page are in")
        core.emit("workspace", "event", Shapes.collectionEvent(moodboard, {id: moodboard, name: "Moodboard", kind: "collection",
                                                                           refs: ["harbor/bg_harbor_01"]}, "tr_1"))
        tryVerify(() => host.panel.sources.recentLine.visible, 2000, "the Recently deleted line")
        compare(host.panel.chips.chips.length, 2, "two chips")
        return [host, core]
    }

    function test_grab_facets() { // spec: APP-157
        const all = assets()
        const [host, core] = makeHost(all)
        save(host, core, all, "facets")
    }

    function test_grab_collection_dialog() { // spec: APP-157, CORE-155
        const all = assets()
        const [host, core] = makeHost(all)
        const dialog = host.panel.sources.dialog
        host.panel.sources.newCollection()
        tryVerify(() => dialog.opened, 2000, "the dialog opens")
        dialog.nameField.text = "Moodboard"
        dialog.submit()
        const save1 = core.calls.filter(c => c.name === "collection.save" && (c.id in core._open))
        compare(save1.length, 1)
        core.respond(save1[0].id, Shapes.nameTaken("Moodboard"))
        tryVerify(() => dialog.errorText.visible, 2000, "the refusal is said")
        save(host, core, all, "collection-dialog")
    }
}
