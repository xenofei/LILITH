// The real Backups panel against a real test-channel core (Appendix L "The recovery sheet"), never
// FakeCore: the check that the panel's `backup/sheet_shown` reaches the core and makes the add stand.
// crates/lil-qt/tests/qml_real_core.rs runs it as it runs tst_real_core.qml (this runner as
// lil-image.exe beside a test channel's lil-core.exe, LIL_QML_REAL_CORE set), on a channel whose core
// sees one fake volume, BLUE, a folder of the test's (LIL_TEST_FAKE_VOLUMES), and runs the stand-in
// restic (LIL_TEST_RESTIC_EXE); LIL_QML_LIL is the channel's `lil`.
//
// The panel adds BLUE, and the confirmation is approved with `app/confirmation.answer` as the
// Confirmations panel's answer bar sends it. The panel is hidden meanwhile, so its sheet isn't drawn
// and nothing is acknowledged: the core doesn't list the drive. Once the panel is shown, the sheet's
// first frame sends `backup/sheet_shown`, and the core lists the drive, to `backup.destinations` and
// to `lil backup status`, well within the 2 minutes it waits for the acknowledgement; and
// `backup/add_state`, `waiting` before, says `stood` (once the add's entry is gone). The sheet never
// goes to a printer or a file: the panel's SheetOut is a recording stand-in.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit

TestCase {
    id: tc
    name: "RealCoreBackups"
    when: windowShown
    width: 200
    height: 100

    readonly property string lil: TestFiles.env("LIL_QML_LIL")
    readonly property string guid: "{aaaaaaaa-0000-0000-0000-000000000001}"

    // What the panel reaches the shell through, recorded.
    Component {
        id: shellComponent
        QtObject {
            property var opened: []
            function openPanelOn(id, method, arg, focus) {
                opened = opened.concat([{id: id, method: method, arg: arg, focus: focus}])
            }
        }
    }

    Component {
        id: hostComponent
        Window {
            id: host
            property var shell: null
            // Never the real SheetOut: nothing is printed or saved.
            property var sheetOut: null
            readonly property alias panel: backups
            width: 1280
            height: 800
            visible: true
            BackupsPanel {
                id: backups
                anchors.fill: parent
                core: Core
                title: "Backups"
                shell: host.shell
                openExternally: url => false
                sheetOut: host.sheetOut
            }
        }
    }

    // What prints and saves the sheet, recorded (as tst_backups' stand-in). A plain object, since a
    // QML object can't declare a method named `print`.
    function makeSheetOut() {
        const out = {printed: [], written: []}
        out.print = (text, window) => {
            out.printed.push(text)
            return true
        }
        out.writeTo = (url, text) => {
            out.written.push(String(url))
            return true
        }
        return out
    }

    function initTestCase() {
        verify(TestFiles.env("LIL_QML_REAL_CORE") !== "", "run by qml_real_core.rs, which sets LIL_QML_REAL_CORE")
        verify(lil !== "", "the launcher's lil")
        tryVerify(() => Core.connection === "ready" && !!Core.workspace, 30000,
                  "the app is connected on a workspace: " + Core.connection)
    }

    // A tool call through CoreCall, as the panels make them; its answer, or the test fails.
    function coreCall(name, args, app) {
        let out = null
        const h = {owner: tc, ok: r => { out = {ok: true, r: r} }, error: e => { out = {ok: false, e: e} },
                   pending: p => { out = {ok: false, e: {pending: p}} }}
        if (app)
            CoreCall.appCall(Core, name, args, h)
        else
            CoreCall.call(Core, name, args, h)
        tryVerify(() => out !== null, 30000, name + " answers")
        verify(out.ok, name + " was refused: " + JSON.stringify(out.e))
        return out.r
    }

    // `backup/add_state` for `id`, through CoreCall as the panel reads it: its state.
    function addState(id) {
        let out = null
        CoreCall.addState(Core, id, {owner: tc, ok: r => { out = {ok: true, r: r} }, error: e => { out = {ok: false, e: e} }})
        tryVerify(() => out !== null, 30000, "backup/add_state answers")
        verify(out.ok, "backup/add_state was refused: " + JSON.stringify(out.e))
        return out.r.state
    }

    // The destinations `backup.destinations` lists, as the core answers it now.
    function listed() {
        const r = coreCall("backup.destinations", {})
        return r.structured.destinations
    }

    function test_the_panels_sheet_makes_the_add_stand() { // spec: OPS-050
        const shell = shellComponent.createObject(tc)
        const out = makeSheetOut()
        const host = hostComponent.createObject(tc, {shell: shell, sheetOut: out})
        verify(host, "the panel's window")
        const panel = host.panel
        tryVerify(() => panel.statusText.text !== "", 30000, "the status is read")

        // The add view lists BLUE, the core's only volume.
        panel.addButton.click()
        compare(panel.view, "add")
        const drive = panel.addDrive
        tryCompare(drive.candidateRepeater, "count", 1, 30000)
        drive.candidateRepeater.itemAt(0).pickButton.click()
        drive.nameField.text = "Blue drive"
        verify(drive.addButton.enabled, "the add can be sent")
        drive.addButton.click()
        tryVerify(() => shell.opened.some(o => o.id === "confirmations"), 30000, "the confirmation is shown")
        const asked = shell.opened.find(o => o.id === "confirmations")
        compare(asked.method, "showConfirmation")

        // Hidden, the panel draws no sheet: approved, the add answers, but nothing is acknowledged.
        panel.visible = false
        const answered = coreCall("app/confirmation.answer", {confirmation_id: asked.arg, answer: "approve"}, true)
        verify(answered, "approved")
        tryCompare(panel, "view", "sheet", 60000)
        verify(panel.sheetLoader.item, "the sheet is made")
        const id = panel.sheetDestination
        verify(id !== "", "the add's destination")
        compare(panel.sheetLabel, "Blue drive")
        wait(1000)
        verify(!listed().some(d => d.id === id), "not drawn, not acknowledged: the core doesn't list it yet")
        compare(addState(id), "waiting", "the core still waits for the sheet")
        verify(panel.sheetPending, "the sheet holds the quit")

        // Shown: its first frame acknowledges it, and the core lists the drive.
        panel.visible = true
        let row = null
        tryVerify(() => (row = listed().find(d => d.id === id) || null) !== null, 30000,
                  "the core lists the drive once the sheet is drawn")
        verify(row.checking !== true, "standing, not being checked: " + JSON.stringify(row))
        compare(row.label, "Blue drive")
        verify(!panel.sheetLoader.item.lost, "the sheet stays")
        verify(!panel._ackUnsure, "the acknowledgement was answered")
        // `waiting` till the add's entry is gone, after its mark is cleared: read again till then.
        let state = addState(id)
        const until = Date.now() + 30000
        while (state !== "stood" && Date.now() < until) {
            wait(100)
            state = addState(id)
        }
        compare(state, "stood", "the core says the add stood")
        const status = TestFiles.run(lil, ["backup", "status"])
        compare(status.code, 0, "lil backup status: " + status.out)
        verify(status.out.indexOf("Blue drive") >= 0, "lil backup status lists it: " + status.out)

        // Stored and closed: nothing holds the quit, and the sheet went nowhere else.
        panel.sheetLoader.item.storedBox.click()
        verify(!panel.sheetPending, "nothing holds the quit")
        panel.sheetLoader.item.closeButton.click()
        tryVerify(() => panel.sheetLoader.item === null, 5000)
        compare(out.printed.length, 0)
        compare(out.written.length, 0)
        host.destroy()
        shell.destroy()
    }
}
