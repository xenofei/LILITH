// The status lines: the backups (APP-134: `backup.status`' line, with the button that opens the
// Backups panel), the keep-awake (ARCH-127, which says so when this PC can't hold it), this start's
// times (APP-136, `Core.startTimes`) and, when the app carried on with a core that didn't prove it
// holds its pipe, that warning (ARCH-027, `Core.proofWarning`).
//
// The backup line is read each time the panel is shown and follows the `backups` topic while it is
// (ToolRead): each `backup_changed` reads it again, and so does every hour while shown
// (`backupRefreshMs`), so "Backed up <when>" and the 7-day warning move on in a panel left open. A
// `none`, `warning` or `failed` state, and a read that failed, are in the warning tone, as in the
// Backups panel (C-R76). A read that failed says its error's message, or "The core didn't answer."
// with none, and a core with no backup tools (`tool.unknown`: it doesn't share `backups.v1`) says
// it is too old; a later failure leaves the last line read.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "DiagnosticsText.js" as Words

LCard {
    id: root

    required property var core
    // Whether the panel is shown: the backup line is read and followed only then.
    property bool active: true
    // How often the backup line is read again while shown (C-R77).
    property int backupRefreshMs: 3600000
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

    readonly property string backupText: {
        if (backupRead.result)
            return Words.shown(core, backupRead.result.line, 400)
        const error = backupRead.error
        if (!error)
            return ""
        if (error.code === "tool.unknown")
            return "This LILITH core is too old for backups. Update LILITH."
        return error.message ? Words.shown(core, error.message, 400) : "The core didn't answer."
    }

    readonly property bool backupWarns: {
        if (!backupRead.result)
            return true
        const state = backupRead.result.state
        return state === "none" || state === "warning" || state === "failed"
    }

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
