// One finding opened (QA-111, QA-113, QA-114), from `diagnostics.finding`: its page inline, its
// known issue, what changed since the last run that worked, its fixes, the fixes run for it with
// Undo, Snooze, Dismiss and Mark as fixed, and its newest occurrences. A new or returned finding is
// marked seen, each time it comes back, once its page shows in the window in front (`inFront`),
// its heading at least, however it was opened: its row, a notification's click or any other link
// (QA-113). That marks it and no more: it stays open and listed.
//
// The fix buttons are the core's: `fixes` in the answer, `fixes_at` for its code and place with the
// running core's labels. Each calls `diagnostics.fix {finding, fix}`; a fix that asks first answers
// with its confirmation, which you answer in the app, and its `fix_ran` says how it went once you
// approved it. A fix that failed says why, with its error's page (ErrorLine). A fix that runs the
// finding's check again is a long call (PDF-R22, keyed by its fix id): with no answer after
// `slowWaitMs` it says so (SlowWaitLine, PDF-R23), and "Stop waiting" lets go of it here, gives the
// buttons back and reads the finding again; the check goes on in the core. Snooze
// (`diagnostics.snooze` for an hour, a day or a week), Dismiss (`diagnostics.dismiss`) and Mark as
// fixed (`diagnostics.mark_fixed`) are offered while it is open, and each says what it did.
// "Make a bundle for this finding" asks the panel (`bundleAsked`) for a bundle made from it
// (QA-120: `diagnostics.bundle` with `finding`), previewed as the panel's export is.
// The last line is the finding's id with "Copy", which puts the id alone on the clipboard, for a
// `Fixes:` trailer (QA-114): the one place an id is shown.
// What a button did is announced (`announced`, as a screen reader hears it). When a button that has
// the keyboard focus goes (Dismiss once it is dismissed, Undo, "Stop waiting"), the page's heading
// takes the focus.
// Messages and values come from outside: shown as untrusted text. No code, raw place or other id
// is shown, but for the operation of a core's fault that has no words, in small print.
// While its fix is being checked, a line says what the good runs so far prove (Words.claimText). A
// finding nothing can test (Words.onlyDismissed) says so, and has no "Mark as fixed". One at a
// place LILITH doesn't look at any more says so and why (Words.notCheckedText): the core offers it no
// fix, so no Undo shows either, its page's "What to do" says how they come back, and Snooze and
// Mark as fixed, which would do nothing, aren't offered.
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "DiagnosticsText.js" as Words

