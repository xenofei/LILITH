// One confirmation's facts (APP-115, APP-045): who asked, the exact action, the kind of request and
// the time left. A request one of the suite's apps made for an action you started in it (`ui:*`)
// says so in words ("You asked for a Diagnostics fix", "You asked in LILITH Image"); a tool without
// a name in words is "another action in LILITH Image", its exact name under the folded "Details".
// A Diagnostics fix that says what it will do (`will`) shows that alone under "It will:", without
// its key: its other arguments (`finding`, `fix`) are ids the core reads, not words for you. Any
// other request of an app is shown exactly, and so is every agent's request. The
// tool and every argument are what the core sent, not a summary, as plain text
// (lil_qt::confirm_text, P4a-R8): every invisible character is a marker, a value's extra lines carry a
// continuation mark and its key stands apart, so a value can't pass for another argument, and a value
// that isn't all shown says so. The paths a call touches are listed when the tool declares them
// (`files`, Appendix H "Confirmations"; APP-115), never guessed from the arguments' names; a tool that
// declares none shows only its arguments. A tool's own facts (`facts`, the workspace's: asset.trash's dependents, sealed
// versions and locked files) go under the facts line: each list under its heading ("Used by N
// assets:", "Sealed versions:", "This asset holds N locked files:" in the warning colour, the core's
// words), at most `factsShown` values, one per line and set apart as the arguments are, then "and N
// more" (from the core's total where it gives one, else from the list's length). The paths come first,
// under "It touches N paths:", each "<access>: <path>", in the same form. A backup drive's add or
// remove (`backup.destination_add`, `backup.destination_remove`; Appendix L "The confirmations")
// says first, from its facts, what it does: "Add <label> as a backup drive?" and its lines, or "Stop
// backing up to <label>?" and its line, the label and the root set apart.
// A row of the list may come cut (ARCH-025): arguments the core cut show as the text it sent with
// "Cut: showing the first 4 KB of the request.", and a list it cut (`files`, the facts' `versions`)
// ends with "and more" and says so. A row too large to list comes as a stub of its id and state
// (`row_cut`): the card names it by its id and says it is too large to list, with no action, kind
// or countdown, and nothing taken from what it lacks. The dialog reads the whole confirmation and
// shows that.
// Children go under the facts (the panel's button).
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "../../dialogs/ConfirmText.js" as Words

