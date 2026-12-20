// The status lines: the backups (APP-134: `backup.status`' line, with the button that opens the
// Backups panel), the keep-awake (ARCH-127, which says so when this PC can't hold it), this start's
// times (APP-136, `Core.startTimes`) and, when the app carried on with a core that didn't prove it
// holds its pipe, that warning (ARCH-027, `Core.proofWarning`).
//
// The backup line is read each time the panel is shown and follows the `backups` topic while it is
// (ToolRead): each `backup_changed` reads it again, and so does every hour while shown
// (`backupRefreshMs`), so "Backed up <when>" and the 7-day warning move on in a panel left open,
// and every 5 s while a backup runs (`backupRunningRefreshMs`), since the topic says only when a
// run's phase moves, not its percent. Its tone and the words of a failed read are the Backups
// panel's (BackupWords.statusWarns, statusProblem); a later failure leaves the last line read.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "DiagnosticsText.js" as Words
import "../backups/BackupWords.js" as BackupWords

LCard {
    id: root

    required property var core
    // Whether the panel is shown: the backup line is read and followed only then.
    property bool active: true
    // How often the backup line is read again while shown.
    property int backupRefreshMs: 3600000
    // How often it is read again while a backup runs, for its percent.
    property int backupRunningRefreshMs: 5000
    // desktop.get's settings, null until they are read.
    property var settings: null
    // Whether the panel has a shell to open Backups in.
    property bool canOpenBackups: true

    signal openBackups()

    function ms(value) {
        return MoneyText.count(String(Math.round(value))) + " ms"
    }

    readonly property ToolRead backupRead: ToolRead {
        core: root.core
        tool: "backup.status"
        topic: "backups"
        active: root.active
        onTopicEvent: data => {
            if (data && data.kind === "backup_changed")
                root.backupRead.request()
        }
    }

    readonly property Timer backupRefresh: Timer {
        interval: root.backupRefreshMs
        repeat: true
        running: root.active
        onTriggered: root.backupRead.request()
    }

    readonly property Timer backupRunningRefresh: Timer {
        interval: root.backupRunningRefreshMs
        repeat: true
        running: root.active && !!root.backupRead.result && root.backupRead.result.state === "running"
        onTriggered: root.backupRead.request()
    }

    readonly property string backupText: backupRead.result ? Words.shown(core, backupRead.result.line, 400)
                                         : backupRead.error ? BackupWords.statusProblem(core, backupRead.error) : ""

    readonly property bool backupWarns: BackupWords.statusWarns(backupRead.result)

    readonly property string keepAwakeText: {
        if (!settings)
            return "Keep-awake: " + Words.notKnown
        if (!settings.keep_awake_available)
            return "This PC doesn't let LILITH keep it awake while GPU work runs."
        return settings.keep_awake_gpu ? "Keep-awake is on: this PC doesn't sleep on its idle timer while GPU work runs."
                                       : "Keep-awake is off: this PC can sleep while GPU work runs."
    }

    readonly property string startText: {
        const times = (core && core.startTimes) || {}
        const parts = []
        if (times.firstFrameMs !== undefined)
            parts.push("first frame in " + ms(times.firstFrameMs))
        if (times.interactiveMs !== undefined)
            parts.push("interactive in " + ms(times.interactiveMs))
        return "This start: " + (parts.length ? parts.join(", ") : "not measured yet")
    }

    title: "Status"

    Column {
        width: parent.width
        spacing: Theme.spacing

        LineText {
            objectName: "backupLine"
            visible: text !== ""
            tone: root.backupWarns ? "warning" : ""
            text: root.backupText
        }
        LButton {
            text: "Open Backups"
            enabled: root.canOpenBackups
            onClicked: root.openBackups()
        }
        LineText { text: root.keepAwakeText }
        LineText { text: root.startText }
        LineText {
            objectName: "proofWarning"
            visible: text !== ""
            tone: "warning"
            text: (root.core && root.core.proofWarning) || ""
        }
    }
}