LCard {
    id: root

    required property var core
    property bool active: true
    // The finding to show, or "".
    property string findingId
    // Each workspace's name by its id, for the place.
    property var workspaceNames: ({})
    // The ids of the workspaces the app can make the default now.
    property var workspacesOffered: []

    // Whether the page's heading shows in the window in front, scrolled into view and with nothing
    // over it: the panel's (QA-113).
    property bool inFront: true

    signal showJob(string jobId)
    // Diagnostics holds no such finding: pruned, or an id somebody made up.
    signal unknown()
    // "Make a bundle for this finding": the panel makes its preview.
    signal bundleAsked(string findingId)
    // What a button did was announced.
    signal announced(string text)

    // Whether a bundle can be asked for now (none is being made or previewed): the panel's.
    property bool bundleEnabled: true

    readonly property var answer: detailRead.result && detailRead.result.finding
                                  && String(detailRead.result.finding.id) === findingId ? detailRead.result : null
    readonly property var finding: answer ? answer.finding : null
    readonly property var fixes: answer && answer.fixes ? answer.fixes : []
    readonly property alias read: detailRead
    readonly property alias fixRepeater: fixRepeater
    readonly property alias undoRepeater: undoRepeater
    readonly property alias actionRepeater: actionRepeater
    readonly property alias bundleButton: bundleButton
    readonly property alias fixError: fixError
    readonly property alias idLine: idLine
    readonly property alias copyIdButton: copyIdButton
    readonly property bool findingOpen: !!finding && Words.openStates.indexOf(finding.state) >= 0

    // What the last button did, and its error (an ErrorBody) after `outcomePrefix`, if it failed.
    property string outcome
    property var outcomeError: null
    property string outcomePrefix
    // The fix that asked you first, until its run says how it went (its `fix_ran`).
    property var askedFix: null
    // The confirmation it waits for, while the outcome says so; "" when none.
    property string waitingFor
    readonly property ConfirmationWatch confirmations: ConfirmationWatch {
        core: root.core
        // The answer is in: the line that waited for it goes. A yes runs the fix, and its
        // `fix_ran` says how it went.
        onEnded: (id, state) => {
            if (id !== root.waitingFor)
                return
            root.waitingFor = ""
            root.said("")
        }
    }
    property bool running: false
    property var _seenAsked: ({})
    // The last read of this finding failed: its error, never one of the finding open before.
    property var _readError: null

    // The fixes that run the finding's check, long calls by their id (PDF-R22; the app's runtime
    // keeps the same ids out of the oldest call's 15 s: `LONG_FIXES` in lil-qt's answering.rs, and
    // lil-qt's tests/long_fixes.rs checks the two lists match). Every other fix is quick, timed as
    // any call.
    readonly property var longFixes: ["run_check_again"]
    // The long fix out has waited `slowWaitMs` (CoreCall.SLOW_WAIT_MS; a test sets less).
    property bool slow: false
    property int slowWaitMs: CoreCall.SLOW_WAIT_MS
    readonly property alias slowLine: slowLine
    property var _fixCall: null
    // The number of the button's call this page waits for: it goes up as a call starts and as
    // another finding opens, and a call's handlers act only while its number is current. So a
    // call left behind by leaving a finding (and coming back to it) never says its outcome, shows
    // the slow line, or ends a newer call; it goes on in the core, and its outcome comes as the
    // finding's change.
    property int _call: 0

    // Another finding opened: its buttons are on, and a call still out for the last one says
    // nothing here when it ends.
    onFindingIdChanged: {
        ++_call
        running = false
        slow = false
        _fixCall = null
        said("")
        askedFix = null
        _readError = null
        if (findingId !== "")
            detailRead.request()
    }
    onFindingChanged: markSeen()
    // At the turn's end: a link brings the panel in front before it opens its finding, and the one
    // open until then wasn't shown. A new layout moves the page and the view one after the other, so
    // off and on again within a turn is no change.
    property bool _wasInFront: false
    onInFrontChanged: Qt.callLater(_frontSettled)

    function _frontSettled() {
        if (inFront === _wasInFront)
            return
        _wasInFront = inFront
        markSeen()
    }

    // A mark that couldn't be sent, the core being away, goes once it is back.
    Connections {
        target: root.core
        function onConnectionChanged() {
            if (root.core.connection === "ready")
                root.markSeen()
        }
    }

    // The last item of the page that had the keyboard focus, while the focus has gone nowhere
    // else since; null with `_focusInside` once that item is destroyed.
    property Item _focused: null
    property bool _focusInside: false

    Connections {
        target: root.Window.window
        function onActiveFocusItemChanged() {
            const item = root.Window.window.activeFocusItem
            if (!item)
                return
            for (let i = item; i; i = i.parent) {
                if (i === root) {
                    root._focused = item
                    root._focusInside = true
                    return
                }
            }
            // An item that holds the page is what the focus falls to when its own item goes.
            for (let i = root.parent; i; i = i.parent) {
                if (i === item)
                    return
            }
            root._focused = null
            root._focusInside = false
        }
    }

    // The button that had the keyboard focus may be gone: the page's heading takes it then.
    function _keepFocus() {
        if (!_focusInside || running || !visible || !finding || (_focused && _focused.visible))
            return
        takeFocus()
    }

    // Gives the keyboard focus to the page's heading.
    function takeFocus() {
        const heading = pageSection.visible ? pageSection.header : copyIdButton
        heading.forceActiveFocus(Qt.TabFocusReason)
    }
    onAnswerChanged: Qt.callLater(_keepFocus)
    onRunningChanged: Qt.callLater(_keepFocus)

    // Says what a button did: `text`, or `prefix` and `error` for one that failed.
    function said(text, error, prefix) {
        waitingFor = ""
        outcome = text
        outcomeError = error || null
        outcomePrefix = prefix || ""
        const told = error ? outcomePrefix + Words.errorText(core, error, false) : text
        if (told === "")
            return
        Accessible.announce(told)
        announced(told)
    }

    // Marks a new or returned finding seen: once each time it is new or comes back. A call that
    // failed is sent again by the next read, the next time the page is in front or the core comes
    // back, never over and over by itself.
    function markSeen() {
        if (!inFront || !finding || (finding.state !== "new" && finding.state !== "came_back"))
            return
        const key = finding.id + "|" + finding.state + "|" + finding.last_at
        if (_seenAsked[key])
            return
        _seenAsked[key] = true
        CoreCall.call(core, "diagnostics.seen", {ids: [finding.id]},
                      {owner: root, ok: () => {}, error: () => { delete root._seenAsked[key] }})
    }

    // A fix you approved ran: its `fix_ran` says how it went.
    function approvedRan(data) {
        const fix = askedFix
        if (!fix || data.fix !== fix.id || data.result === "undone")
            return
        askedFix = null
        if (data.result === "done")
            said("Done: " + fix.label + ".")
        else
            said("", data.error || {code: "diagnostics.fix_failed", message: ""}, "\"" + fix.label + "\" didn't work. ")
    }

    // The job the newest occurrence names, or "".
    function occurrenceJob() {
        const occ = answer && answer.occurrences ? answer.occurrences : []
        for (let i = occ.length - 1; i >= 0; --i) {
            if (occ[i].data && occ[i].data.job_id)
                return String(occ[i].data.job_id)
        }
        return ""
    }

    function fixOf(id) {
        return fixes.find(f => f.id === id) || null
    }

    function runFix(fix) {
        const callNo = ++_call
        running = true
        slow = false
        said("")
        askedFix = null
        const handlers = {
            owner: root,
            ok: r => {
                if (root._call !== callNo)
                    return
                root._fixEnded()
                const s = r.structured || {}
                if (s.pending_confirmation) {
                    // Shown until the confirmation ends, whatever the answer.
                    root.askedFix = fix
                    root.said(Words.waitingLine("'" + fix.label + "' runs only if you approve it."))
                    root.waitingFor = String(s.pending_confirmation.confirmation_id)
                    root.confirmations.watch(root.waitingFor)
                } else if (s.result === "done") {
                    root.said("Done: " + fix.label + ".")
                    if (fix.id === "show_job") {
                        const job = root.occurrenceJob()
                        if (job !== "")
                            root.showJob(job)
                    }
                } else {
                    root.said("\"" + fix.label + "\" didn't work.")
                }
                root.detailRead.request()
            },
            error: e => {
                if (root._call !== callNo)
                    return
                root._fixEnded()
                root.said("", e, "\"" + fix.label + "\" didn't run: ")
                root.detailRead.request()
            }
        }
        if (longFixes.indexOf(fix.id) >= 0) {
            handlers.slowAfterMs = slowWaitMs
            handlers.slow = () => {
                if (root._call === callNo)
                    root.slow = true
            }
        }
        _fixCall = CoreCall.call(core, "diagnostics.fix", {finding: findingId, fix: fix.id}, handlers)
    }

    function _fixEnded() {
        _fixCall = null
        running = false
        slow = false
    }

    // "Stop waiting": the check's call is dropped here and the buttons come back; the finding is
    // read again (the check goes on in the core, and its outcome comes as the finding's change).
    function stopWaiting() {
        if (!_fixCall)
            return
        _fixCall.cancel()
        _fixEnded()
        detailRead.request()
    }

    // Snooze, Dismiss and Mark as fixed: `tool` on this finding, `done` saying what it did and
    // `failed` what didn't happen.
    function act(tool, args, done, failed) {
        const callNo = ++_call
        running = true
        said("")
        CoreCall.call(core, tool, Object.assign({id: findingId}, args), {
            owner: root,
            ok: () => {
                if (root._call !== callNo)
                    return
                root.running = false
                root.said(done)
                root.detailRead.request()
            },
            error: e => {
                if (root._call !== callNo)
                    return
                root.running = false
                root.said("", e, failed)
            }
        })
    }

    // Snoozes it for `hours`. A snoozed finding still counts on the status line (Appendix M "The
    // status line" counts `snoozed`, spec line 4970) and waits in Diagnostics behind that count,
    // sending no notification (QA-113, spec line 3361), so that is what the outcome says.
    function snooze(hours) {
        const until = new Date(Date.now() + hours * 3600 * 1000)
        act("diagnostics.snooze", {until: until.toISOString()},
            "Snoozed until " + Words.when(core, until.toISOString()) + ": it stays in the list and sends no notification until then.",
            "It wasn't snoozed: ")
    }

    // What you can do with it besides a fix: [{name, text, run}].
    readonly property var actions: [
        {name: "snoozeHour", text: "Snooze for an hour", run: () => root.snooze(1)},
        {name: "snoozeDay", text: "Snooze for a day", run: () => root.snooze(24)},
        {name: "snoozeWeek", text: "Snooze for a week", run: () => root.snooze(24 * 7)},
        {name: "dismiss", text: "Dismiss",
         run: () => root.act("diagnostics.dismiss", {}, "Dismissed: it comes back if it happens again.", "It wasn't dismissed: ")},
        {name: "markFixed", text: "Mark as fixed",
         run: () => root.act("diagnostics.mark_fixed", {}, "Marked as fixed: Diagnostics checks that it stays fixed, "
                             + "and it comes back if it happens again.", "It wasn't marked as fixed: ")}
    ]

    function undo(run) {
        const fix = fixOf(run.fix)
        const label = fix ? fix.label : "the fix"
        const callNo = ++_call
        running = true
        said("")
        CoreCall.call(core, "diagnostics.undo", {fix_run: run.id}, {
            owner: root,
            ok: () => {
                if (root._call !== callNo)
                    return
                root.running = false
                root.said("Undone: " + label + ".")
                root.detailRead.request()
            },
            error: e => {
                if (root._call !== callNo)
                    return
                root.running = false
                root.said("", e, "The undo of \"" + label + "\" didn't run: ")
            }
        })
    }

    function copyId() {
        Clipboard.copyText(String(finding.id))
        said(Words.copiedIdLine)
    }

    // The runs Undo can be offered for: done, of a fix that can be undone.
    readonly property var undoable: {
        const runs = answer && answer.fix_runs ? answer.fix_runs : []
        const offered = fixes
        return runs.filter(r => r.result === "done" && (offered.find(f => f.id === r.fix) || {}).undo === "undoable")
    }

    readonly property var newestOccurrences: {
        const occ = answer && answer.occurrences ? answer.occurrences.slice() : []
        occ.sort((a, b) => String(b.at).localeCompare(String(a.at)))
        return occ.slice(0, 5)
    }

    readonly property ToolRead detailRead: ToolRead {
        id: detailRead
        core: root.core
        tool: "diagnostics.finding"
        args: ({id: root.findingId})
        topic: "diagnostics"
        active: root.active && root.findingId !== ""
        onFailed: (error, args) => {
            if (args.id !== root.findingId)
                return
            root._readError = error
            if (error.code === "diagnostics.finding_unknown")
                root.unknown()
        }
        onTopicEvent: data => {
            // `health` also comes when a finding became not checked any more, or is checked again.
            if (data && data.kind === "health")
                root.detailRead.request()
            if (!data || data.finding !== root.findingId)
                return
            if (data.kind === "fix_ran")
                root.approvedRan(data)
            if (data.kind === "finding_changed" || data.kind === "failure" || data.kind === "fix_ran")
                root.detailRead.request()
        }
    }

    visible: findingId !== ""
    title: finding ? Words.findingTitle(core, finding.code) : "Finding"

    Column {
        width: parent.width
        spacing: Theme.spacing / 2

        ErrorLine {
            core: root.core
            error: root.answer ? null : root._readError
        }
        LineText {
            visible: root.finding !== null
            tone: "muted"
            text: root.finding ? "At " + Words.placeText(root.core, root.finding.place, root.workspaceNames) + " · "
                                 + Words.stateText(root.core, root.finding) + " · "
                                 + Words.timesText(root.core, root.finding) : ""
        }
        LineText {
            objectName: "operationLine"
            visible: text !== ""
            tone: "muted"
            font.pixelSize: Theme.fontSize - 1
            text: root.finding ? Words.operationLine(root.core, root.finding.place) : ""
        }
        LineText {
            objectName: "claimLine"
            visible: text !== ""
            text: Words.claimText(root.finding)
        }
        LineText {
            objectName: "onlyDismissedLine"
            visible: root.findingOpen && Words.onlyDismissed(root.finding)
            text: Words.onlyDismissedText(root.finding)
        }
        LineText {
            objectName: "notCheckedLine"
            visible: text !== ""
            text: Words.notCheckedText(root.finding)
        }

        PageSection {
            id: pageSection
            objectName: "findingPage"
            core: root.core
            code: root.finding ? root.finding.code : ""
            // The card's title is its first sentence already.
            skip: root.title
            note: Words.notCheckedTodo(root.core, root.finding, root.workspacesOffered)
            expanded: true
        }

        LineText {
            objectName: "knownIssue"
            visible: text !== ""
            text: root.answer ? Words.knownIssueText(root.core, root.answer.known_issue) : ""
        }

        LineText {
            visible: root.answer !== null
            text: "What changed"
            font.bold: true
        }
        Repeater {
            model: root.answer ? Words.whatChangedLines(root.core, root.answer.what_changed) : []
            delegate: LineText {
                required property string modelData
                objectName: "whatChanged"
                text: modelData
            }
        }

        LineText {
            visible: root.answer !== null && !(root.finding && root.finding.not_checked)
            text: root.fixes.length === 0 ? "No button fixes this: do what the page says under What to do." : "Fixes"
            font.bold: root.fixes.length > 0
            tone: root.fixes.length === 0 ? "muted" : ""
        }
        Flow {
            width: parent.width
            spacing: Theme.spacing
            Repeater {
                id: fixRepeater
                model: root.fixes
                delegate: LButton {
                    required property var modelData
                    required property int index
                    objectName: "fixButton"
                    text: modelData.label
                    primary: index === 0
                    requiresCore: true
                    enabled: !root.running
                    Accessible.description: modelData.asks ? "Asks you first" : ""
                    onClicked: root.runFix(modelData)
                }
            }
            Repeater {
                id: undoRepeater
                model: root.undoable
                delegate: LButton {
                    required property var modelData
                    objectName: "undoButton"
                    text: "Undo: " + ((root.fixes.find(f => f.id === modelData.fix) || {}).label || "the fix")
                    requiresCore: true
                    enabled: !root.running
                    onClicked: root.undo(modelData)
                }
            }
        }
        SlowWaitLine {
            id: slowLine
            objectName: "fixSlowLine"
            shown: root.slow
            buttonDescription: "Stops waiting for the check. The core carries on with it; the finding is read again."
            onChosen: root.stopWaiting()
        }
        LineText {
            visible: root.findingOpen || bundleButton.visible
            text: "Other actions"
            font.bold: true
        }
        Flow {
            width: parent.width
            spacing: Theme.spacing
            visible: root.findingOpen
            Repeater {
                id: actionRepeater
                model: root.actions
                delegate: LButton {
                    required property var modelData
                    objectName: modelData.name
                    // Marking it fixed again while its fix is being checked claims nothing new, and
                    // of a finding nothing can test it would never be checked. One not checked any
                    // more is quiet already, and can only be dismissed.
                    visible: modelData.name === "dismiss"
                             || (!(root.finding && root.finding.not_checked)
                                 && (modelData.name !== "markFixed" || (!!root.finding && root.finding.state !== "verifying"
                                                                        && !Words.onlyDismissed(root.finding))))
                    text: modelData.text
                    requiresCore: true
                    enabled: !root.running
                    onClicked: modelData.run()
                }
            }
        }
        LButton {
            id: bundleButton
            objectName: "findingBundle"
            visible: root.finding !== null
            text: Words.findingBundleLabel
            Accessible.description: Words.findingBundleDescription
            requiresCore: true
            enabled: root.bundleEnabled
            onClicked: root.bundleAsked(root.findingId)
        }
        LineText {
            objectName: "fixOutcome"
            visible: text !== ""
            text: root.outcome
        }
        ErrorLine {
            id: fixError
            objectName: "fixError"
            core: root.core
            error: root.outcomeError
            prefix: root.outcomePrefix
        }

        LineText {
            visible: root.newestOccurrences.length > 0
            text: "Newest occurrences"
            font.bold: true
        }
        LineText {
            objectName: "occurrencePlaces"
            visible: text !== ""
            text: Words.aboutLine(root.core, root.answer ? root.answer.occurrences : [])
        }
        Repeater {
            model: root.newestOccurrences
            delegate: LineText {
                required property var modelData
                readonly property string about: Words.aboutText(root.core, modelData.data)
                objectName: "occurrence"
                tone: "muted"
                text: Words.when(root.core, modelData.at) + ": " + (about !== "" ? about + ": " : "") + Words.shown(root.core, modelData.message, 600)
                      + (modelData.repeats > 1 ? " (" + Words.grouped(modelData.repeats) + " times)" : "")
            }
        }

        Row {
            visible: root.finding !== null
            spacing: Theme.spacing
            LineText {
                id: idLine
                objectName: "findingId"
                width: implicitWidth
                anchors.verticalCenter: parent.verticalCenter
                tone: "muted"
                text: root.finding ? Words.findingIdLine(root.finding.id) : ""
            }
            LButton {
                id: copyIdButton
                objectName: "copyFindingId"
                text: "Copy"
                Accessible.name: Words.copyIdName
                onClicked: root.copyId()
            }
        }
    }
}