LCard {
    id: root

    required property var core
    required property string confirmationId
    property var view: null
    // Above 0: at most this many characters of each value (the panel's list, whose button opens the
    // whole action). The dialog shows it all.
    property int previewChars: 0
    // The dialog shows the title and the facts line outside its scrolling view.
    property bool factsOutside: false
    default property alias footer: footerSlot.data

    // The row came as a stub (ARCH-025: too large to list): its id and state only.
    readonly property bool rowCut: !!view && !!view.row_cut
    // The arguments as shown: [{key, text, cut}]; for an app's own Diagnostics fix that says what
    // it will do, its `will` alone.
    readonly property var argumentRows: {
        const rows = view && view.shown ? view.shown.rows : []
        if (!own || view.tool !== "diagnostics.fix")
            return rows
        const list = []
        for (let i = 0; i < (Number(rows.length) || 0); ++i)
            list.push(rows[i])
        const will = list.filter(r => r.key === "will")
        return will.length > 0 ? will : list
    }
    // An app's own Diagnostics fix says what it will do: "It will:" and no `will` key.
    readonly property bool saysWill: own && view.tool === "diagnostics.fix" && argumentRows.length > 0
                                     && argumentRows[0].key === "will"
    readonly property string whoText: view && !rowCut ? Words.who(view.caller_kind, _shown) : ""
    // One of the suite's apps asked, for your own click: its action and kind are said in words, and
    // what it will do (`will`) comes first, without its key. An agent's request is shown exactly.
    readonly property bool own: !!view && !rowCut && Words.isOwn(view.caller_kind)
    readonly property string actionText: !view || rowCut ? ""
        : own ? Words.actionName(view.tool, view.caller_kind, _shown) : _shown(view.tool, 200)
    // An app's own request for a tool without a name in words: its exact name, folded away.
    readonly property bool hasDetails: own && Words.plainAction(view.tool) === ""
    readonly property alias details: details
    readonly property string kindText: !view || rowCut ? ""
        : own ? "You asked in " + Words.appName(view.caller_kind, _shown) + (Words.coversCap(view) ? ". It counts against a spending cap" : "")
        : Words.coversCap(view) && Words.coversConfirm(view) ? "Agent request and spending cap"
        : Words.coversCap(view) ? "Spending cap" : "Agent request"
    property real nowMs: Date.now()
    readonly property string leftText: view && !rowCut && view.state === "pending" ? Words.timeLeft(view.expires_at, nowMs) : ""
    readonly property bool ranOut: !!view && !rowCut && view.state === "pending" && leftText === ""
    readonly property string countdownText: leftText !== "" ? "Expires in " + leftText : ""
    readonly property alias factsLine: factsLine
    readonly property alias rowRepeater: rowRepeater
    readonly property alias factItems: factItems
    readonly property alias argumentsCutLine: argumentsCutLine
    readonly property alias rowCutLine: rowCutLine
    // The core sent the arguments cut: the first 4 KB of their JSON text.
    readonly property bool argumentsCut: !!view && !!view.shown && !!view.shown.truncated

    // The most values of each facts list shown.
    readonly property int factsShown: 10
    // The tool's facts as shown: [{key, name, heading, warn, values: [text], more}], none for an
    // empty or missing list.
    readonly property var factRows: {
        const f = view && view.facts ? view.facts : null
        const rows = []
        // `cut`: the core listed only the first entries (ARCH-025), so how many there are isn't known.
        const list = (key, name, heading, warn, given, total, cut) => {
            // A list given to the card as a property comes as a list-like, not an Array.
            const length = given !== null && typeof given === "object" ? Number(given.length) || 0 : 0
            if (length === 0)
                return
            const values = []
            for (let i = 0; i < Math.min(length, factsShown); ++i)
                values.push(Words.ltr(Words.isolate(_shown(given[i], 200))))
            const n = Number(total) > length ? Number(total) : length
            rows.push({key: key, name: name, heading: Words.ltr(heading(n, !!cut)), warn: warn, values: values,
                       more: cut ? "and more: the list came cut, and " + (previewChars > 0 ? "Review and answer reads all of it."
                                                                                           : "LILITH is reading all of it.")
                           : n > values.length ? "and " + (n - values.length) + " more" : ""})
        }
        const files = view && view.files ? view.files : null
        if (files) {
            const touches = []
            for (let i = 0; i < (Number(files.length) || 0); ++i)
                touches.push(String(files[i].access) + ": " + String(files[i].path))
            list("files", "factFiles", (n, cut) => "It touches " + (cut ? "more than " : "") + n + (n === 1 && !cut ? " path:" : " paths:"),
                 false, touches, 0, view.files_truncated)
        }
        if (!f)
            return rows
        list("dependents", "factDependents", n => "Used by " + n + (n === 1 ? " asset:" : " assets:"), false,
             f.dependents, f.dependents_total)
        list("versions", "factVersions", () => "Sealed versions:", false, f.versions, 0, f.versions_truncated)
        list("locked", "factLocked", n => "This asset holds " + n + (n === 1 ? " locked file:" : " locked files:"), true,
             f.locked, f.locked_total)
        return rows
    }

    // A backup drive's confirmation (Appendix L "The confirmations"; CORE-109), from its facts: what
    // adding or removing it does, in words, the label and the root set apart. None for any other.
    readonly property var backupLines: {
        const f = view && !rowCut && view.facts ? view.facts : null
        if (!f)
            return []
        const name = text => Words.isolate(_shown(text, 100))
        if (view.tool === "backup.destination_add" && f.root !== undefined) {
            const lines = ["Add " + name(f.label) + " as a backup drive?",
                           "LILITH will make the folder LILITH-Backups on " + name(f.root) + " and keep encrypted backups "
                           + "of this workspace, your settings and your local data there."]
            if (f.new_password === true && f.sheet_to === "terminal")
                lines.push("It will also make the backup password and show it once, as a recovery sheet, in the "
                           + "terminal that asked: copy it and keep it safe.")
            else if (f.new_password === true)
                lines.push("It will also make the backup password and show it once, as a recovery sheet to print or "
                           + "save, in the Backups panel.")
            return lines.map(Words.ltr)
        }
        if (view.tool === "backup.destination_remove" && f.label !== undefined)
            return ["Stop backing up to " + name(f.label) + "?",
                    "LILITH forgets this drive. The backups already on it stay there and are not deleted. To use them "
                    + "again, reconnect the drive with your recovery sheet: lil backup reconnect."].map(Words.ltr)
        return []
    }
    readonly property alias backupItems: backupItems

    function _shown(text, max) {
        return ConfirmInput.shownLine(String(text), max)
    }

    // Each name from outside is isolated: its own letters can't reorder the words beside it.
    readonly property string actionTitle: !view ? _shown(confirmationId, 60)
                                          : rowCut ? Words.ltr("Request " + Words.isolate(_shown(view.id, 60)))
                                                : own ? Words.ltr("You asked for " + Words.isolate(actionText))
                                                : Words.ltr(Words.isolate(whoText) + " asks to run " + Words.isolate(actionText))
    readonly property string factsText: kindText + (view && view.project ? " · project " + Words.isolate(_shown(view.project, 100)) : "")
                                        + (countdownText !== "" ? " · " + countdownText : "")

    title: factsOutside ? "" : actionTitle
    Accessible.name: Words.spoken(actionTitle)

    Timer {
        interval: 1000
        repeat: true
        running: !!root.view && root.view.state === "pending"
        onTriggered: root.nowMs = Date.now()
    }

    Column {
        id: facts
        width: parent.width
        spacing: Theme.spacing / 2

        Text {
            id: factsLine
            width: parent.width
            visible: !!root.view && !root.factsOutside
            text: root.factsText
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            wrapMode: Text.Wrap
            Accessible.role: Accessible.StaticText
            Accessible.name: Words.spoken(text)
        }

        Repeater {
            id: backupItems
            model: root.backupLines
            delegate: Text {
                required property string modelData
                required property int index
                width: facts.width
                text: modelData
                textFormat: Text.PlainText
                color: Theme.text
                font.pixelSize: Theme.fontSize
                font.bold: index === 0
                wrapMode: Text.Wrap
                Accessible.role: Accessible.StaticText
                Accessible.name: Words.spoken(text)
            }
        }

        Repeater {
            id: factItems
            model: root.factRows
            delegate: Column {
                id: group
                required property var modelData
                readonly property alias headingItem: heading
                readonly property alias valueItems: values
                readonly property alias moreItem: more
                objectName: modelData.name
                width: facts.width

                Text {
                    id: heading
                    width: group.width
                    text: group.modelData.heading
                    textFormat: Text.PlainText
                    color: group.modelData.warn ? Theme.warning : Theme.text
                    font.pixelSize: Theme.fontSize
                    wrapMode: Text.Wrap
                    Accessible.role: Accessible.StaticText
                    Accessible.name: Words.spoken(text)
                }

                Repeater {
                    id: values
                    model: group.modelData.values
                    delegate: Text {
                        required property string modelData
                        x: Theme.spacing
                        width: group.width - x
                        text: modelData
                        textFormat: Text.PlainText
                        color: Theme.text
                        font.pixelSize: Theme.fontSize
                        wrapMode: Text.WrapAnywhere
                        Accessible.role: Accessible.StaticText
                        Accessible.name: Words.spoken(text)
                    }
                }

                Text {
                    id: more
                    x: Theme.spacing
                    width: group.width - x
                    visible: text !== ""
                    text: group.modelData.more
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }
            }
        }

        Text {
            width: parent.width
            visible: root.argumentRows.length > 0 || (!!root.view && !!root.view.shown && !root.view.shown.over)
            text: root.argumentRows.length === 0 ? "No arguments." : root.saysWill ? "It will:" : "Exact action:"
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
        }

        Text {
            id: rowCutLine
            width: parent.width
            visible: root.rowCut
            text: "This request is too large to list. "
                  + (root.previewChars > 0 ? "Review and answer reads all of it." : "LILITH is reading all of it.")
            textFormat: Text.PlainText
            color: Theme.warning
            font.pixelSize: Theme.fontSize
            wrapMode: Text.Wrap
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Text {
            id: argumentsCutLine
            width: parent.width
            visible: root.argumentsCut
            text: "Cut: showing the first 4 KB of the request. "
                  + (root.previewChars > 0 ? "Review and answer shows all of it." : "LILITH is reading all of it.")
            textFormat: Text.PlainText
            color: Theme.warning
            font.pixelSize: Theme.fontSize
            wrapMode: Text.Wrap
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Repeater {
            id: rowRepeater
            model: root.argumentRows
            delegate: Item {
                id: argument
                required property var modelData
                readonly property bool previewCut: root.previewChars > 0 && modelData.text.length > root.previewChars
                readonly property alias keyText: keyText
                readonly property alias valueText: valueText
                readonly property alias cutLine: cutLine
                readonly property alias rightToLeftLine: rightToLeftLine
                width: facts.width
                height: argumentColumn.implicitHeight

                // A frame a value's text can't draw.
                Rectangle {
                    width: 2
                    height: parent.height
                    color: Theme.surfaceRaised
                }

                Column {
                    id: argumentColumn
                    x: Theme.spacing
                    width: parent.width - x

                    Text {
                        id: keyText
                        width: parent.width
                        visible: text !== ""
                        text: argument.modelData.key !== "" && !(root.saysWill && argument.modelData.key === "will")
                              ? Words.ltr(argument.modelData.key) : ""
                        textFormat: Text.PlainText
                        color: Theme.textMuted
                        font.pixelSize: Theme.fontSize
                        font.bold: true
                        wrapMode: Text.WrapAnywhere
                        Accessible.role: Accessible.StaticText
                        Accessible.name: Words.spoken(text)
                    }

                    Text {
                        id: valueText
                        width: parent.width
                        readonly property string shownText: argument.previewCut ? argument.modelData.text.slice(0, root.previewChars) + "…"
                                                                                : argument.modelData.text
                        // A fix's `will` is prose: a path that fits on a line stays whole, a longer
                        // one breaks only at its separators.
                        text: Words.ltr(root.saysWill ? Words.pathBreaks(shownText, w => valueMetrics.advanceWidth(w) <= width)
                                                      : shownText)
                        textFormat: Text.PlainText
                        color: Theme.text
                        font.pixelSize: Theme.fontSize
                        // Whole words where they fit, so prose reads; a long unbroken value still
                        // wraps anywhere, every character shown.
                        wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                        Accessible.role: Accessible.StaticText
                        Accessible.name: Words.spoken(text)

                        FontMetrics {
                            id: valueMetrics
                            font: valueText.font
                        }
                    }

                    Text {
                        id: rightToLeftLine
                        width: parent.width
                        visible: argument.modelData.rtl
                        text: "This has right-to-left letters, so its numbers and words can draw in a different order than they read."
                        textFormat: Text.PlainText
                        color: Theme.warning
                        font.pixelSize: Theme.fontSize
                        wrapMode: Text.Wrap
                        Accessible.role: Accessible.StaticText
                        Accessible.name: text
                    }

                    Text {
                        id: cutLine
                        width: parent.width
                        visible: argument.modelData.cut || argument.previewCut
                        text: argument.modelData.cut ? "This value is longer than LILITH can show, so part of it can't be read."
                                                     : "Review and answer shows all of this value."
                        textFormat: Text.PlainText
                        color: Theme.warning
                        font.pixelSize: Theme.fontSize
                        wrapMode: Text.Wrap
                        Accessible.role: Accessible.StaticText
                        Accessible.name: text
                    }
                }
            }
        }

        LSection {
            id: details
            width: parent.width
            visible: root.hasDetails
            title: "Details"
            expanded: false

            Text {
                width: details.width
                text: root.hasDetails ? Words.ltr("Action id: " + Words.isolate(root._shown(root.view.tool, 200))) : ""
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
                wrapMode: Text.WrapAnywhere
                Accessible.role: Accessible.StaticText
                Accessible.name: Words.spoken(text)
            }
        }

        Item {
            id: footerSlot
            width: parent.width
            height: childrenRect.height
        }
    }
}
