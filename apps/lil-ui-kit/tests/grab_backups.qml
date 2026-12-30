// grab_backups: the Backups panel offscreen, saved as <grab dir>/backups-<state>.png (LIL_GRAB_DIR,
// else CMake's build/<preset>/grabs) for the reviewer, on FakeCore's scripted answers, one per main
// state: no backup drive, drives with their lines and warnings (a partial backup's files shown), a
// running backup, adding a drive, the recovery sheet, and a restore's result. Each grab must have
// the window's size and not be one flat colour. Labels and roots are generic.
import QtQuick
import QtTest
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "GrabBackups"
    when: windowShown
    width: 200
    height: 100

    Component {
        id: fakeComponent
        FakeCore { project: "sketchbook" }
    }

    Component {
        id: fakeShellComponent
        QtObject {
            function openPanelOn(id, method, arg, focus) {}
        }
    }

    Component {
        id: panelComponent
        Window {
            id: host
            required property var core
            required property var shell
            readonly property alias panel: backups
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            BackupsPanel {
                id: backups
                anchors.fill: parent
                core: host.core
                title: "Backups"
                shell: host.shell
                openExternally: url => true
            }
        }
    }

    property var answered: ({})

    function init() {
        answered = {}
        wait(100)
    }

    readonly property string blue: "dst_0000000a"
    readonly property real hour: 3600 * 1000

    function isoAgo(ms) {
        return new Date(Date.now() - ms).toISOString().replace(/\.\d+Z$/, "Z")
    }

    function answer(core, name, outcome) {
        let call = null
        tryVerify(() => (call = core.calls.find(c => c.name === name && !answered[c.id]) || null) !== null, 5000)
        answered[call.id] = true
        verify(core.respond(call.id, outcome))
        return call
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

    function save(win, state) {
        wait(300)
        compare(win.width, 1280)
        const img = grabImage(win.contentItem)
        const dpr = win.devicePixelRatio
        compare(img.width, Math.round(win.width * dpr))
        compare(img.height, Math.round(win.height * dpr))
        verify(distinctColours(img) >= 3, "not one flat colour")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/backups-" + state + ".png")
        verify(TestFiles.list(dir).indexOf("backups-" + state + ".png") >= 0)
    }

    function makeHost(core) {
        return createTemporaryObject(panelComponent, tc, {core: core, shell: fakeShellComponent.createObject(tc)})
    }

    function backedUp(id, label, over) {
        const at = isoAgo(2 * hour)
        return Shapes.backupDestination(id, label, Object.assign({last_ok: at, last_seen: at, size_bytes: 1610612736,
                                                                  last_run: Shapes.backupLastRun(at, "ok")}, over || {}))
    }

    function loaded(core, state, line, destinations, running) {
        const host = makeHost(core)
        answer(core, "backup.status", Shapes.backupStatus(state, line, destinations, running))
        tryVerify(() => host.panel.statusText.text === line, 5000)
        return host
    }

    function test_grab_no_drive() { // spec: OPS-084, APP-133
        const core = fakeComponent.createObject(tc)
        const host = loaded(core, "none", "No backups yet: your work exists only on this disk", [])
        save(host, "none")
    }

    function test_grab_drives() { // spec: OPS-084, OPS-085
        const core = fakeComponent.createObject(tc)
        const host = loaded(core, "warning", "Backup drive not seen for 7 days", [
            backedUp(blue, "Blue drive"),
            Shapes.backupDestination("dst_0000000b", "Green drive", {seen: false, last_ok: isoAgo(9 * 24 * hour),
                                                                     last_seen: isoAgo(9 * 24 * hour), size_bytes: 734003200}),
            backedUp("dst_0000000c", "Grey drive", {last_run: Shapes.backupLastRun(isoAgo(hour), "partial", {
                code: "backup.partial", message: "Partial backup: 3 files could not be read", partial_count: 3,
                files_unread: ["<workspace>/projects/sketchbook/a.png", "<local>/usage-loose.jsonl"]})}),
        ])
        tryCompare(host.panel.cardRepeater, "count", 3)
        host.panel.cardRepeater.itemAt(2).filesButton.click()
        save(host, "drives")
    }

    function test_grab_running() { // spec: OPS-084
        const core = fakeComponent.createObject(tc)
        const host = loaded(core, "running", "Backing up… 42%", [backedUp(blue, "Blue drive")],
                            {destination: blue, phase: "backup", percent: 42})
        tryVerify(() => host.panel.runningLine.visible, 5000)
        save(host, "running")
    }

    function test_grab_add_drive() { // spec: OPS-084
        const core = fakeComponent.createObject(tc)
        const host = loaded(core, "none", "No backups yet: your work exists only on this disk", [])
        host.panel.addButton.click()
        answer(core, "backup.destinations", Shapes.backupDestinations([], [
            Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000001}", "X:\\", "Blue drive", 500 * 1073741824, null),
            Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000002}", "Y:\\", "", 1000000000000, "same_disk"),
            Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000003}", "Z:\\", "Cloud", 1099511627776, "synced", "OneDrive"),
            Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000004}", "W:\\", "Small", 1024, "no_room"),
        ]))
        tryCompare(host.panel.addDrive.candidateRepeater, "count", 4)
        host.panel.addDrive.candidateRepeater.itemAt(0).pickButton.click()
        host.panel.addDrive.nameField.text = "Blue drive"
        save(host, "add-drive")
    }

    function test_grab_recovery_sheet() { // spec: OPS-050
        const core = fakeComponent.createObject(tc)
        const host = loaded(core, "none", "No backups yet: your work exists only on this disk", [])
        host.panel.addButton.click()
        answer(core, "backup.destinations", Shapes.backupDestinations([], [
            Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000001}", "X:\\", "Blue drive", 500 * 1073741824, null)]))
        tryCompare(host.panel.addDrive.candidateRepeater, "count", 1)
        host.panel.addDrive.candidateRepeater.itemAt(0).pickButton.click()
        host.panel.addDrive.addButton.click()
        // A made-up sheet: not a real password.
        const password = "ABCD EFGH IJKL MNOP QRST UVWX YZ23 4567 ABCD EFGH IJKL MNOP QRST"
        answer(core, "backup.destination_add", Shapes.backupAdded(
            Shapes.backupRecord(blue, "Blue drive", "5f1e", "{aaaaaaaa-0000-0000-0000-000000000001}"),
            {password: password, text: "LILITH backup recovery sheet\nMade 19 December 2026\nPassword: " + password
                 + "\nThis password opens every backup LILITH made on this PC. Without it no backup can be restored, "
                 + "and nobody can recover it for you, LILITH included.\nKeep this sheet away from this PC: print it, "
                 + "or save it somewhere that is neither this PC nor the backup drive.\nTo use your backups on another "
                 + "PC, or after reinstalling: install LILITH, connect the backup drive, run lil backup reconnect and "
                 + "type this password.\nWithout LILITH: these are restic backups (restic.net, free)."
                 + " Type the password in capitals without spaces.\n"
                 + "README.txt in LILITH-Backups on the drive explains the rest."}))
        tryCompare(host.panel, "view", "sheet")
        save(host, "recovery-sheet")
    }

    function test_grab_restore_result() { // spec: OPS-087
        const core = fakeComponent.createObject(tc)
        const host = loaded(core, "ok", "Backed up 2 hours ago", [backedUp(blue, "Blue drive")])
        host.panel.restoreButton.click()
        answer(core, "backup.list", Shapes.backupList(blue, [
            Shapes.backupRow("aaaaaaaa11111111", isoAgo(2 * hour), "ws_0123456789abcdef")]))
        const r = host.panel.restoreView
        tryCompare(r.backupBox, "count", 1)
        r.whatBox.currentIndex = 1
        r.refField.text = "sketchbook"
        r.intoField.text = "X:\\restored"
        r.restoreButton.click()
        const job = Shapes.job("job_000000000002", "queued", {kind: "backup.restore", lane: "cpu"})
        answer(core, "backup.restore", Shapes.backupJobSubmitted(job))
        answer(core, "job.wait", Shapes.jobWaited(Object.assign({}, job, {status: "succeeded", result: {
            structured: Shapes.backupRestored("X:\\restored", {outcome: "partial", files: 42, bytes: 7340032, verified: 40,
                                                         mismatched: ["workspace/projects/sketchbook/assets/a1/v2.png"]}),
            artifacts: []}}), true))
        tryVerify(() => r.openFolderButton.visible, 5000)
        save(host, "restore-result")
    }
}
