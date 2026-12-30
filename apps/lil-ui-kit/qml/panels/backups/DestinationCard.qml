// One backup destination in the Backups panel (OPS-084, APP-133): its label as the card's title,
// its lines (BackupWords.destinationLines: the last backup, the size, the protection and each
// warning), "Remove…", and for a partial backup "Show the files" with the files restic couldn't
// read (`files_unread`, at most 100; "and <n> more" when the core listed fewer than it counted)
// and what to do about them. One LILITH is still checking (`checking`: a new drive whose recovery
// sheet a stopped LILITH never knew to be seen) shows only "LILITH is checking this drive's
// backups." and "Remove…". Every value from outside is plain text.
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.UiKit
import "BackupWords.js" as Words

LCard {
    id: root

    required property var core
    // One destination of `backup.status`.
    required property var destination
    // When the newest backup on any other destination was made, "" for none.
    property string elsewhereOk: ""
    property real nowMs: Date.now()
    // A remove of this destination is out.
    property bool removing: false

    signal removeAsked(string id)

    readonly property bool checking: !!destination && destination.checking === true
    readonly property var lines: !destination ? []
                                 : checking ? [{text: "LILITH is checking this drive's backups.", tone: ""}]
                                 : Words.destinationLines(core, destination, nowMs, elsewhereOk)
    readonly property var run: destination && !checking ? destination.last_run : null
    readonly property bool partial: !!run && run.outcome === "partial"
    readonly property var unread: partial && run.files_unread ? run.files_unread : []
    readonly property int unreadMore: partial ? Math.max(0, Math.max(1, run.partial_count || 0) - unread.length) : 0
    readonly property alias lineRepeater: lineRepeater
    readonly property alias runDetails: runDetails
    readonly property alias removeButton: removeButton
    readonly property alias filesButton: filesButton
    readonly property alias fileRepeater: fileRepeater

    title: destination ? Words.shown(core, destination.label, 64) : ""

    Column {
        id: body
        width: parent.width
        spacing: Theme.spacing / 2

        Repeater {
            id: lineRepeater
            model: root.lines
            delegate: Text {
                required property var modelData
                width: body.width
                text: modelData.text
                textFormat: Text.PlainText
                color: modelData.tone === "warning" ? Theme.warning : Theme.text
                font.pixelSize: Theme.fontSize
                wrapMode: Text.Wrap
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
        }

        // The last run's detail (the backup tool's own text), under its lines.
        ErrorDetails {
            id: runDetails
            width: body.width
            core: root.core
            detail: root.run ? root.run.detail : ""
        }

        LButton {
            id: filesButton
            visible: root.partial && (root.unread.length > 0 || root.unreadMore > 0)
            text: "Show the files"
            checkable: true
        }

        Column {
            id: fileList
            width: parent.width
            visible: filesButton.visible && filesButton.checked
            spacing: 2

            Repeater {
                id: fileRepeater
                model: root.unread
                delegate: Text {
                    required property string modelData
                    x: Theme.spacing
                    width: fileList.width - x
                    text: Words.shown(root.core, modelData, 260)
                    textFormat: Text.PlainText
                    color: Theme.text
                    font.pixelSize: Theme.fontSize
                    wrapMode: Text.WrapAnywhere
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }
            }

            Text {
                x: Theme.spacing
                width: parent.width - x
                visible: root.unreadMore > 0
                text: "and " + root.unreadMore + " more"
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
        }

        Text {
            width: parent.width
            visible: root.partial
            text: "Close the programs that are using them, then back up again."
            textFormat: Text.PlainText
            color: Theme.text
            font.pixelSize: Theme.fontSize
            wrapMode: Text.Wrap
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        LButton {
            id: removeButton
            text: "Remove…"
            enabled: !root.removing
            onClicked: root.removeAsked(root.destination.id)
        }
    }
}
