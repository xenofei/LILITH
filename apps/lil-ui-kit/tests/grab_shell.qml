// grab_shell: the shell's Default layout, offscreen, saved as <grab dir>/shell-default.png
// (LIL_GRAB_DIR, else CMake's build/<preset>/grabs) for the reviewer. The grab must have the
// window's size and not be one flat colour. And every open dock's panel paints its own background.
import QtQuick
import QtTest
import Lilith.Shim
import Lilith.UiKit

TestCase {
    id: tc
    name: "GrabShell"
    when: windowShown
    width: 200
    height: 100

    FakeCore {
        id: fake
        project: "sketchbook"
        workspace: ({id: "ws1", path: "D:/art/harbor"})
    }

    Component {
        id: shellComponent
        ShellWindow { core: fake }
    }

    // Distinct colours on a 32 x 32 sample grid.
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

    function test_grab_shell_default_layout() { // spec: APP-004, APP-012
        // The "—", disabled Pause and "Looking for finished jobs…": what a person sees until the first answers.
        const shell = createTemporaryObject(shellComponent, tc)
        shell.visible = true
        tryVerify(() => shell.docks.home.content && shell.docks.home.content.width > 0, 5000)
        wait(300)
        compare(Qt.application.font.family, Theme.fontFamily, "the grab shows the theme's face")
        compare(shell.width, 1280, "the shell keeps its 1280 x 800 on the 1280 x 800 screen")
        const img = grabImage(shell.contentItem)
        const dpr = shell.devicePixelRatio
        compare(img.width, Math.round(shell.width * dpr), "the grab has the window's width")
        compare(img.height, Math.round(shell.height * dpr), "the grab has the window's height")
        const colours = distinctColours(img)
        verify(colours >= 4, "the grab has " + colours + " distinct colours")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/shell-default.png")
        verify(TestFiles.list(dir).indexOf("shell-default.png") >= 0, "saved in " + dir)
    }

    // Where a panel is read, when not at its content's centre in Theme.surface: a panel that paints
    // something else there on purpose. `corner`: 4 px in from the content's bottom-left corner.
    // Hardware's own background is Theme.bg, with its cards on it (HardwarePanel.qml).
    readonly property var backgroundProbes: ({hardware: {corner: true, colour: Theme.bg}})

    // A shell's docks outlive it by a moment, and the next shell's docks take the same names.
    function init() {
        tryVerify(() => {
            const kddw = JSON.parse(DockLayout.serialize())
            return DockLayout.mainWindows().length === 0
                   && !(Array.isArray(kddw.allDockWidgets) && kddw.allDockWidgets.length > 0)
        }, 5000, "the earlier shell's docks are gone")
    }

    function test_every_open_dock_paints_its_background() { // spec: APP-001, APP-012
        // KDDockWidgets' own dock under a panel is a plain white Rectangle: a panel that paints no
        // background of its own shows white. Each open dock in turn in front of its tabs, its pixel is
        // the theme's.
        const shell = createTemporaryObject(shellComponent, tc)
        shell.visible = true
        tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
        const open = shell.openPanels()
        verify(open.length >= 4, open.length + " open docks")
        const dpr = shell.devicePixelRatio
        const wrong = []
        for (const dock of open) {
            const id = dock.uniqueName
            verify(!dock.isFloating, id + " is docked in the Default layout")
            dock.setAsCurrentTab()
            tryVerify(() => dock.content && dock.content.visible && dock.content.width > 0, 5000, id + " is in front")
            wait(100)
            const c = dock.content
            const probe = backgroundProbes[id] || {}
            const at = probe.corner ? c.mapToItem(shell.contentItem, 4, c.height - 4)
                                    : c.mapToItem(shell.contentItem, c.width / 2, c.height / 2)
            const img = grabImage(shell.contentItem)
            const pixel = img.pixel(Math.floor(at.x * dpr), Math.floor(at.y * dpr))
            const want = probe.colour || Theme.surface
            if (!Qt.colorEqual(pixel, want))
                wrong.push(id + " is " + pixel + " at " + Math.round(at.x) + "," + Math.round(at.y) + ", not " + want)
        }
        compare(wrong.join("; "), "", "every open dock paints its own background")
    }
}
