// The open findings (QA-113), from `diagnostics.findings`: grouped by code and place, those that
// need you first, a finding another one caused right after its cause. A group's heading is its
// code's page's first sentence, once per group; a caused finding sits under its cause and says its
// own title on its row, and "Comes with the finding above." instead of "Needs you", as it counts
// with its cause (its accessible description names the cause: "Comes from: <its cause's title>").
// The findings at a place LILITH doesn't look at any more are the last group, under a heading and a
// line of its own, and none of them says it needs you (Words.ordered).
// Each row says where, its state, how often and when, in words. A row is a tab stop: Enter,
// Return, Space or a click opens it (`selected`). Until the list's first answer a line says it
// isn't there yet; `gone` says the finding opened last is no longer kept. No code, raw place or id
// is shown, but for the operation of a core's fault that has no words, in small print.
pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit
import "DiagnosticsText.js" as Words

LCard {
    id: root

    required property var core
    // diagnostics.findings' list, null before its first answer.
    property var findings: null
    // The newest read of the list failed (the status line says why, with its page): the rows are
    // from the read before it.
    property bool readFailed: false
    // The finding opened last isn't one Diagnostics holds.
    property bool gone: false
    // The open finding's id, or "".
    property string selectedId
    // Each workspace's name by its id, for the places.
    property var workspaceNames: ({})

    readonly property var rows: Words.ordered(findings)
    readonly property alias repeater: rowsRepeater

    signal selected(string id)

    // What the rows show: `rows`, set here so that a re-read's new rows are known to be coming.
    property var shownRows: []
    // The row of the finding the keyboard was on, to give the focus back once a re-read made the
    // rows again.
    property string _focusedId
    property bool _remaking: false
    // The focus is on its way back to the row that had it (refocus), not moved by you.
    property bool givingBack: false

    onRowsChanged: {
        _remaking = true
        shownRows = rows
        _remaking = false
        Qt.callLater(refocus)
    }
    Component.onCompleted: shownRows = rows

    // Gives the keyboard focus to the open finding's row, else the first row; false when the
    // list has none.
    function focusRow() {
        let first = null
        for (let i = 0; i < rowsRepeater.count; ++i) {
            const row = rowsRepeater.itemAt(i)
            if (!row)
                continue
            if (row.findingId === selectedId) {
                row.button.forceActiveFocus(Qt.TabFocusReason)
                return true
            }
            first = first || row
        }
        if (first)
            first.button.forceActiveFocus(Qt.TabFocusReason)
        return first !== null
    }

    function refocus() {
        if (_focusedId === "")
            return
        for (let i = 0; i < rowsRepeater.count; ++i) {
            const row = rowsRepeater.itemAt(i)
            if (row && row.findingId === _focusedId) {
                givingBack = true
                row.button.forceActiveFocus(Qt.TabFocusReason)
                givingBack = false
                return
            }
        }
    }

    // Whether the keyboard is on finding `id`'s row; if so the list lets go of it, for the caller to
    // put elsewhere, and a re-read doesn't take it back.
    function letGo(id) {
        if (_focusedId !== id)
            return false
        _focusedId = ""
        return true
    }

    title: "Findings"

    Column {
        width: parent.width
        spacing: Theme.spacing / 2

        LineText {
            objectName: "goneLine"
            visible: root.gone
            tone: "warning"
            text: Words.findingGoneLine
        }
        LineText {
            visible: root.findings !== null && root.rows.length === 0 && !root.readFailed
            tone: "muted"
            text: "Nothing is open: Diagnostics has found no problem."
        }
        // Before the list's first answer, or after a failed read: an empty card would read as
        // "nothing found".
        LineText {
            objectName: "notYetLine"
            visible: root.findings === null || root.readFailed
            tone: "muted"
            text: root.readFailed ? (root.rows.length > 0
                                     ? "The findings couldn't be read just now: these are from an earlier read."
                                     : "The findings couldn't be read, so none are listed here.")
                                  : "Diagnostics hasn't answered yet, so no findings are listed here."
        }

        Repeater {
            id: rowsRepeater
            model: root.shownRows
            delegate: Column {
                id: row
                required property var modelData
                required property int index
                readonly property var finding: modelData.finding
                readonly property string findingId: String(finding.id)
                readonly property bool startsGroup: modelData.heading === true
                readonly property alias button: rowButton
                // A caused finding counts with its cause, so it points to its cause, not "Needs you";
                // a reader hears the cause's title.
                readonly property bool needsYou: !!finding.needs_you && !modelData.caused && !finding.not_checked
                readonly property string causeText: modelData.caused
                    ? "Comes from: " + Words.findingTitle(root.core, modelData.cause.code).replace(/[.!?]$/, "") : ""

                width: parent ? parent.width : 0
                spacing: 2

                LineText {
                    objectName: "notCheckedHeading"
                    visible: row.modelData.unchecked === true
                    text: Words.notCheckedHeading
                    font.bold: true
                    font.pixelSize: Theme.fontSize + 2
                    topPadding: row.index === 0 ? 0 : Theme.spacing
                }
                LineText {
                    visible: row.modelData.unchecked === true
                    tone: "muted"
                    text: Words.notCheckedLine
                }
                LineText {
                    objectName: "groupHeading"
                    visible: row.startsGroup
                    text: Words.findingTitle(root.core, row.finding.code)
                    font.bold: true
                    topPadding: row.index === 0 ? 0 : Theme.spacing / 2
                }

                T.AbstractButton {
                    id: rowButton
                    objectName: "findingRow"
                    x: row.modelData.caused ? 2 * Theme.spacing : 0
                    width: row.width - x
                    implicitHeight: rowText.implicitHeight + 2 * padding
                    padding: Theme.spacing / 2
                    focusPolicy: Qt.StrongFocus
                    checkable: false

                    Accessible.role: Accessible.Button
                    Accessible.name: Words.findingName(root.core, row.finding, root.workspaceNames)
                    Accessible.description: row.causeText

                    onClicked: root.selected(row.findingId)
                    onActiveFocusChanged: {
                        if (activeFocus)
                            root._focusedId = row.findingId
                        else if (!root._remaking && root._focusedId === row.findingId)
                            root._focusedId = ""
                    }
                    Keys.onReturnPressed: rowButton.click()
                    Keys.onEnterPressed: rowButton.click()

                    background: Rectangle {
                        radius: Theme.radius
                        color: root.selectedId === row.findingId ? Theme.surfaceRaised : "transparent"
                        border.width: rowButton.activeFocus ? Theme.focusWidth : 0
                        border.color: Theme.focus
                    }

                    contentItem: Column {
                        id: rowText
                        spacing: 0
                        // A caused finding's own title: it has no heading of its own.
                        Text {
                            objectName: "causedTitle"
                            width: parent.width
                            visible: row.modelData.caused
                            text: row.modelData.caused ? Words.findingTitle(root.core, row.finding.code) : ""
                            textFormat: Text.PlainText
                            wrapMode: Text.Wrap
                            color: Theme.text
                            font.pixelSize: Theme.fontSize
                            font.family: Theme.fontFamily
                            font.bold: true
                        }
                        Text {
                            width: parent.width
                            text: Words.sentence((row.needsYou ? "Needs you · " : "")
                                                 + Words.placeText(root.core, row.finding.place, root.workspaceNames)
                                                 + " · " + Words.stateText(root.core, row.finding))
                            textFormat: Text.PlainText
                            wrapMode: Text.Wrap
                            color: row.needsYou ? Theme.warning : Theme.text
                            font.pixelSize: Theme.fontSize
                            font.family: Theme.fontFamily
                        }
                        Text {
                            objectName: "operationLine"
                            width: parent.width
                            visible: text !== ""
                            text: Words.operationLine(root.core, row.finding.place)
                            textFormat: Text.PlainText
                            wrapMode: Text.Wrap
                            color: Theme.textMuted
                            font.pixelSize: Theme.fontSize - 1
                            font.family: Theme.fontFamily
                        }
                        Text {
                            width: parent.width
                            text: (row.modelData.caused ? "Comes with the finding above. " : "") + Words.timesText(root.core, row.finding)
                            textFormat: Text.PlainText
                            wrapMode: Text.Wrap
                            color: Theme.textMuted
                            font.pixelSize: Theme.fontSize
                            font.family: Theme.fontFamily
                        }
                    }
                }
            }
        }
    }
}
