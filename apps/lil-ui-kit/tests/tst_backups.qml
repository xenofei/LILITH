// The Backups panel (OPS-084, OPS-085, OPS-050, OPS-087, APP-133, APP-156; Appendix L "Words") on
// FakeCore's scripted answers, in the core's own shapes (CoreShapes.js): each state's sentence and a
// destination's lines, the drives that could hold backups and each one's reason, adding a drive
// through its confirmation to the recovery sheet (which can't be closed unconfirmed, and whose words
// reach no log, no call and no property that outlives it), a running backup's phases, a restore's
// refusals and result in words, the keyboard and accessible names of every control, and labels
// from outside shown as plain text.
import QtQuick
import QtQuick.Dialogs
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "Backups"
    when: windowShown
    width: 200
    height: 100

    Component {
        id: fakeComponent
        FakeCore { project: "sketchbook" }
    }

    // What the panel reaches the shell through, recorded.
    Component {
        id: fakeShellComponent
        QtObject {
            property var opened: []
            function openPanelOn(id, method, arg, focus) {
                opened = opened.concat([{id: id, method: method, arg: arg, focus: focus}])
            }
        }
    }

    // What prints and saves the sheet, recorded: never the real SheetOut, so no test prints. A plain
    // object, since a QML object can't declare a method named `print`.
    function makeSheetOut() {
        const out = {ok: true, printed: [], written: []}
        out.print = (text, window) => {
            out.printed.push({text: text, window: window})
            return out.ok
        }
        out.writeTo = (url, text) => {
            out.written.push({url: String(url), text: text})
            return out.ok
        }
        return out
    }

    // What "Open folder" opens, recorded.
    Component {
        id: openerComponent
        QtObject {
            property var urls: []
            function open(url) {
                urls = urls.concat([String(url)])
                return true
            }
        }
    }

    Component {
        id: panelComponent
        Window {
            id: host
            required property var core
            property var shell: null
            property var opener: null
            // Null or a fake: the panel never gets the real SheetOut here.
            property var sheetOut: null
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
                openExternally: url => host.opener ? host.opener.open(url) : false
                sheetOut: host.sheetOut
            }
        }
    }

    // The panel as the shell makes it: no sheetOut given, so it takes Lilith.Shim's SheetOut.
    Component {
        id: realOutComponent
        Window {
            id: realHost
            required property var core
            readonly property alias panel: realPanel
            width: 800
            height: 600
            visible: true
            BackupsPanel {
                id: realPanel
                anchors.fill: parent
                core: realHost.core
                title: "Backups"
            }
        }
    }

    A11yWalk { id: walk }

    property var answered: ({})

    function init() {
        answered = {}
    }

    // --- Helpers --------------------------------------------------------------------------------

    readonly property string blue: "dst_0000000a"
    readonly property string guidA: "{aaaaaaaa-0000-0000-0000-000000000001}"
    readonly property real hour: 3600 * 1000
    readonly property real day: 24 * hour

    function makeCore() {
        return fakeComponent.createObject(tc)
    }

    function makeHost(core, props) {
        const host = createTemporaryObject(panelComponent, tc, Object.assign({core: core}, props || {}))
        verify(host && host.panel, "BackupsPanel created")
        return host
    }

    function isTool(name) {
        return c => c.name === name
    }

    function nextCall(core, pred) {
        let call = null
        tryVerify(() => (call = core.calls.find(c => pred(c) && !answered[c.id]) || null) !== null, 5000)
        return call
    }

    function answer(core, pred, outcome) {
        const call = nextCall(core, pred)
        answered[call.id] = true
        verify(core.respond(call.id, outcome), "answered " + call.name)
        return call
    }

    function answerStatus(core, state, line, destinations, running) {
        return answer(core, isTool("backup.status"), Shapes.backupStatus(state, line, destinations, running))
    }

    // RFC 3339 in UTC, `ms` before now, in whole seconds.
    function isoAgo(ms) {
        return new Date(Date.now() - ms).toISOString().replace(/\.\d+Z$/, "Z")
    }

    // A backup's name as Appendix L words it, in local time.
    function backupName(isoText) {
        const months = ["January", "February", "March", "April", "May", "June", "July", "August", "September",
                        "October", "November", "December"]
        const d = new Date(isoText)
        const pad = n => (n < 10 ? "0" : "") + n
        const year = d.getFullYear() === new Date().getFullYear() ? "" : " " + d.getFullYear()
        return "Backup of " + d.getDate() + " " + months[d.getMonth()] + year + ", " + pad(d.getHours()) + ":"
               + pad(d.getMinutes())
    }

    function backedUp(id, label, over) {
        const at = isoAgo(2 * hour)
        return Shapes.backupDestination(id, label, Object.assign({last_ok: at, last_seen: at, size_bytes: 1610612736,
                                                                  last_run: Shapes.backupLastRun(at, "ok")}, over || {}))
    }

    function texts(item) {
        const out = []
        const walkItem = i => {
            if (!i.visible)
                return
            if (typeof i.text === "string" && typeof i.lineCount === "number")
                out.push(i.text)
            for (let n = 0; n < i.children.length; ++n)
                walkItem(i.children[n])
        }
        walkItem(item)
        return out
    }

    function shows(item, s) {
        return texts(item).some(t => t.indexOf(s) >= 0)
    }

    function cardLines(card) {
        const out = []
        for (let i = 0; i < card.lineRepeater.count; ++i)
            out.push(card.lineRepeater.itemAt(i).text)
        return out
    }

    // A panel shown with `destinations` read.
    function loaded(core, destinations, props) {
        const host = makeHost(core, props)
        answerStatus(core, destinations.length ? "ok" : "none",
                     destinations.length ? "Backed up 2 hours ago" : "No backups yet: your work exists only on this disk",
                     destinations)
        tryVerify(() => host.panel.statusText.text !== "", 5000)
        return host
    }

    // The add view, its drives read.
    function openAdd(core, panel, candidates) {
        panel.addButton.click()
        compare(panel.view, "add")
        answer(core, isTool("backup.destinations"), Shapes.backupDestinations([], candidates))
        tryCompare(panel.addDrive.candidateRepeater, "count", candidates.length)
    }

    // The restore view, its backups read.
    function openRestore(core, panel, rows) {
        panel.restoreButton.click()
        compare(panel.view, "restore")
        const list = answer(core, isTool("backup.list"), Shapes.backupList(blue, rows))
        compare(list.args, {destination: blue})
        tryCompare(panel.restoreView.backupBox, "count", rows.length)
    }

    // The add flow up to the recovery sheet: `sheetText` is the sheet the add answers with.
    function addWithSheet(core, panel, shell, sheetText) {
        openAdd(core, panel, [Shapes.backupCandidate(guidA, "X:\\", "Blue drive", 500 * 1073741824, null)])
        const drive = panel.addDrive
        drive.candidateRepeater.itemAt(0).pickButton.click()
        drive.nameField.text = "Blue drive"
        verify(drive.addButton.enabled)
        drive.addButton.click()
        const call = nextCall(core, isTool("backup.destination_add"))
        compare(call.args, {kind: "drive", volume_guid: guidA, label: "Blue drive"})
        verify(core.respond(call.id, Shapes.pendingConfirmation("cf_00000000000000c1", "rt_c1")))
        compare(shell.opened[shell.opened.length - 1],
                {id: "confirmations", method: "showConfirmation", arg: "cf_00000000000000c1", focus: true})
        verify(!drive.addButton.enabled, "one add at a time")
        verify(core.respond(call.id, Shapes.backupAdded(Shapes.backupRecord(blue, "Blue drive", "5f1e", guidA),
                                                        {password: "unused here", text: sheetText})))
        tryCompare(panel, "view", "sheet")
        verify(panel.sheetLoader.item, "the sheet")
        return panel.sheetLoader.item
    }

    // Every string the objects under `root` hold that contains `needle`: their properties, and what
    // a property holding a plain value (not an object of Qt's) holds, as JSON.
    function holders(root, needle) {
        const found = []
        const seen = []
        const visit = (o, path) => {
            if (!o || seen.indexOf(o) >= 0)
                return
            seen.push(o)
            for (const key in o) {
                let v
                try {
                    v = o[key]
                } catch (e) {
                    continue
                }
                if (typeof v === "string") {
                    if (v.indexOf(needle) >= 0)
                        found.push(path + "." + key)
                } else if (v && typeof v === "object" && typeof v.objectName !== "string"
                           && (Array.isArray(v) || Object.getPrototypeOf(v) === Object.prototype)) {
                    let json = ""
                    try {
                        const met = []
                        json = JSON.stringify(v, (k, x) => {
                            if (x && typeof x === "object") {
                                // A QObject is visited as an object of its own, not as a value.
                                if (typeof x.objectName === "string" || met.indexOf(x) >= 0)
                                    return undefined
                                met.push(x)
                            }
                            return x
                        }) || ""
                    } catch (e) {
                    }
                    if (json.indexOf(needle) >= 0)
                        found.push(path + "." + key)
                }
            }
            const kids = o.data !== undefined ? o.data : o.children
            for (let n = 0; kids && n < kids.length; ++n)
                visit(kids[n], path + "/" + String(kids[n]))
            if (o.item)
                visit(o.item, path + "/item")
            if (o.contentItem)
                visit(o.contentItem, path + "/contentItem")
        }
        visit(root, String(root))
        return found
    }

    // --- The status and the destinations --------------------------------------------------------

    function test_each_state_shows_its_sentence() { // spec: OPS-084, OPS-085, APP-133, APP-134
        const unseen = Shapes.backupDestination(blue, "Blue drive", {seen: false, last_ok: isoAgo(8 * day),
                                                                     last_seen: isoAgo(8 * day)})
        const failed = Shapes.backupDestination(blue, "Blue drive", {
            last_run: Shapes.backupLastRun(isoAgo(hour), "failed", {code: "backup.tool",
                                                                    message: "The backup tool failed: <path> is locked"})})
        const cases = [
            {state: "ok", line: "Backed up 2 hours ago", destinations: [backedUp(blue, "Blue drive")]},
            {state: "running", line: "Backing up… 42%", destinations: [backedUp(blue, "Blue drive")],
             running: {destination: blue, phase: "backup", percent: 42}},
            {state: "warning", line: "Backup drive not seen for 7 days", destinations: [unseen]},
            {state: "failed", line: "Last backup failed: open the Backups panel to see why", destinations: [failed]},
        ]
        // No destination: the core's line, and what a backup drive is for.
        const core = makeCore()
        const host = makeHost(core)
        const panel = host.panel
        compare(panel.Accessible.name, "Backups")
        answerStatus(core, "none", "No backups yet: your work exists only on this disk", [])
        tryCompare(panel.statusText, "text", "No backups yet: your work exists only on this disk")
        compare(panel.statusText.textFormat, Text.PlainText)
        verify(panel.introText.visible)
        compare(panel.introText.text, "Keep a copy of your work on a second drive: an external drive, or another disk in "
                                      + "this PC. Backups are encrypted before they are written.")
        verify(!panel.backUpButton.enabled, "nothing to back up to")
        verify(!panel.restoreButton.enabled, "nothing to restore from")
        verify(panel.addButton.enabled)
        compare(core.subscribed.indexOf("backups") >= 0, true, "it follows the backups topic while shown")
        // Each change reads the status again.
        for (const c of cases) {
            core.emit("backups", "event", Shapes.backupChanged(c.state, c.line, blue, c.running ? c.running.phase : null,
                                                               c.running ? "job_000000000001" : null))
            answerStatus(core, c.state, c.line, c.destinations, c.running)
            tryCompare(panel.statusText, "text", c.line)
            verify(!panel.introText.visible, c.state + ": a destination")
            compare(panel.cardRepeater.count, 1)
            compare(panel.runningLine.visible, c.state === "running")
            compare(panel.backUpButton.enabled, c.state !== "running", c.state)
            verify(panel.restoreButton.enabled, c.state)
        }
    }

    // A status read that fails says so, in the warning tone: "The core didn't answer." with no
    // message, and a core with no backup tools that it is too old (Appendix L "The status line").
    function test_a_status_read_that_fails_is_said() { // spec: APP-133, APP-134
        for (const [error, line] of [
                 [Shapes.refusal("core.unreachable", ""), "The core didn't answer."],
                 [Shapes.refusal("tool.unknown", "There is no tool called \"backup.status\"."),
                  "This LILITH core is too old for backups. Update LILITH."]]) {
            // A new core numbers its calls from the start again.
            answered = {}
            const core = makeCore()
            const panel = makeHost(core).panel
            answer(core, isTool("backup.status"), error)
            tryCompare(panel.statusText, "text", line, 5000)
            verify(Qt.colorEqual(panel.statusText.color, Theme.warning), line)
        }
    }

    function test_a_destinations_lines() { // spec: OPS-084, OPS-085, APP-133
        const old = "2025-03-02T08:00:00Z"
        const second = "The second pass was cancelled; the backup from the first pass is kept."
        const destinations = [
            backedUp("dst_00000001", "Blue drive"),
            Shapes.backupDestination("dst_00000002", "Green drive", {seen: false, away: true, last_ok: old, last_seen: isoAgo(30 * day),
                                                                     size_bytes: 1024}),
            Shapes.backupDestination("dst_00000003", "Red drive", {
                last_run: Shapes.backupLastRun(isoAgo(hour), "failed", {code: "backup.destination_missing",
                                                                        message: "The backup drive isn't connected."})}),
            backedUp("dst_00000004", "Grey drive", {last_run: Shapes.backupLastRun(isoAgo(hour), "ok", {
                code: "backup.tool", message: "The backup tool failed: pack 3 is damaged", failed_step: "check"})}),
            backedUp("dst_00000005", "White drive", {last_run: Shapes.backupLastRun(isoAgo(hour), "ok", {
                code: "backup.tool", message: "The backup tool failed: the lock is held", failed_step: "prune"})}),
            backedUp("dst_00000006", "Black drive", {last_run: Shapes.backupLastRun(isoAgo(hour), "ok", {
                failed_step: "second pass", message: second})}),
            backedUp("dst_00000007", "Pink drive", {last_run: Shapes.backupLastRun(isoAgo(hour), "partial", {
                code: "backup.partial", message: "Partial backup: 3 files could not be read", partial_count: 3,
                files_unread: ["<workspace>/projects/sketchbook/a.png", "<local>/usage-loose.jsonl"],
                files_unread_cut: true})}),
        ]
        const core = makeCore()
        const panel = loaded(core, destinations).panel
        tryCompare(panel.cardRepeater, "count", 7)
        const card = i => panel.cardRepeater.itemAt(i)
        const last = "Last backup: " + backupName(isoAgo(2 * hour)) + " (2 hours ago)"
        compare(card(0).title, "Blue drive")
        compare(cardLines(card(0)), [last, "Size: 1.5 GiB", "Protection: a drive at this PC"])
        const days = Math.floor((Date.now() - Date.parse(old)) / day)
        compare(cardLines(card(1)), ["Last backup: " + backupName(old) + " (" + days + " days ago)", "Size: 1 KiB",
                                     "Protection: a drive at this PC", "Not connected", "Backup drive not seen for 30 days"])
        verify(backupName(old).indexOf(" 2025, ") > 0, "another year's backup names its year")
        compare(cardLines(card(2)), ["No backups yet", "Size: unknown", "Protection: a drive at this PC",
                                     "Last backup failed: The backup drive isn't connected."])
        compare(cardLines(card(3)), [last, "Size: 1.5 GiB", "Protection: a drive at this PC",
                                     "The last check of Grey drive found a problem: The backup tool failed: pack 3 is damaged",
                                     "The backups on this drive may be damaged. LILITH won't remove old backups from it "
                                     + "until a check passes. Add another backup drive and back up to it."])
        compare(cardLines(card(4)).slice(3), ["Old backups on White drive couldn't be removed: The backup tool failed: the "
                                              + "lock is held"])
        compare(cardLines(card(5)).slice(3), ["Backed up 2 hours ago, but the second pass didn't finish: " + second])
        // A partial backup: its count, then the files on request, and what to do.
        const partial = card(6)
        compare(cardLines(partial).slice(3), ["Partial backup: 3 files could not be read"])
        verify(shows(partial, "Close the programs that are using them, then back up again."))
        verify(partial.filesButton.visible)
        compare(partial.filesButton.text, "Show the files")
        verify(!shows(partial, "<local>/usage-loose.jsonl"), "the files wait for the button")
        partial.filesButton.click()
        tryVerify(() => shows(partial, "<local>/usage-loose.jsonl"), 2000)
        verify(shows(partial, "<workspace>/projects/sketchbook/a.png"))
        verify(shows(partial, "and 1 more"), "the core counted 3 and listed 2")
        for (let i = 0; i < 6; ++i)
            verify(!card(i).filesButton.visible, "only a partial backup lists files")
        for (let i = 0; i < 7; ++i)
            compare(card(i).removeButton.text, "Remove…")
    }

    // A failed check keeps its lines until a check passes, also when a later backup failed for
    // another reason (`check_problem`).
    function test_a_failed_check_stays_on_the_card() { // spec: OPS-080, APP-133
        const failed = Shapes.backupLastRun(isoAgo(hour), "failed", {code: "backup.same_disk", message: "Another reason."})
        const core = makeCore()
        const panel = loaded(core, [
            backedUp(blue, "Blue drive", {last_run: failed, check_problem: "Some backup data on Blue drive is damaged."}),
            backedUp("dst_00000002", "Red drive", {last_run: failed})]).panel
        tryCompare(panel.cardRepeater, "count", 2)
        const card = i => panel.cardRepeater.itemAt(i)
        compare(cardLines(card(0)).slice(3), ["Last backup failed: Another reason.",
                                              "The last check of Blue drive found a problem: Some backup data on Blue drive is damaged.",
                                              "The backups on this drive may be damaged. LILITH won't remove old backups from it "
                                              + "until a check passes. Add another backup drive and back up to it."])
        compare(cardLines(card(1)).slice(3), ["Last backup failed: Another reason."])
    }

    // A drive that is plugged in without its backups isn't called unplugged; a core that doesn't
    // say so yet gets the words of one that isn't connected.
    function test_a_connected_drive_without_its_backups_says_so() { // spec: OPS-051, APP-133
        const gone = over => Shapes.backupDestination(blue, "Blue drive", Object.assign({seen: false}, over))
        const weeks = {last_ok: isoAgo(40 * day), last_seen: isoAgo(40 * day)}
        for (const [destination, line] of [
                 [gone({backups_missing: true}), "Connected, but its backups weren't found"],
                 // However long ago it was seen with them.
                 [gone(Object.assign({backups_missing: true}, weeks)), "Connected, but its backups weren't found"],
                 [gone({backups_missing: undefined}), "Not connected"],
                 [gone({away: true}), "Not connected"]]) {
            // A new core numbers its calls from the start again.
            answered = {}
            const panel = loaded(makeCore(), [destination]).panel
            tryCompare(panel.cardRepeater, "count", 1)
            compare(cardLines(panel.cardRepeater.itemAt(0)).slice(3), [line])
        }
    }

    // A drive away for a while warns after 7 days, or after 30 while another drive's last backup is
    // under 7 days old (two drives used in turn). One at fault, not merely away, has 7 days always.
    function test_a_drive_used_in_turn_may_be_away_for_30_days() { // spec: OPS-085, APP-133
        const gone = (days, away) => backedUp("dst_00000001", "Blue drive", {seen: false, away: away,
                                                                             last_ok: isoAgo(days * day),
                                                                             last_seen: isoAgo(days * day)})
        const away = days => gone(days, true)
        const atFault = days => gone(days, false)
        const other = days => backedUp("dst_00000002", "Red drive", {last_ok: isoAgo(days * day)})
        const never = Shapes.backupDestination("dst_00000003", "Green drive")
        for (const [destinations, line] of [
                 [[away(8)], "Backup drive not seen for 7 days"],
                 [[away(8), never], "Backup drive not seen for 7 days"],
                 [[away(8), other(8)], "Backup drive not seen for 7 days"],
                 [[away(8), other(6)], "Not connected"],
                 [[away(31), other(6)], "Backup drive not seen for 30 days"],
                 [[atFault(8), other(6)], "Backup drive not seen for 7 days"]]) {
            // A new core numbers its calls from the start again.
            answered = {}
            const panel = loaded(makeCore(), destinations).panel
            tryCompare(panel.cardRepeater, "count", destinations.length)
            compare(cardLines(panel.cardRepeater.itemAt(0)).pop(), line)
        }
    }

    function test_remove_asks_its_confirmation() { // spec: OPS-084, CORE-109
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = loaded(core, [backedUp(blue, "Blue drive")], {shell: shell}).panel
        tryCompare(panel.cardRepeater, "count", 1)
        panel.cardRepeater.itemAt(0).removeButton.click()
        const call = nextCall(core, isTool("backup.destination_remove"))
        compare(call.args, {id: blue})
        verify(core.respond(call.id, Shapes.pendingConfirmation("cf_00000000000000d1", "rt_d1")))
        compare(shell.opened, [{id: "confirmations", method: "showConfirmation", arg: "cf_00000000000000d1", focus: true}])
        verify(!panel.cardRepeater.itemAt(0).removeButton.enabled, "one remove at a time")
        // Denied: the core's words, and the button again.
        verify(core.respond(call.id, Shapes.refusal("confirm.denied", "The confirmation was denied.")))
        tryVerify(() => panel.banner.visible, 2000)
        compare(panel.banner.text, "The confirmation was denied.")
        verify(panel.cardRepeater.itemAt(0).removeButton.enabled)
    }

    // A remove can wait for the core's work on another drive: 15 s after its confirmation was
    // answered, not before, it says so with "Hide"; hidden, it stays so and its answer is taken.
    function test_a_slow_remove_says_so_and_can_be_hidden() { // spec: OPS-084, APP-034
        const core = makeCore()
        const panel = loaded(core, [backedUp(blue, "Blue drive")]).panel
        tryCompare(panel.cardRepeater, "count", 1)
        panel.slowAfter = 1
        panel.cardRepeater.itemAt(0).removeButton.click()
        const call = nextCall(core, isTool("backup.destination_remove"))
        answered[call.id] = true
        verify(core.respond(call.id, Shapes.pendingConfirmation("cf_00000000000000d2", "rt_d2")))
        verify(!panel.removeWait.waiting, "the owner's answer is awaited, not the core")
        panel.slowAfter = 60000
        core.emit("confirmations", "event", Shapes.confirmationEvent("answered",
            Shapes.confirmation("cf_00000000000000d2", "backup.destination_remove", "2026-12-07T00:00:00Z", {state: "approved"})))
        tryVerify(() => panel.removeWait.waiting, 5000, "now the core is awaited")
        becomesSlow(panel, panel.removeWait, "Hide")
        panel.removeWait.button.click()
        verify(!panel.removeWait.visible)
        wait(100)
        verify(!panel.removeWait.visible, "it stays hidden")
        compare(core.cancelled.indexOf(call.id), -1, "the remove goes on")
        verify(core.respond(call.id, Shapes.refusal("backup.busy", "A backup is already running. Wait for it to finish.")))
        tryVerify(() => panel.banner.visible, 2000, "its answer is taken")
        verify(panel.cardRepeater.itemAt(0).removeButton.enabled)
    }

    function test_a_drive_being_checked_shows_one_line_and_remove() { // spec: OPS-050, OPS-084
        const core = makeCore()
        const checked = Shapes.backupDestination(blue, "Blue drive", {checking: true, seen: false})
        const panel = loaded(core, [checked]).panel
        tryCompare(panel.cardRepeater, "count", 1)
        const card = panel.cardRepeater.itemAt(0)
        compare(card.title, "Blue drive")
        compare(cardLines(card), ["LILITH is checking this drive's backups."])
        verify(!shows(card, "Protection"), "no other line")
        verify(!card.filesButton.visible)
        verify(card.removeButton.visible)
        compare(card.removeButton.text, "Remove…")
        // Nothing backs up to it or restores from it.
        verify(!panel.backUpButton.enabled)
        verify(!panel.restoreButton.enabled)
        compare(panel.restoreView.destinations, [])
        card.removeButton.click()
        compare(nextCall(core, isTool("backup.destination_remove")).args, {id: blue})
    }

    // --- Adding a drive -------------------------------------------------------------------------

    function test_the_candidates_and_their_reasons() { // spec: OPS-051, OPS-061, OPS-062, OPS-084
        const core = makeCore()
        const panel = loaded(core, []).panel
        openAdd(core, panel, [
            Shapes.backupCandidate(guidA, "X:\\", "Blue drive", 500 * 1073741824, null),
            Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000002}", "Y:\\", "", 1000000000000, "same_disk"),
            Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000003}", "Z:\\", "Cloud", 1099511627776, "synced", "OneDrive"),
            Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000004}", "W:\\", "Small", 1024, "no_room"),
            Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000005}", "V:\\", "Net", 0, "not_fixed_or_removable"),
        ])
        const drive = panel.addDrive
        verify(shows(drive, "Pick a drive for your backups. LILITH keeps them in a folder named LILITH-Backups on it."))
        const row = i => drive.candidateRepeater.itemAt(i)
        // The one that can hold backups is a choice; the others say why not.
        verify(row(0).pickButton.visible)
        compare(row(0).pickButton.text, "Blue drive (X:\\), 500 GiB free")
        verify(!row(0).reasonLine.visible)
        const refused = [
            ["Unnamed drive (Y:\\), 931.3 GiB free", "A backup can't live on the disk it protects"],
            ["Cloud (Z:\\), 1,024 GiB free", "This folder is synced by OneDrive: a backup can't live there"],
            ["Small (W:\\), 1 KiB free", "Not enough free space for a first backup"],
            ["Net (V:\\), 0 B free", "Backups need a drive in or plugged into this PC, not a network or disc drive"],
        ]
        for (let i = 0; i < refused.length; ++i) {
            verify(!row(i + 1).pickButton.visible, "no choice for a refused drive")
            compare(row(i + 1).driveLine.text, refused[i][0])
            compare(row(i + 1).reasonLine.text, refused[i][1])
            compare(row(i + 1).reasonLine.textFormat, Text.PlainText)
        }
        compare(drive.nameField.Accessible.name, "Name")
        verify(!drive.addButton.enabled, "nothing picked yet")
        row(0).pickButton.click()
        verify(row(0).pickButton.checked)
        verify(drive.addButton.enabled)
        row(0).pickButton.click()
        verify(!row(0).pickButton.checked, "picked again: unpicked")
        verify(!drive.addButton.enabled)
        verify(!drive.lookAgainButton.visible, "drives are listed")
        drive.backButton.click()
        compare(panel.view, "main")
    }

    function test_a_drive_that_holds_backups_says_reconnect_takes_them_back() { // spec: OPS-084
        const core = makeCore()
        const panel = loaded(core, []).panel
        const words = "This drive already holds LILITH backups. To use them on this PC, run lil backup "
                    + "reconnect in a terminal instead of adding the drive. It asks for the password on "
                    + "your recovery sheet."
        openAdd(core, panel, [
            Shapes.backupCandidate(guidA, "X:\\", "Blue drive", 500 * 1073741824, null, undefined, true),
            Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000002}", "Y:\\", "Plain", 500 * 1073741824, null),
            Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000003}", "Z:\\", "Small", 1024, "no_room",
                                   undefined, true),
        ])
        const drive = panel.addDrive
        const row = i => drive.candidateRepeater.itemAt(i)
        // Under the drives that hold backups only, usable or not, after the reason line.
        verify(row(0).backupsLine.visible)
        compare(row(0).backupsLine.text, words)
        compare(row(0).backupsLine.textFormat, Text.PlainText)
        verify(!row(1).backupsLine.visible, "a plain drive says nothing")
        verify(row(2).backupsLine.visible)
        verify(row(2).reasonLine.visible)
        verify(row(2).backupsLine.y > row(2).reasonLine.y, "after the reason line")
        // Adding that drive still works as it does today.
        row(0).pickButton.click()
        verify(drive.addButton.enabled)
        drive.addButton.click()
        compare(nextCall(core, isTool("backup.destination_add")).args, {kind: "drive", volume_guid: guidA})
        // An older core sends no `has_backups`: nothing shows.
        const older = Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000004}", "W:\\", "Old", 1024, null)
        delete older.has_backups
        drive.answer = {destinations: [], candidates: [older]}
        tryCompare(drive.candidateRepeater, "count", 1)
        verify(!row(0).backupsLine.visible, "an older core shows nothing")
    }

    function test_no_drive_look_again() { // spec: OPS-084
        const core = makeCore()
        const panel = loaded(core, []).panel
        openAdd(core, panel, [])
        const drive = panel.addDrive
        verify(shows(drive, "No other drive is connected. Connect an external drive, then press Look again."))
        verify(drive.lookAgainButton.visible)
        compare(drive.lookAgainButton.text, "Look again")
        drive.lookAgainButton.click()
        answer(core, isTool("backup.destinations"), Shapes.backupDestinations([], [
            Shapes.backupCandidate(guidA, "X:\\", "Blue drive", 500 * 1073741824, null)]))
        tryCompare(drive.candidateRepeater, "count", 1)
        verify(!drive.lookAgainButton.visible)
    }

    function test_an_add_that_is_refused_says_why() { // spec: OPS-084, OPS-062
        const core = makeCore()
        const panel = loaded(core, []).panel
        openAdd(core, panel, [Shapes.backupCandidate(guidA, "X:\\", "Blue drive", 500 * 1073741824, null)])
        panel.addDrive.candidateRepeater.itemAt(0).pickButton.click()
        panel.addDrive.addButton.click()
        const call = nextCall(core, isTool("backup.destination_add"))
        compare(call.args, {kind: "drive", volume_guid: guidA}, "no name: the core names it")
        verify(core.respond(call.id, Shapes.refusal("backup.same_disk", "A backup can't live on the disk it protects")))
        tryCompare(panel.addDrive.problemText, "text", "A backup can't live on the disk it protects")
        compare(panel.view, "add")
        verify(panel.addDrive.addButton.enabled, "it can be tried again")
    }

    // --- The recovery sheet ---------------------------------------------------------------------

    readonly property string password: "ABCD EFGH IJKL MNOP QRST UVWX YZ23 4567 ABCD EFGH IJKL MNOP QRST"
    readonly property string sheet: "LILITH backup recovery sheet\nMade 19 December 2026\nPassword: " + password
        + "\nThis password opens every backup LILITH made on this PC. Without it no backup can be restored, and "
        + "nobody can recover it for you, LILITH included.\nKeep this sheet away from this PC: print it, or save it "
        + "somewhere that is neither this PC nor the backup drive.\nTo use your backups on another PC, or after "
        + "reinstalling: install LILITH, connect the backup drive, run lil backup reconnect and type this password.\n"
        + "Without LILITH: these are restic backups (restic.net, free). Type the password in capitals without spaces.\n"
        + "README.txt in LILITH-Backups on the drive explains the rest."

    function test_the_sheet_cant_be_closed_unconfirmed() { // spec: OPS-050, OPS-084
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const host = loaded(core, [], {shell: shell})
        const panel = host.panel
        const s = addWithSheet(core, panel, shell, sheet)
        verify(shell.opened.some(o => o.id === "backups" && o.focus), "the panel comes to the front for its sheet")
        verify(shows(s, "Your recovery sheet"))
        verify(shows(s, "This is the only time LILITH shows this password. Print it or save it somewhere off this PC "
                        + "before you close this."))
        compare(s.sheetText.text, sheet)
        compare(s.sheetText.textFormat, Text.PlainText)
        compare(s.printButton.text, "Print")
        compare(s.saveButton.text, "Save as a file")
        compare(s.suggestedName, "LILITH recovery sheet.txt")
        verify(!s.printButton.enabled && !s.saveButton.enabled, "nothing to print or save with")
        compare(s.storedBox.text, "I have stored this")
        verify(!s.storedBox.checked)
        compare(s.closeButton.text, "Close")
        verify(!s.closeButton.enabled, "Close waits for the box")
        // Neither a click, nor close(), nor Escape closes it.
        mouseClick(s.closeButton)
        s.close()
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        s.storedBox.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Escape)
        compare(panel.view, "sheet")
        verify(panel.sheetLoader.item === s, "still open")
        verify(!panel.addButton.visible, "nothing else in the panel meanwhile")
        // Checked, it closes, and the sheet is gone.
        keyClick(Qt.Key_Space)
        verify(s.storedBox.checked)
        verify(s.closeButton.enabled)
        s.closeButton.click()
        tryVerify(() => panel.sheetLoader.item === null, 2000)
        compare(panel.view, "main")
        verify(panel.addButton.visible)
    }

    function test_the_sheets_words_reach_no_log_call_or_lasting_property() { // spec: OPS-050
        TestFiles.captureMessages()
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const host = loaded(core, [], {shell: shell})
        const panel = host.panel
        const s = addWithSheet(core, panel, shell, sheet)
        tryVerify(() => sheetAcks(core).length === 1, 5000, "drawn, so acknowledged")
        // While open: only the sheet holds it (and the scan finds it there).
        const open = holders(host, password)
        verify(open.length > 0, "the scan finds the sheet's own")
        compare(open.filter(p => p.indexOf("RecoverySheet") < 0), [], "nothing but the sheet holds the password")
        verify(!panel.banner.visible)
        s.storedBox.click()
        s.closeButton.click()
        tryVerify(() => panel.sheetLoader.item === null, 2000)
        // The add's answer settles a status read and the panel's own calls.
        const statusAgain = core.calls.filter(c => c.name === "backup.status" && !answered[c.id])
        for (const c of statusAgain) {
            answered[c.id] = true
            core.respond(c.id, Shapes.backupStatus("none", "No backups yet: your work exists only on this disk",
                                                   [Shapes.backupDestination(blue, "Blue drive")]))
        }
        wait(100)
        compare(holders(host, password), [], "no property holds it once the sheet is closed")
        compare(holders(host, "LILITH backup recovery sheet"), [], "nor the sheet's words")
        compare(JSON.stringify(core.calls).indexOf(password), -1, "no call carries it")
        compare(core.calls.map(c => c.name).filter(n => n !== "backup.status" && n !== "backup.destinations"),
                ["backup.destination_add", "backup/sheet_shown"], "and no other call was made")
        const logged = TestFiles.capturedMessages()
        TestFiles.stopCapture()
        compare(logged.filter(m => m.indexOf(password) >= 0 || m.indexOf("recovery sheet") >= 0), [],
                "no log line holds it")
    }

    function sheetAcks(core) {
        return core.calls.filter(c => c.kind === "sheetShown")
    }

    // The core hears the sheet is on screen once, after a frame was drawn with it in view, for the
    // add's own destination; never again, whatever is drawn later.
    function test_the_sheet_is_acknowledged_once_after_it_is_drawn() { // spec: OPS-050
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const host = loaded(core, [], {shell: shell})
        const panel = host.panel
        const s = addWithSheet(core, panel, shell, sheet)
        tryVerify(() => sheetAcks(core).length === 1, 5000)
        const ack = sheetAcks(core)[0]
        compare(ack.name, "backup/sheet_shown")
        compare(ack.args, {destination: blue})
        verify(core.respond(ack.id, {status: "ok"}))
        // More frames: no second one.
        s.storedBox.click()
        wait(300)
        compare(sheetAcks(core).length, 1, "sent once")
        verify(!s.lost)
        compare(s.sheetText.text, sheet)
        s.closeButton.click()
        tryVerify(() => panel.sheetLoader.item === null, 2000)
        compare(sheetAcks(core).length, 1)
    }

    // A refused acknowledgement (the add was undone) replaces the sheet at once: its words, and
    // "Close", which closes without the box; the password is gone from every property, and the app
    // may quit without asking.
    function test_a_refused_acknowledgement_replaces_the_sheet() { // spec: OPS-050
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const host = loaded(core, [], {shell: shell})
        const panel = host.panel
        const s = addWithSheet(core, panel, shell, sheet)
        tryVerify(() => sheetAcks(core).length === 1, 5000)
        verify(panel.sheetPending, "the sheet holds the quit meanwhile")
        verify(core.respond(sheetAcks(core)[0].id, {status: "error", error: {
            code: "state.unavailable", category: "state",
            message: "Nothing was added. Add Blue drive as a backup drive again."}}))
        tryVerify(() => s.lost, 2000)
        const lost = "LILITH didn't hear back in time, so Blue drive wasn't added. Add it again."
        compare(s.lostLine.text, lost)
        verify(shows(s, lost))
        verify(!shows(s, "Your recovery sheet"))
        compare(s.text, "")
        verify(!s.sheetText.visible && !s.storedBox.visible && !s.printButton.visible)
        compare(holders(host, password), [], "the password is gone")
        verify(!panel.sheetPending, "nothing to keep: the app may quit")
        verify(s.closeButton.enabled)
        s.closeButton.click()
        tryVerify(() => panel.sheetLoader.item === null, 2000)
        compare(panel.view, "main")
        compare(sheetAcks(core).length, 1)
    }

    // The bridge's answer when the connection closed with the acknowledgement out: it may have run.
    function lostAnswer() {
        return {status: "error", error: {code: "core.unreachable", category: "transient",
                message: "The connection to the core closed while the call was under way. It may have run.",
                data: {sent: true, reason: "closed"}}}
    }

    // The `backup/add_state` reads, in order.
    function stateReads(core) {
        return core.calls.filter(c => c.kind === "addState")
    }

    // The calls after `call` that could make an add again: any but reads of its state.
    function sentAgain(core, call) {
        const at = core.calls.indexOf(call)
        return core.calls.filter((c, i) => i > at && (c.kind === "sheetShown"
                                                       || (c.kind === "call" && c.name === "backup.destination_add")))
    }

    // No answer to the acknowledgement (the connection closed: the core may have heard it): the
    // sheet and the quit hold stay, "I have stored this" checked or not, and nothing is read till
    // the core is connected again. Then `backup/add_state` is read for the add's destination:
    // `waiting`, the sheet and the hold stay and it is read again 2 s later; `stood`, the sheet
    // stays as after an `ok` and the hold ends. Nothing is sent again.
    function test_an_unanswered_acknowledgement_keeps_the_sheet_till_the_add_stood() { // spec: OPS-050
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const host = loaded(core, [], {shell: shell})
        const panel = host.panel
        const s = addWithSheet(core, panel, shell, sheet)
        tryVerify(() => sheetAcks(core).length === 1, 5000)
        const ack = sheetAcks(core)[0]
        core.connection = "connecting"
        verify(core.respond(ack.id, lostAnswer()))
        wait(100)
        verify(!s.lost, "the sheet stays")
        compare(s.sheetText.text, sheet)
        s.storedBox.click()
        verify(s.stored)
        verify(panel.sheetPending, "the quit stays held while it isn't known")
        compare(stateReads(core).length, 0, "nothing is read while not connected")
        core.connection = "ready"
        tryVerify(() => stateReads(core).length === 1, 2000, "read once connected")
        compare(stateReads(core)[0].args, {destination: blue})
        verify(core.respond(stateReads(core)[0].id, {status: "ok", state: "waiting"}))
        wait(500)
        verify(panel.sheetPending && !s.lost, "waiting: the sheet and the hold stay")
        compare(stateReads(core).length, 1, "read again only 2 s later")
        tryVerify(() => stateReads(core).length === 2, 4000, "read again")
        verify(core.respond(stateReads(core)[1].id, {status: "ok", state: "stood"}))
        tryVerify(() => !panel.sheetPending, 2000, "the add stood: the hold ends")
        verify(!s.lost)
        compare(s.sheetText.text, sheet)
        compare(sentAgain(core, ack), [], "nothing is sent again")
        wait(2500)
        compare(stateReads(core).length, 2, "no read once it stood")
        s.closeButton.click()
        tryVerify(() => panel.sheetLoader.item === null, 2000)
    }

    // The same, but the add is being undone, then undone: the sheet goes as for a refusal.
    function test_an_unanswered_acknowledgement_whose_add_was_undone_loses_the_sheet() { // spec: OPS-050
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const host = loaded(core, [], {shell: shell})
        const panel = host.panel
        const s = addWithSheet(core, panel, shell, sheet)
        tryVerify(() => sheetAcks(core).length === 1, 5000)
        const ack = sheetAcks(core)[0]
        verify(core.respond(ack.id, lostAnswer()))
        // Still connected: read at once.
        tryVerify(() => stateReads(core).length === 1, 2000)
        verify(core.respond(stateReads(core)[0].id, {status: "ok", state: "undoing"}))
        wait(500)
        verify(!s.lost && panel.sheetPending, "undoing: the sheet and the hold stay")
        tryVerify(() => stateReads(core).length === 2, 4000, "read again")
        verify(core.respond(stateReads(core)[1].id, {status: "ok", state: "undone"}))
        tryVerify(() => s.lost, 2000)
        compare(s.lostLine.text, "LILITH didn't hear back in time, so Blue drive wasn't added. Add it again.")
        compare(holders(host, password), [], "the password is gone")
        verify(!panel.sheetPending)
        compare(sentAgain(core, ack), [], "nothing is sent again")
    }

    // A read that fails (the core went again) is made again, never the add.
    function test_a_failed_read_of_the_adds_state_is_made_again() { // spec: OPS-050
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const host = loaded(core, [], {shell: shell})
        const panel = host.panel
        const s = addWithSheet(core, panel, shell, sheet)
        tryVerify(() => sheetAcks(core).length === 1, 5000)
        const ack = sheetAcks(core)[0]
        verify(core.respond(ack.id, lostAnswer()))
        tryVerify(() => stateReads(core).length === 1, 2000)
        verify(core.respond(stateReads(core)[0].id, lostAnswer()))
        verify(!s.lost && panel.sheetPending)
        tryVerify(() => stateReads(core).length === 2, 4000, "read again")
        verify(core.respond(stateReads(core)[1].id, {status: "ok", state: "stood"}))
        tryVerify(() => !panel._ackUnsure, 2000, "the add stood")
        verify(panel.sheetPending, "the sheet holds the quit till it is stored")
        s.storedBox.click()
        verify(!panel.sheetPending)
        compare(sentAgain(core, ack), [], "nothing is sent again")
    }

    // Answers each read of the add's state not answered yet with `answer`; `answered` keeps track.
    function answerReads(core, answered, answer) {
        for (const c of stateReads(core)) {
            if (!answered[c.id]) {
                answered[c.id] = true
                verify(core.respond(c.id, answer))
            }
        }
    }

    // Reads that keep saying `waiting`: the panel never gives up. The sheet and the quit hold stay,
    // it reads on every 2 s, and after 15 s the line under the sheet says it is slow. Once the add
    // stood, the hold and the line go.
    function test_a_slow_add_says_so_under_the_sheet() { // spec: OPS-050
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const host = loaded(core, [], {shell: shell})
        const panel = host.panel
        const s = addWithSheet(core, panel, shell, sheet)
        tryVerify(() => sheetAcks(core).length === 1, 5000)
        const ack = sheetAcks(core)[0]
        verify(core.respond(ack.id, lostAnswer()))
        const lost = Date.now()
        const answered = {}
        const waiting = {status: "ok", state: "waiting"}
        tryVerify(() => { answerReads(core, answered, waiting); return stateReads(core).length >= 3 }, 8000)
        verify(!s.noteLine.visible, "not slow yet")
        compare(panel.ackNote, "")
        tryVerify(() => { answerReads(core, answered, waiting); return s.noteLine.visible }, 20000,
                  "the slow line")
        verify(Date.now() - lost >= 14500, "after 15 s")
        compare(s.noteLine.text, "This is taking longer than usual.")
        verify(shows(s, "This is taking longer than usual."))
        verify(!s.lost && panel.sheetPending, "the sheet and the hold stay")
        const reads = stateReads(core).length
        verify(reads >= 6, "read every 2 s: " + reads)
        tryVerify(() => { answerReads(core, answered, waiting); return stateReads(core).length > reads }, 4000,
                  "and on")
        answerReads(core, answered, waiting)
        tryVerify(() => stateReads(core).length > reads + 1, 4000)
        answerReads(core, answered, {status: "ok", state: "stood"})
        tryVerify(() => !panel._ackUnsure, 2000, "the add stood")
        verify(!s.noteLine.visible, "the line goes")
        compare(s.sheetText.text, sheet)
        compare(sentAgain(core, ack), [], "nothing is sent again")
    }

    // A read with the core's reason shows its line under the sheet at once, in place of the slow
    // line: a drive away, then a drive it can't read; a read without one shows neither.
    function test_the_cores_reason_shows_under_the_sheet() { // spec: OPS-050
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const host = loaded(core, [], {shell: shell})
        const panel = host.panel
        const s = addWithSheet(core, panel, shell, sheet)
        tryVerify(() => sheetAcks(core).length === 1, 5000)
        const ack = sheetAcks(core)[0]
        verify(core.respond(ack.id, lostAnswer()))
        tryVerify(() => stateReads(core).length === 1, 2000)
        verify(core.respond(stateReads(core)[0].id, {status: "ok", state: "undoing", reason: "drive_away"}))
        const away = "Plug Blue drive back in so LILITH can tell whether it was added. Keep this sheet until then."
        tryVerify(() => s.noteLine.visible, 2000)
        compare(s.noteLine.text, away)
        verify(shows(s, away))
        verify(!s.lost && panel.sheetPending, "the sheet and the hold stay")
        tryVerify(() => stateReads(core).length === 2, 4000, "read again")
        verify(core.respond(stateReads(core)[1].id, {status: "ok", state: "undoing", reason: "unreadable"}))
        const unreadable = "LILITH can't read Blue drive right now, so it can't tell yet whether it was added. "
                           + "Keep this sheet until it can."
        tryVerify(() => s.noteLine.text === unreadable, 2000)
        verify(s.noteLine.visible)
        tryVerify(() => stateReads(core).length === 3, 4000, "read again")
        verify(core.respond(stateReads(core)[2].id, {status: "ok", state: "waiting"}))
        tryVerify(() => !s.noteLine.visible, 2000, "no reason, not slow yet: no line")
        tryVerify(() => stateReads(core).length === 4, 4000, "read again")
        verify(core.respond(stateReads(core)[3].id, {status: "ok", state: "stood"}))
        tryVerify(() => !panel._ackUnsure, 2000, "the add stood")
        verify(!s.noteLine.visible)
        compare(sentAgain(core, ack), [], "nothing is sent again")
    }

    // The sheet closed (stored) while it isn't known whether its add stood. The reason's
    // line shows under the panel's status instead, the quit hold stays, and an add then undone
    // says so in the banner; the line goes.
    function test_a_sheet_closed_while_undecided_leaves_the_line_in_the_panel() { // spec: OPS-050
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const host = loaded(core, [], {shell: shell})
        const panel = host.panel
        const s = addWithSheet(core, panel, shell, sheet)
        tryVerify(() => sheetAcks(core).length === 1, 5000)
        const ack = sheetAcks(core)[0]
        verify(core.respond(ack.id, lostAnswer()))
        tryVerify(() => stateReads(core).length === 1, 2000)
        s.storedBox.click()
        s.closeButton.click()
        tryVerify(() => panel.sheetLoader.item === null, 2000)
        compare(panel.view, "main")
        verify(!panel.ackNoteText.visible, "no reason yet: no line")
        verify(core.respond(stateReads(core)[0].id, {status: "ok", state: "undoing", reason: "drive_away"}))
        const away = "Plug Blue drive back in so LILITH can tell whether it was added. Keep this sheet until then."
        tryVerify(() => panel.ackNoteText.visible, 2000)
        compare(panel.ackNoteText.text, away)
        verify(shows(panel, away))
        verify(panel.sheetPending, "the hold stays")
        verify(!panel.banner.visible)
        tryVerify(() => stateReads(core).length === 2, 4000, "read again")
        verify(core.respond(stateReads(core)[1].id, {status: "ok", state: "undone"}))
        const lost = "LILITH didn't hear back in time, so Blue drive wasn't added. Add it again."
        tryVerify(() => panel.banner.visible, 2000)
        compare(panel.banner.text, lost)
        verify(!panel.ackNoteText.visible, "the line goes")
        verify(!panel.sheetPending)
        compare(sentAgain(core, ack), [], "nothing is sent again")
    }

    function test_print_and_save_take_the_sheets_exact_words() { // spec: OPS-050
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const out = makeSheetOut()
        const host = loaded(core, [], {shell: shell, sheetOut: out})
        const panel = host.panel
        const s = addWithSheet(core, panel, shell, sheet)
        verify(s.printButton.enabled && s.saveButton.enabled)
        // Print: the sheet's words, owned by the panel's window.
        s.printButton.click()
        compare(out.printed.length, 1)
        compare(out.printed[0].text, sheet)
        verify(out.printed[0].window === host, "the panel's window owns the dialog")
        verify(!s.outcomeText.visible)
        out.ok = false
        s.printButton.click()
        compare(s.outcomeText.text, "Nothing was printed.")
        // Save: the dialog asks for a text file, suggesting the panel's name; a cancel writes nothing.
        out.ok = true
        s.saveButton.click()
        verify(!s.outcomeText.visible, "a new try clears the last word")
        tryVerify(() => s.saveDialog.item !== null, 5000, "the dialog is made")
        const dialog = s.saveDialog.item
        compare(dialog.fileMode, FileDialog.SaveFile)
        compare(dialog.nameFilters, ["Text (*.txt)"])
        compare(dialog.defaultSuffix, "txt")
        verify(decodeURIComponent(String(dialog.selectedFile)).endsWith("/LILITH recovery sheet.txt"),
               "it suggests the panel's name")
        dialog.reject()
        wait(50)
        compare(out.written, [], "a cancel writes nothing")
        // What the dialog accepts is written with the sheet's words.
        s.saveButton.click()
        tryVerify(() => dialog.visible, 5000, "the dialog again")
        // Accepted as it stands (the fake writes nothing): the file it names gets the sheet's words.
        const chosen = String(dialog.selectedFile)
        dialog.accept()
        tryCompare(out.written, "length", 1)
        verify(out.written[0].url === chosen, "the file the dialog gave")
        compare(out.written[0].text, sheet)
        verify(!s.outcomeText.visible)
        out.ok = false
        s.saveTo("file:///X:/kept/sheet.txt")
        compare(s.outcomeText.text, "The sheet wasn't saved. Pick another folder, then try again.")
        compare(s.outcomeText.textFormat, Text.PlainText)
        // "I have stored this" still decides.
        verify(!s.closeButton.enabled)
        s.close()
        compare(panel.view, "sheet")
        s.storedBox.click()
        s.closeButton.click()
        tryVerify(() => panel.sheetLoader.item === null, 2000)
        compare(walk.report(panel), [])
    }

    // The panel's own SheetOut is the real one, and the window it hands print() converts to a window
    // handle. Print itself stops here: past the handle it opens the system's dialog, which offscreen
    // has no window to own.
    function test_the_panel_takes_the_real_sheet_out() { // spec: OPS-050
        const host = createTemporaryObject(realOutComponent, tc, {core: makeCore()})
        const panel = host.panel
        verify(panel.sheetOut === SheetOut, "the panel's default is Lilith.Shim's SheetOut")
        compare(typeof SheetOut.print, "function")
        compare(typeof SheetOut.writeTo, "function")
        compare(Number(SheetOut.ownerOf(null)), 0, "no window, no owner")
        verify(!SheetOut.print("LILITH backup recovery sheet", null), "no window prints nothing, with no dialog")
        verify(panel.Window.window === host)
        verify(Number(SheetOut.ownerOf(panel.Window.window)) !== 0, "the panel's window gives a handle")
    }

    // The real SheetOut's write (print can't run offscreen: its dialog is the system's). The folder's
    // name holds "#" and "%", so the URLs are made as the dialog makes them (QUrl::fromLocalFile).
    function test_sheet_out_writes_the_exact_bytes_and_leaves_no_temporary_file() { // spec: OPS-050
        const dir = TestFiles.newDir("sheet") + "/a #1 %41"
        verify(TestFiles.mkpath(dir))
        const target = dir + "/sheet.txt"
        verify(TestFiles.write(target, "an older file"))
        const text = "LILITH backup recovery sheet\nPassword: ABCD EFGH\r\nLast line \u00e9"
        const url = TestFiles.fileUrl(target)
        verify(String(url).indexOf("%23") > 0 && String(url).indexOf("%25") > 0, "the '#' and the '%' are escaped")
        verify(SheetOut.writeTo(url, text))
        const expected = "LILITH backup recovery sheet\r\nPassword: ABCD EFGH\r\nLast line \u00e9"
        compare(TestFiles.read(target), expected, "UTF-8 with CRLF line ends, no BOM, replacing the older file")
        compare(TestFiles.size(target), expected.length + 1, "the bytes: one character takes two")
        compare(TestFiles.list(dir), ["sheet.txt"], "no temporary file is left")
        // A folder that isn't there, a folder in the target's place, and no local file: false.
        verify(!SheetOut.writeTo(TestFiles.fileUrl(dir + "/missing/sheet.txt"), text))
        verify(TestFiles.mkpath(dir + "/taken.txt"))
        verify(!SheetOut.writeTo(TestFiles.fileUrl(dir + "/taken.txt"), text))
        verify(!SheetOut.writeTo("https://example.invalid/sheet.txt", text))
        compare(TestFiles.list(dir), ["sheet.txt"], "a failed write leaves nothing")
        compare(TestFiles.read(target), expected, "and changes nothing")
    }

    function test_an_add_with_the_password_already_made_shows_no_sheet() { // spec: OPS-050
        const core = makeCore()
        const panel = loaded(core, [backedUp(blue, "Blue drive")]).panel
        openAdd(core, panel, [Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000002}", "Y:\\", "Spare", 1073741824, null)])
        panel.addDrive.candidateRepeater.itemAt(0).pickButton.click()
        panel.addDrive.addButton.click()
        const call = nextCall(core, isTool("backup.destination_add"))
        verify(core.respond(call.id, Shapes.pendingConfirmation("cf_00000000000000c2", "rt_c2")))
        verify(core.respond(call.id, Shapes.backupAdded(Shapes.backupRecord("dst_0000000b", "Spare", "6a2f",
                                                                             "{aaaaaaaa-0000-0000-0000-000000000002}"))))
        tryCompare(panel, "view", "main")
        verify(panel.sheetLoader.item === null)
        nextCall(core, isTool("backup.status"))
    }

    // --- A running backup -----------------------------------------------------------------------

    function test_a_running_backups_phases() { // spec: OPS-084, OPS-074, APP-133
        const core = makeCore()
        const panel = loaded(core, [backedUp(blue, "Blue drive")]).panel
        const dest = [backedUp(blue, "Blue drive")]
        verify(panel.backUpButton.enabled)
        panel.backUpButton.click()
        const run = nextCall(core, isTool("backup.run"))
        compare(run.args, {}, "every destination")
        verify(!panel.backUpButton.enabled, "one run at a time")
        const job = "job_000000000001"
        answered[run.id] = true
        core.respond(run.id, Shapes.backupJobSubmitted(Shapes.job(job, "queued", {kind: "backup.run", lane: "cpu"})))
        tryCompare(core, "subscribed", ["backups", "job:" + job])
        const step = (phase, percentRead, words) => {
            core.emit("backups", "event", Shapes.backupChanged("running", "Backing up…", blue, phase, job))
            answerStatus(core, "running", "Backing up…", dest, {destination: blue, phase: phase, percent: percentRead})
            tryCompare(panel.runningLine, "text", words)
            verify(panel.runningLine.visible)
        }
        step("staging", null, "Backing up: Getting ready")
        core.emit("job:" + job, "event", Shapes.jobProgress(30, 100))
        tryCompare(panel.runningLine, "text", "Backing up: Getting ready 30%")
        step("backup", null, "Backing up: Backing up files")
        core.emit("job:" + job, "event", Shapes.jobProgress(42, 100))
        tryCompare(panel.runningLine, "text", "Backing up: Backing up files 42%")
        step("second pass", 7, "Backing up: Catching files that changed 7%")
        step("check", null, "Backing up: Checking the backups")
        step("retention", null, "Backing up: Removing old backups")
        verify(!panel.backUpButton.enabled)
        // The end.
        core.emit("backups", "event", Shapes.backupChanged("ok", "Backed up just now", blue, null, job))
        answerStatus(core, "ok", "Backed up just now", dest)
        tryCompare(panel.statusText, "text", "Backed up just now")
        verify(!panel.runningLine.visible)
        compare(core.subscriberCount("job:" + job), 0, "the job is no longer followed")
        verify(panel.backUpButton.enabled)
    }

    // While a run reports progress only its running line shows, not the core's status line too (whose
    // percent moves only when the status is read again); after the run, the status line is back.
    function test_a_running_backup_shows_one_percent() { // spec: OPS-084, APP-133, APP-134
        const core = makeCore()
        const panel = loaded(core, [backedUp(blue, "Blue drive")]).panel
        const dest = [backedUp(blue, "Blue drive")]
        const job = "job_000000000001"
        verify(panel.statusText.visible)
        core.emit("backups", "event", Shapes.backupChanged("running", "Backing up…", blue, "backup", job))
        answerStatus(core, "running", "Backing up… 7%", dest, {destination: blue, phase: "backup", percent: 7})
        tryCompare(panel.runningLine, "text", "Backing up: Backing up files 7%")
        tryCompare(core, "subscribed", ["backups", "job:" + job])
        core.emit("job:" + job, "event", Shapes.jobProgress(42, 100))
        tryCompare(panel.runningLine, "text", "Backing up: Backing up files 42%")
        verify(panel.runningLine.visible)
        verify(!panel.statusText.visible, "the core's line is hidden while the run shows its own")
        verify(!shows(panel, "Backing up… 7%"), texts(panel).join(" | "))
        core.emit("backups", "event", Shapes.backupChanged("ok", "Backed up just now", blue, null, job))
        answerStatus(core, "ok", "Backed up just now", dest)
        tryCompare(panel.statusText, "visible", true)
        compare(panel.statusText.text, "Backed up just now")
        verify(!panel.runningLine.visible)
    }

    function test_a_run_started_elsewhere_shows_its_phase() { // spec: OPS-084, OPS-078
        const core = makeCore()
        const host = makeHost(core)
        answerStatus(core, "running", "Backing up… 12%", [backedUp(blue, "Blue drive")],
                     {destination: blue, phase: "second pass", percent: 12})
        tryCompare(host.panel.runningLine, "text", "Backing up: Catching files that changed 12%")
    }

    function test_a_refused_run_says_why() { // spec: OPS-084
        const core = makeCore()
        const panel = loaded(core, [backedUp(blue, "Blue drive")]).panel
        panel.backUpButton.click()
        answer(core, isTool("backup.run"), Shapes.backupBusy())
        tryVerify(() => panel.banner.visible, 2000)
        compare(panel.banner.text, "A backup is already running. Wait for it to finish.")
        verify(panel.backUpButton.enabled)
    }

    // --- Restore --------------------------------------------------------------------------------

    function test_a_restores_refusals_and_result_in_words() { // spec: OPS-087, OPS-075
        const core = makeCore()
        const opener = openerComponent.createObject(tc)
        const panel = loaded(core, [backedUp(blue, "Blue drive")], {opener: opener}).panel
        const rows = [Shapes.backupRow("aaaaaaaa11111111", isoAgo(hour), "ws_0123456789abcdef"),
                      Shapes.backupRow("bbbbbbbb22222222", "2025-06-01T01:00:00Z", "ws_0123456789abcdef")]
        openRestore(core, panel, rows)
        const r = panel.restoreView
        verify(shows(r, "Restore from a backup"))
        compare(r.fromBox.currentText, "Blue drive")
        compare(r.backupBox.currentText, backupName(rows[0].time))
        compare(r.whatBox.count, 4)
        compare(r.whatBox.currentText, "The whole workspace")
        verify(shows(r, "Pick an empty folder outside the workspace. Nothing in your workspace changes."))
        verify(!r.refField.visible, "the whole workspace names nothing")
        verify(!r.restoreButton.enabled, "no folder yet")
        r.intoField.text = "X:\\restored"
        verify(r.restoreButton.enabled)
        // Each refusal in the core's words.
        for (const which of ["notEmpty", "inside", "notAFolder", "synced", "noRoom", "gone", "notHeld", "busy"]) {
            r.restoreButton.click()
            const call = nextCall(core, isTool("backup.restore"))
            compare(call.args, {destination: blue, backup_id: "aaaaaaaa11111111", what: {kind: "workspace"},
                                to: "X:\\restored"})
            answered[call.id] = true
            core.respond(call.id, Shapes.restoreRefusal(which))
            tryCompare(r.problemText, "text", Shapes.restoreRefusals[which][1])
            compare(r.problemText.textFormat, Text.PlainText)
            verify(r.restoreButton.enabled, which + ": it can be tried again")
        }
        // A file, from the older backup.
        r.backupBox.currentIndex = 1
        r.whatBox.currentIndex = 3
        verify(r.refField.visible)
        compare(r.refField.Accessible.name, "File")
        verify(!r.restoreButton.enabled, "the file isn't named yet")
        r.refField.text = "projects/sketchbook/a.png"
        r.restoreButton.click()
        const call = nextCall(core, isTool("backup.restore"))
        compare(call.args, {destination: blue, backup_id: "bbbbbbbb22222222",
                            what: {kind: "file", path: "projects/sketchbook/a.png"}, to: "X:\\restored"})
        compare(r.problemText.text, "", "the last refusal is gone")
        const job = "job_000000000002"
        const summary = Shapes.job(job, "queued", {kind: "backup.restore", lane: "cpu"})
        answered[call.id] = true
        core.respond(call.id, Shapes.backupJobSubmitted(summary))
        tryCompare(r.progressText, "text", "Restoring: Restoring files")
        verify(!r.restoreButton.enabled, "one restore at a time")
        const wait1 = nextCall(core, isTool("job.wait"))
        compare(wait1.args, {job_id: job, timeout_s: 90})
        core.emit("job:" + job, "event", Shapes.jobStatusEvent(Object.assign({}, summary, {status: "running", phase: "verify"})))
        tryCompare(r.progressText, "text", "Restoring: Checking restored files")
        core.emit("job:" + job, "event", Shapes.jobProgress(1, 2))
        tryCompare(r.progressText, "text", "Restoring: Checking restored files 50%")
        // Not done yet: it waits again.
        answered[wait1.id] = true
        core.respond(wait1.id, Shapes.jobWaited(Object.assign({}, summary, {status: "running"}), false))
        const wait2 = nextCall(core, isTool("job.wait"))
        answered[wait2.id] = true
        core.respond(wait2.id, Shapes.jobWaited(Object.assign({}, summary, {status: "succeeded", result: {
            structured: Shapes.backupRestored("X:\\restored", {outcome: "partial", files: 3, bytes: 2048, verified: 2,
                                                         mismatched: ["workspace/projects/sketchbook/a.png"]}),
            artifacts: []}}), true))
        tryVerify(() => shows(r, "Restored 3 files (2 KiB) into X:\\restored."), 2000, texts(r).join(" | "))
        verify(!r.progressText.visible)
        verify(shows(r, "2 sealed files match their records."))
        verify(shows(r, "1 file doesn't match its record:"))
        compare(r.mismatchRepeater.count, 1)
        compare(r.mismatchRepeater.itemAt(0).text, "workspace/projects/sketchbook/a.png")
        verify(shows(r, "To bring something back, add it through the Inbox or Save to project."))
        compare(core.subscriberCount("job:" + job), 0, "the job is no longer followed")
        verify(r.openFolderButton.visible)
        r.openFolderButton.click()
        compare(opener.urls, ["file:///X:/restored"])
    }

    function test_a_whole_workspace_restore_in_the_singular_and_a_failed_one() { // spec: OPS-087
        const core = makeCore()
        const panel = loaded(core, [backedUp(blue, "Blue drive")]).panel
        openRestore(core, panel, [Shapes.backupRow("aaaaaaaa11111111", isoAgo(hour), "ws_0123456789abcdef")])
        const r = panel.restoreView
        r.intoField.text = "X:\\whole"
        const run = (job, waited) => {
            r.restoreButton.click()
            const call = nextCall(core, isTool("backup.restore"))
            const summary = Shapes.job(job, "queued", {kind: "backup.restore", lane: "cpu"})
            answered[call.id] = true
            core.respond(call.id, Shapes.backupJobSubmitted(summary))
            const w = nextCall(core, isTool("job.wait"))
            answered[w.id] = true
            core.respond(w.id, Shapes.jobWaited(Object.assign({}, summary, waited), true))
        }
        run("job_000000000003", {status: "succeeded", result: {
            structured: Shapes.backupRestored("X:\\whole", {files: 1, bytes: 512, verified: 1, overlay: true}), artifacts: []}})
        tryVerify(() => shows(r, "Restored 1 file (512 B) into X:\\whole."), 2000, texts(r).join(" | "))
        verify(shows(r, "1 sealed file matches its record."))
        verify(!shows(r, "match its record:") && !shows(r, "match their records:"), "nothing mismatched")
        verify(shows(r, "To use it, open the folder workspace in it as a workspace."))
        // A restore whose overlay failed ends in its words.
        const why = "The restored local data couldn't be put in place: a copy failed: access denied"
        run("job_000000000004", {status: "failed", error: Shapes.errorBody("store.io", why)})
        tryCompare(r.problemText, "text", why)
        verify(!r.openFolderButton.visible)
        verify(!r.problemDetails.visible, "no detail, no Details")
        // A restore the backup tool failed: its plain line, and restic's text under Details.
        const tool = "The backup tool stopped with an error. Details below."
        const failed = Shapes.errorBody("backup.tool", tool)
        failed.detail = {text: "Fatal: it broke", untrusted: true}
        run("job_000000000005", {status: "failed", error: failed})
        tryCompare(r.problemText, "text", tool)
        verify(r.problemDetails.visible)
        verify(!r.problemDetails.expanded, "collapsed")
        compare(r.problemDetails.detailText, "Fatal: it broke")
    }

    // restic's own text, an error's or a run's `detail`, is never in a line: a card shows
    // it under its lines, and the banner under the problem it says, in a "Details" section,
    // collapsed till opened. With none, there is no such section.
    function test_a_backup_tools_detail_is_collapsed_under_its_line() { // spec: OPS-076, APP-133
        const line = "Some backup data on Grey drive is damaged. Details below."
        const destinations = [
            backedUp("dst_00000001", "Grey drive", {last_run: Shapes.backupLastRun(isoAgo(hour), "ok", {
                code: "backup.tool", message: line, detail: "Fatal: repository contains errors",
                failed_step: "check"})}),
            backedUp("dst_00000002", "Blue drive"),
        ]
        const core = makeCore()
        const panel = loaded(core, destinations).panel
        tryCompare(panel.cardRepeater, "count", 2)
        const card = panel.cardRepeater.itemAt(0)
        verify(cardLines(card).every(l => l.indexOf("repository contains errors") < 0), "not in a line")
        verify(card.runDetails.visible)
        compare(card.runDetails.title, "Details")
        compare(card.runDetails.detailText, "Fatal: repository contains errors")
        verify(!card.runDetails.expanded, "collapsed")
        // A click lands where the header is laid out: wait till the window's layout is done.
        verify(waitForPolish(card.Window.window), "laid out")
        tryVerify(() => card.runDetails.header.width > 0 && card.runDetails.header.height > 0,
                  2000, "sized")
        mouseClick(card.runDetails.header)
        tryVerify(() => card.runDetails.expanded, 2000, "opened")
        verify(!panel.cardRepeater.itemAt(1).runDetails.visible, "none without a detail")
        // A refusal with a detail: under the banner, collapsed; one without: none.
        panel.backUpButton.click()
        const refused = Shapes.refusal("backup.tool", "The backup tool stopped with an error. Details below.")
        refused.error.detail = {text: "Fatal: it broke", untrusted: true}
        answer(core, isTool("backup.run"), refused)
        tryVerify(() => panel.banner.visible, 2000)
        verify(panel.bannerDetails.visible)
        verify(!panel.bannerDetails.expanded)
        compare(panel.bannerDetails.detailText, "Fatal: it broke")
        panel.banner.close()
        verify(!panel.bannerDetails.visible, "gone with the banner")
        panel.backUpButton.click()
        answer(core, isTool("backup.run"), Shapes.refusal("backup.busy", "A backup is already running."))
        tryVerify(() => panel.banner.visible, 2000)
        verify(!panel.bannerDetails.visible, "none without a detail")
    }

    // Diagnostics' "Restore from backup" opens Restore with the file filled in, or the whole
    // workspace for a database; the backups are read as when Restore is opened.
    function test_restore_from_backup_opens_restore_with_the_file() { // spec: OPS-109, OPS-087
        const core = makeCore()
        const panel = loaded(core, [backedUp(blue, "Blue drive")]).panel
        const rows = [Shapes.backupRow("aaaaaaaa11111111", isoAgo(hour), "ws_0123456789abcdef")]
        const path = "projects/sketchbook/assets/prop_signal_lamp/v1.0.0/notes.txt"
        panel.showRestore({kind: "file", path: path}, true)
        compare(panel.view, "restore")
        answer(core, isTool("backup.list"), Shapes.backupList(blue, rows))
        const r = panel.restoreView
        tryCompare(r.backupBox, "count", 1)
        compare(r.whatBox.currentText, "A file")
        compare(r.refField.text, path)
        r.intoField.text = "X:\\restored"
        r.restoreButton.click()
        const call = nextCall(core, isTool("backup.restore"))
        compare(call.args.what, {kind: "file", path: path})
        answered[call.id] = true
        core.respond(call.id, Shapes.restoreRefusal("busy"))
        tryCompare(r.problemText, "text", Shapes.restoreRefusals["busy"][1])
        panel.showRestore({kind: "workspace"}, true)
        answer(core, isTool("backup.list"), Shapes.backupList(blue, rows))
        compare(r.whatBox.currentText, "The whole workspace")
        verify(!r.refField.visible)
        compare(r.refField.text, "")
    }

    // "Restore from backup" does nothing while an add awaits its confirmation or the recovery
    // sheet is open: neither may be left for Restore.
    function test_restore_from_backup_waits_for_the_add_and_its_sheet() { // spec: OPS-109, OPS-087
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = loaded(core, [], {shell: shell}).panel
        const path = "projects/sketchbook/assets/prop_signal_lamp/v1.0.0/notes.txt"
        openAdd(core, panel, [Shapes.backupCandidate(guidA, "X:\\", "Blue drive", 500 * 1073741824, null)])
        const drive = panel.addDrive
        drive.candidateRepeater.itemAt(0).pickButton.click()
        drive.nameField.text = "Blue drive"
        drive.addButton.click()
        const call = nextCall(core, isTool("backup.destination_add"))
        verify(core.respond(call.id, Shapes.pendingConfirmation("cf_00000000000000c1", "rt_c1")))
        tryVerify(() => panel.sheetAwaited, 5000)
        panel.showRestore({kind: "file", path: path}, true)
        compare(panel.view, "add", "the add awaiting its confirmation stays")
        verify(core.respond(call.id, Shapes.backupAdded(Shapes.backupRecord(blue, "Blue drive", "5f1e", guidA),
                                                        {password: "unused here", text: "the sheet"})))
        tryCompare(panel, "view", "sheet")
        panel.showRestore({kind: "file", path: path}, true)
        compare(panel.view, "sheet", "the open sheet stays")
        verify(panel.sheetLoader.item, "still open")
    }

    function test_a_list_that_fails_says_why() { // spec: OPS-087
        const core = makeCore()
        const panel = loaded(core, [backedUp(blue, "Blue drive")]).panel
        panel.restoreButton.click()
        answer(core, isTool("backup.list"), Shapes.refusal("backup.destination_missing", "The backup drive isn't connected."))
        tryVerify(() => shows(panel.restoreView, "The backup drive isn't connected."), 2000)
        verify(!panel.restoreView.restoreButton.enabled)
        panel.restoreView.backButton.click()
        compare(panel.view, "main")
    }

    // --- Slow calls -----------------------------------------------------------------------------

    // A call's answer as the bridge would deliver it, even after the app stopped waiting for it.
    function deliverLate(core, id, outcome) {
        const rest = Object.assign({}, outcome)
        delete rest.status
        core.callFinished(id, JSON.stringify(rest))
    }

    // A slow wait (SlowWait) shows only once `slowAfter` has passed: held at a minute it doesn't,
    // and made short it does, with its line and its button ("" for none).
    function becomesSlow(panel, wait, action) {
        waitForPolish(wait)
        verify(!wait.visible, "not slow yet")
        panel.slowAfter = 1
        tryVerify(() => wait.visible, 2000, "the slow line")
        compare(wait.line.text, "This is taking longer than usual.")
        if (action === "") {
            verify(!wait.button.visible, "no button of its own")
            return
        }
        compare(wait.button.text, action)
        compare(wait.button.Accessible.name, action)
        tryVerify(() => wait.button.width > 0 && wait.button.height > 0, 2000)
    }

    // The backups' read: after 15 s "Stop waiting", which drops it and says so with "Try again";
    // its late answer shows nothing, "Try again" reads them again and its answer fills the list,
    // and a read made again shows only its own answer, never an older read's.
    function test_a_slow_list_of_backups_can_stop_being_waited_on() { // spec: OPS-087
        const core = makeCore()
        const panel = loaded(core, [backedUp(blue, "Blue drive")]).panel
        const r = panel.restoreView
        panel.slowAfter = 60000
        panel.restoreButton.click()
        const first = nextCall(core, isTool("backup.list"))
        answered[first.id] = true
        verify(r.listing)
        becomesSlow(panel, r.listWait, "Stop waiting")
        r.listWait.button.click()
        verify(!r.listWait.visible, "no longer waited on")
        verify(!r.listing)
        verify(core.cancelled.indexOf(first.id) >= 0, "the read is dropped")
        waitForPolish(r)
        verify(r.listStoppedText.visible && r.tryAgainButton.visible, "stopped, said with Try again")
        compare(r.listStoppedText.text, "LILITH stopped waiting for the list of backups.")
        compare(r.listStoppedText.textFormat, Text.PlainText)
        compare(r.tryAgainButton.text, "Try again")
        compare(r.tryAgainButton.Accessible.name, "Try again")
        const old = [Shapes.backupRow("aaaaaaaa11111111", isoAgo(hour), "ws_0123456789abcdef")]
        deliverLate(core, first.id, Shapes.backupList(blue, old))
        wait(0)
        compare(r.backups, null, "a late answer is ignored")
        compare(r.backupBox.count, 0)
        verify(!r.restoreButton.enabled)
        verify(r.listStoppedText.visible, "still stopped")
        // Try again: a new read; the old read's late answer is still ignored, the new one fills
        // the list and the line goes.
        panel.slowAfter = 60000
        r.tryAgainButton.click()
        verify(!r.listStoppedText.visible && !r.tryAgainButton.visible, "reading again")
        verify(r.listing)
        const again = nextCall(core, isTool("backup.list"))
        verify(again.id !== first.id)
        compare(again.args, {destination: blue})
        deliverLate(core, first.id, Shapes.backupList(blue, old))
        wait(0)
        compare(r.backups, null, "the old read's answer is still ignored")
        const fresh = [Shapes.backupRow("cccccccc33333333", isoAgo(3 * hour), "ws_0123456789abcdef")]
        answer(core, c => c.id === again.id, Shapes.backupList(blue, fresh))
        tryCompare(r.backupBox, "count", 1)
        compare(r.backups[0].id, "cccccccc33333333")
        verify(!r.listStoppedText.visible && !r.listWait.visible)
        // Read again: a read still out when the view opens again is dropped too.
        r.backButton.click()
        panel.slowAfter = 60000
        panel.restoreButton.click()
        const second = nextCall(core, isTool("backup.list"))
        answered[second.id] = true
        r.backButton.click()
        panel.restoreButton.click()
        verify(core.cancelled.indexOf(second.id) >= 0, "the older read is dropped")
        const rows = [Shapes.backupRow("bbbbbbbb22222222", isoAgo(2 * hour), "ws_0123456789abcdef")]
        answer(core, isTool("backup.list"), Shapes.backupList(blue, rows))
        tryCompare(r.backupBox, "count", 1)
        deliverLate(core, second.id, Shapes.backupList(blue, old))
        wait(0)
        compare(r.backups.length, 1)
        compare(r.backups[0].id, "bbbbbbbb22222222", "only the newest read's answer shows")
        verify(!r.listWait.visible)
    }

    // A restore's call before it answers with its job: after 15 s "Stop waiting", which drops it
    // and says where a restore that starts anyway shows; its late answer starts nothing here.
    function test_a_slow_restore_can_stop_being_waited_on() { // spec: OPS-087
        const core = makeCore()
        const panel = loaded(core, [backedUp(blue, "Blue drive")]).panel
        openRestore(core, panel, [Shapes.backupRow("aaaaaaaa11111111", isoAgo(hour), "ws_0123456789abcdef")])
        const r = panel.restoreView
        r.intoField.text = "X:\\restored"
        panel.slowAfter = 60000
        r.restoreButton.click()
        const call = nextCall(core, isTool("backup.restore"))
        answered[call.id] = true
        verify(r.running)
        verify(!r.intoField.enabled, "the steps wait")
        becomesSlow(panel, r.restoreWait, "Stop waiting")
        r.restoreWait.button.click()
        verify(!r.restoreWait.visible, "no longer waited on")
        verify(!r.running)
        verify(core.cancelled.indexOf(call.id) >= 0, "the call is dropped")
        compare(r.problemText.text,
                "LILITH stopped waiting. If the restore starts after all, it shows in Jobs like any other restore.")
        compare(r.problemText.textFormat, Text.PlainText)
        verify(r.restoreButton.enabled && r.intoField.enabled, "the steps can be used again")
        const job = "job_000000000003"
        deliverLate(core, call.id, Shapes.backupJobSubmitted(Shapes.job(job, "queued", {kind: "backup.restore", lane: "cpu"})))
        wait(0)
        compare(r.jobId, "", "a late answer is ignored")
        verify(!r.progressText.visible)
        compare(core.calls.filter(c => c.name === "job.wait").length, 0, "its job isn't waited on here")
        compare(core.subscriberCount("job:" + job), 0)
    }

    // An add past its confirmation: after 15 s the slow line, with no button of its own and never a
    // stop: "Back", there all along, is the way out. Gone back, the add goes on and the quit stays
    // held; its answer still shows the recovery sheet, which is acknowledged once drawn.
    function test_a_slow_add_can_be_left_and_still_shows_its_sheet() { // spec: OPS-050, OPS-084
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = loaded(core, [], {shell: shell}).panel
        openAdd(core, panel, [Shapes.backupCandidate(guidA, "X:\\", "Blue drive", 500 * 1073741824, null)])
        const drive = panel.addDrive
        drive.candidateRepeater.itemAt(0).pickButton.click()
        drive.nameField.text = "Blue drive"
        panel.slowAfter = 1
        drive.addButton.click()
        const call = nextCall(core, isTool("backup.destination_add"))
        answered[call.id] = true
        verify(core.respond(call.id, Shapes.pendingConfirmation("cf_00000000000000c1", "rt_c1")))
        compare(drive.addingLine.text, "Waiting for your answer in Confirmations.")
        verify(!drive.addWait.waiting, "the owner's answer is awaited, not the core")
        waitForPolish(drive)
        verify(!drive.addWait.visible)
        panel.slowAfter = 60000
        core.emit("confirmations", "event", Shapes.confirmationEvent("answered",
            Shapes.confirmation("cf_00000000000000c1", "backup.destination_add", "2026-12-07T00:00:00Z", {state: "approved"})))
        tryCompare(drive.addingLine, "text", "Adding Blue drive\u2026")
        verify(drive.addWait.waiting, "now the core is awaited")
        becomesSlow(panel, drive.addWait, "")
        verify(!texts(drive).some(t => t.indexOf("Stop") >= 0), "an add is never stopped")
        verify(drive.backButton.visible && drive.backButton.enabled, "Back is the way out")
        drive.backButton.click()
        compare(panel.view, "main", "gone back")
        verify(panel.sheetPending, "the quit stays held while the add is out")
        compare(core.cancelled.indexOf(call.id), -1, "the add goes on")
        verify(core.respond(call.id, Shapes.backupAdded(Shapes.backupRecord(blue, "Blue drive", "5f1e", guidA),
                                                        {password: "unused here", text: sheet})))
        tryCompare(panel, "view", "sheet")
        verify(panel.sheetLoader.item, "the sheet")
        compare(panel.sheetLoader.item.sheetText.text, sheet)
        tryVerify(() => sheetAcks(core).length === 1, 5000, "acknowledged once drawn")
        compare(sheetAcks(core)[0].args, {destination: blue})
        verify(!drive.addWait.visible)
    }

    // --- The keyboard and accessible names (APP-156) --------------------------------------------

    // Tab from `start` until the focus comes round again: the items it reached.
    function tabRound(host, start) {
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        start.forceActiveFocus(Qt.TabFocusReason)
        const reached = [start]
        for (let n = 0; n < 80; ++n) {
            keyClick(Qt.Key_Tab)
            const f = host.activeFocusItem
            if (reached.indexOf(f) >= 0)
                break
            reached.push(f)
        }
        return reached
    }

    function reaches(host, start, controls) {
        const reached = tabRound(host, start)
        for (const c of controls)
            verify(reached.indexOf(c) >= 0, "Tab reaches " + (c.Accessible.name || String(c)))
        for (const c of controls)
            verify(String(c.Accessible.name).trim() !== "", "a name: " + String(c))
    }

    function test_every_control_is_reached_and_named() { // spec: APP-156
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const partial = backedUp(blue, "Blue drive", {last_run: Shapes.backupLastRun(isoAgo(hour), "partial", {
            partial_count: 1, files_unread: ["<workspace>/a.png"], message: "Partial backup: 1 file could not be read",
            code: "backup.partial"})})
        const host = loaded(core, [partial], {shell: shell})
        const panel = host.panel
        tryCompare(panel.cardRepeater, "count", 1)
        const card = panel.cardRepeater.itemAt(0)
        card.filesButton.click()
        compare(walk.report(panel), [], "the main view")
        verify(walk.interactiveCount(panel) >= 6)
        reaches(host, panel.scroller, [panel.backUpButton, panel.addButton, panel.restoreButton, card.filesButton,
                                       card.removeButton])
        compare(panel.backUpButton.Accessible.name, "Back up now")
        compare(panel.restoreButton.Accessible.name, "Restore…")
        // Enter presses a button.
        panel.addButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        compare(panel.view, "add")
        answer(core, isTool("backup.destinations"), Shapes.backupDestinations([], [
            Shapes.backupCandidate(guidA, "X:\\", "Spare", 1073741824, null),
            Shapes.backupCandidate("{aaaaaaaa-0000-0000-0000-000000000002}", "Y:\\", "", 1, "no_room")]))
        const drive = panel.addDrive
        tryCompare(drive.candidateRepeater, "count", 2)
        tryVerify(() => drive.backButton.activeFocus, 2000, "the view takes the keyboard")
        drive.candidateRepeater.itemAt(0).pickButton.click()
        compare(walk.report(panel), [], "the add view")
        reaches(host, panel.scroller, [drive.candidateRepeater.itemAt(0).pickButton, drive.nameField, drive.addButton,
                                       drive.backButton])
        drive.backButton.click()
        panel.restoreButton.click()
        answer(core, isTool("backup.list"), Shapes.backupList(blue, [Shapes.backupRow("aaaaaaaa11111111", isoAgo(hour),
                                                                                      "ws_0123456789abcdef")]))
        const r = panel.restoreView
        tryCompare(r.backupBox, "count", 1)
        r.whatBox.currentIndex = 1
        r.refField.text = "sketchbook"
        r.intoField.text = "X:\\restored"
        compare(walk.report(panel), [], "the restore view")
        reaches(host, panel.scroller, [r.fromBox, r.backupBox, r.whatBox, r.refField, r.intoField, r.chooseButton,
                                       r.restoreButton, r.backButton])
        compare([r.fromBox.Accessible.name, r.backupBox.Accessible.name, r.whatBox.Accessible.name,
                 r.refField.Accessible.name, r.intoField.Accessible.name],
                ["From", "Backup", "What", "Project", "Into"])
        r.backButton.click()
        // The sheet.
        panel.addButton.click()
        const s = addWithSheet(core, panel, shell, sheet)
        tryVerify(() => s.storedBox.activeFocus, 2000, "the sheet takes the keyboard")
        compare(walk.report(panel), [], "the sheet")
        reaches(host, panel.scroller, [s.storedBox])
        s.storedBox.click()
        compare(walk.report(panel), [], "the sheet, checked")
        reaches(host, panel.scroller, [s.storedBox, s.closeButton])
    }

    function test_print_and_save_are_reached_and_named() { // spec: APP-156, OPS-050
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const host = loaded(core, [], {shell: shell, sheetOut: makeSheetOut()})
        const panel = host.panel
        const s = addWithSheet(core, panel, shell, sheet)
        verify(s.printButton.enabled && s.saveButton.enabled)
        tryVerify(() => s.printButton.activeFocus, 2000, "the sheet takes the keyboard, on Print")
        compare(walk.report(panel), [], "the sheet, with Print and Save")
        reaches(host, panel.scroller, [s.printButton, s.saveButton, s.storedBox])
        compare([s.printButton.Accessible.name, s.saveButton.Accessible.name, s.storedBox.Accessible.name],
                ["Print", "Save as a file", "I have stored this"])
        s.storedBox.click()
        s.closeButton.click()
        tryVerify(() => panel.sheetLoader.item === null, 2000)
    }

    // --- Labels from outside --------------------------------------------------------------------

    function test_hostile_labels_are_plain_text() { // spec: OPS-084, P4a-R8
        const before = TestFiles.networkRequests()
        const markup = '<b>x</b><img src="http://127.0.0.1:9/f.png">'
        const override = "Blue\u202Edrive"
        const core = makeCore()
        const panel = loaded(core, [backedUp(blue, markup + override, {last_run: Shapes.backupLastRun(isoAgo(hour), "partial", {
            partial_count: 1, files_unread: ["<workspace>/" + markup], code: "backup.partial",
            message: "Partial backup: 1 file could not be read"})})]).panel
        tryCompare(panel.cardRepeater, "count", 1)
        const card = panel.cardRepeater.itemAt(0)
        verify(card.title.indexOf(markup) === 0, card.title)
        verify(card.title.indexOf("\u202E") < 0, "no raw override: " + card.title)
        card.filesButton.click()
        compare(card.fileRepeater.itemAt(0).text, "<workspace>/" + markup)
        compare(card.fileRepeater.itemAt(0).textFormat, Text.PlainText)
        // A candidate's label, root and provider.
        openAdd(core, panel, [Shapes.backupCandidate(guidA, "X:\\" + markup, markup, 1024, "synced", markup + override)])
        const row = panel.addDrive.candidateRepeater.itemAt(0)
        compare(row.driveLine.text, markup + " (X:\\" + markup + "), 1 KiB free")
        verify(row.reasonLine.text.indexOf(markup) > 0)
        verify(row.reasonLine.text.indexOf("\u202E") < 0)
        compare(row.driveLine.textFormat, Text.PlainText)
        compare(row.reasonLine.textFormat, Text.PlainText)
        panel.addDrive.backButton.click()
        // A core message with markup.
        panel.backUpButton.click()
        answer(core, isTool("backup.run"), Shapes.refusal("backup.tool", "The backup tool failed: " + markup))
        tryVerify(() => panel.banner.visible, 2000)
        compare(panel.banner.text, "The backup tool failed: " + markup)
        wait(200)
        compare(TestFiles.networkRequests(), before, "markup loads nothing")
    }
}
