// grab_review: Review's "Finish this one" in each of its states, offscreen, on FakeCore: four panels
// in one picture (it can be pressed; it is being finished; a file is missing, with its tip; a finish
// that was refused), as <grab dir>/review-finish-<variant>.png (LIL_GRAB_DIR, else CMake's
// build/<preset>/grabs) for the reviewer. The variants: `usual`; `longer`, every text 30 % longer;
// `narrow`, much narrower panels with the longer texts. The takes have no thumbnails: the views
// themselves are grab_review_grid's and its neighbours'.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "GrabReview"
    when: windowShown
    width: 200
    height: 100

    readonly property string assetRef: "lil://0123456789abcdef/harbor/chr_crane"
    readonly property string run: "r_20261201_0900"

    Component {
        id: fakeComponent
        FakeCore {
            project: "harbor"
            workspace: ({id: "0123456789abcdef", path: "D:/art/harbor"})
        }
    }

    Component {
        id: panelComponent
        ReviewPanel {
            title: "Review"
            shown: true
        }
    }

    Component {
        id: sheetComponent
        Window {
            readonly property alias grid: grid
            visible: true
            color: Theme.bg
            Grid {
                id: grid
                columns: 2
                spacing: 8
            }
        }
    }

    function detail() {
        const files = [1, 2, 3].map(t => Shapes.runFile(run, "fold_" + t + ".png", {take: t, primary: true, rating: t}))
        return Shapes.tool(Object.assign(Shapes.assetGetResult("harbor", "chr_crane"), {candidate_runs: [
            Shapes.candidateRun(run, "open", "2026-12-01T09:00:00Z", files,
                                {recipe: Shapes.pictureRecipe("draft"), qa: {"fold_1.png": {size: "pass"}}})]}))
    }

    // Answers what is open, with a model whose finish is `finish`.
    function answerOpen(core, finish) {
        for (const c of core.calls.filter(c => c.id in core._open)) {
            if (c.name === "asset.get")
                core.respond(c.id, detail())
            else if (c.name === "image.profiles")
                core.respond(c.id, Shapes.imageProfiles([Shapes.imageProfile({finish: finish})]))
        }
    }

    // About a third more letters in every word, still readable (as grab_generate).
    function lengthen(text) {
        return text.replace(/([A-Za-z])([A-Za-z])([A-Za-z])/g, "$1$2$2$3")
    }

    function lengthenAll(item) {
        for (const child of item.children)
            lengthenAll(child)
        if ("text" in item && "elide" in item && "textFormat" in item && item.text !== "")
            item.text = lengthen(item.text)
    }

    function test_the_states_data() {
        return [{tag: "usual", panelWidth: 640, panelHeight: 440, longer: false},
                {tag: "longer", panelWidth: 640, panelHeight: 440, longer: true},
                {tag: "narrow", panelWidth: 300, panelHeight: 640, longer: true}]
    }

    function test_the_states(row) { // spec: APP-112, IMG-142, APP-156
        const missing = Shapes.filesMissing([Shapes.missingFile("example_finish_v3.safetensors", 4182230672, "diffusion_models"),
                                             Shapes.missingFile("example_upscaler_2x.safetensors", 31053198, "upscale_models")])
        const ready = {state: "installed", missing: []}
        const press = (core, panel) => {
            panel.finishButton.button.click()
            return core.calls.find(c => c.name === "image.finish")
        }
        const states = [
            {finish: ready},
            {finish: ready, act: (core, panel) => core.respond(press(core, panel).id, Shapes.imageFinishing("job_1", "chr_crane"))},
            {finish: missing},
            {finish: ready, then: missing,
             act: (core, panel) => core.respond(press(core, panel).id, Shapes.refusal("model.missing", missing.why))}
        ]
        const sheet = createTemporaryObject(sheetComponent, tc, {width: 2 * row.panelWidth + 8, height: 2 * row.panelHeight + 8})
        sheet.requestActivate()
        tryVerify(() => sheet.active, 5000, "the window is active")
        const panels = []
        for (const s of states) {
            const core = createTemporaryObject(fakeComponent, tc)
            const panel = createTemporaryObject(panelComponent, sheet.grid, {core: core, width: row.panelWidth, height: row.panelHeight})
            verify(panel, "the panel")
            panels.push(panel)
            panel.showView({ref: assetRef, view: "grid"}, true)
            tryVerify(() => {
                answerOpen(core, s.finish)
                return panel.finishButton.visible && panel.finishButton.profilesRead.loaded
            }, 5000, "the draft is shown")
            if (s.act)
                s.act(core, panel)
            if (s.then) {
                tryVerify(() => {
                    answerOpen(core, s.then)
                    return panel.finishButton.why !== ""
                }, 5000, "the models are read again")
            }
            wait(100)
            if (row.longer)
                lengthenAll(panel)
        }
        panels[2].finishButton.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panels[2].finishButton.tip.visible, 3000, "the tip shows")
        wait(300)
        const img = grabImage(sheet.contentItem)
        verify(img.width >= sheet.width && img.height >= sheet.height, "the whole window")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "" && TestFiles.mkpath(dir), "a grab folder")
        img.save(dir + "/review-finish-" + row.tag + ".png")
        verify(TestFiles.list(dir).indexOf("review-finish-" + row.tag + ".png") >= 0)
    }
}
