// grab_home_planned: Home's assets by status with the planned bucket, each bucket a link, in the
// shell's Default layout offscreen, saved as <grab dir>/home-planned.png and
// home-planned-focus.png (a link with the keyboard focus) for the reviewer (LIL_GRAB_DIR, else
// CMake's build/<preset>/grabs), on FakeCore's answers in the core's shapes. Each grab must have
// the window's size.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "GrabHomePlanned"
    when: windowShown
    width: 200
    height: 100

    Component {
        id: fakeComponent
        FakeCore { project: "sketchbook" }
    }

    Component {
        id: shellComponent
        ShellWindow {
            shim: QtObject {
                function activate(window, takeFocus) {}
            }
        }
    }

    readonly property var ws: ({id: "ws1", path: "D:/art/harbor"})
    readonly property var scene: ({
        projects: [{project: "sketchbook", name: "Sketchbook", status: "active", assets: 1234},
                   {project: "lantern", name: "Lantern", status: "paused", assets: 3}],
        status: Shapes.projectStatus("sketchbook", {planned: 12, in_progress: 3, candidate: 4, in_review: 2,
                                                    stale: 1, blocked: 1, approved: 1211}),
        assets: [Shapes.asset("sketchbook", "chr_paper_crane", "candidate", "2026-10-30T13:00:05Z"),
                 Shapes.asset("sketchbook", "bg_harbor_dusk", "in_review", "2026-10-30T11:40:00Z"),
                 Shapes.asset("sketchbook", "prop_kite", "planned", "2026-10-30T10:15:00Z")],
        jobs: [Shapes.job("j_00000000000000d1", "running", {project: "sketchbook"})],
        pending: []
    })

    function init() {
        wait(100)
    }

    function answerAll(core, answered) {
        for (const c of core.calls) {
            if (answered[c.id])
                continue
            let outcome = null
            if (c.name === "projects.list")
                outcome = Shapes.tool({projects: scene.projects})
            else if (c.name === "project.status")
                outcome = scene.status
            else if (c.name === "assets.query")
                outcome = Shapes.assetsPage(scene.assets)
            else if (c.name === "jobs.list")
                outcome = core.jobsListAnswer(c.args, scene.jobs, [Shapes.lane(), Shapes.lane({lane: "cpu"})])
            else if (c.name === "app/confirmations.list")
                outcome = Shapes.confirmations(scene.pending)
            if (outcome) {
                answered[c.id] = true
                core.respond(c.id, outcome)
            }
        }
    }

    // The shell with Home's reads answered, then `before(shell, panel)`, then the grab.
    function grab(name, before) {
        const core = createTemporaryObject(fakeComponent, tc, {workspace: ws})
        const shell = createTemporaryObject(shellComponent, tc, {core: core, stateDir: TestFiles.newDir("grab-home-planned")})
        shell.visible = true
        tryVerify(() => shell.docks.home.content && shell.docks.home.content.width > 0, 5000)
        const panel = shell.docks.home.content
        compare(panel.shell, shell, "the shell gives Home itself, for the links")
        const answered = {}
        tryVerify(() => {
            answerAll(core, answered)
            return panel._open === 0 && !panel.anyDue()
        }, 5000, "the reads are in")
        compare(panel.statusCounts.links.itemAt(0).text, "Planned 12")
        if (before)
            before(shell, panel)
        wait(300)
        const img = grabImage(shell.contentItem)
        compare(img.width, Math.round(shell.width * shell.devicePixelRatio))
        const out = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(out !== "", "a grab folder")
        verify(TestFiles.mkpath(out))
        img.save(out + "/" + name)
        verify(TestFiles.list(out).indexOf(name) >= 0, "saved in " + out)
        shell.destroy()
    }

    function test_grab_home_planned() { // spec: APP-111
        grab("home-planned.png")
    }

    function test_grab_home_planned_focus() { // spec: APP-111, APP-156
        grab("home-planned-focus.png", (shell, panel) => {
            shell.requestActivate()
            tryVerify(() => shell.active, 3000)
            const link = panel.statusCounts.links.itemAt(0)
            link.forceActiveFocus(Qt.TabFocusReason)
            tryVerify(() => link.visualFocus, 2000, "the link shows the keyboard focus")
        })
    }
}
