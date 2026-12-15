// The Inbox's watch line (CORE-179; Appendix H "ComfyUI inbox"): whether the core watches the owned
// ComfyUI's output folder. The list doesn't carry `watch`, so the line reads it itself: one
// `inbox.list {state: "new", limit: 1}` when it is made (the Inbox shown: the panel makes it only
// then), when the connection becomes ready, when the workspace changes, and on `reread()` (the
// panel calls it after an `inbox` event of kind `watching`, passed on by the source list, which
// holds the panel's one `inbox` subscription). A one-entry answer is read here.
//
// Words: `on` "Watching <folder>", `seeding` "Starting…", `off` "Not watching: ComfyUI isn't set
// up". Before the first answer, and while the connection isn't ready, the line is empty; a failed read says so, with the core's text in
// its tooltip. An answer for an older workspace or connection is dropped: each read carries the
// serial of the workspace and connection it was asked under. The folder is plain text (through
// Core.shownText), elided in the middle, whole in the tooltip and the accessible description.
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.Core
import Lilith.UiKit
import "../../core/CoreCall.js" as CoreCall

Item {
    id: root

    property var core: null

    // "" before the first answer, then "on", "seeding", "off", or "failed".
    property string watchState
    // The folder watched (as shown), and the core's words for a failed read.
    property string folder
    property string failure
    // What the line says, and its tooltip.
    readonly property string text: watchState === "on" ? "Watching" + (folder !== "" ? " " + folder : "")
                                 : watchState === "seeding" ? "Starting…"
                                 : watchState === "off" ? "Not watching: ComfyUI isn't set up"
                                 : watchState === "failed" ? "The watch couldn't be read."
                                 : ""
    readonly property string tip: watchState === "failed" ? failure : folder !== "" ? folder : text

    // Changes with every workspace and every new connection: an answer asked under an older one is
    // dropped.
    property int _serial: 0
    property var _call: null
    property string _workspace

    function _workspaceId() {
        return core && core.workspace ? String(core.workspace.id || "") : ""
    }

    // Reads the watch (one at a time: a read still out is let go).
    function reread() {
        if (_call)
            _call.cancel()
        _call = null
        if (!core || core.connection !== "ready")
            return
        const asked = _serial
        _call = CoreCall.call(core, "inbox.list", {state: "new", limit: 1}, {
            owner: root,
            ok: r => root._landed(asked, r && r.structured ? r.structured.watch : null, ""),
            error: e => root._landed(asked, null, e && e.message ? String(e.message) : "the core didn't answer.")
        })
    }

    function _landed(asked, watch, failed) {
        if (asked !== _serial)
            return
        _call = null
        if (watch && ["on", "seeding", "off"].indexOf(watch.state) >= 0) {
            folder = typeof watch.folder === "string" ? Core.shownText(watch.folder, 4096) : ""
            failure = ""
            watchState = watch.state
        } else {
            folder = ""
            failure = Core.shownText(failed !== "" ? failed : "the core's answer held no watch.", 2000)
            watchState = "failed"
        }
    }

    Component.onCompleted: {
        _workspace = _workspaceId()
        reread()
    }

    Connections {
        target: root.core
        ignoreUnknownSignals: true
        // Not ready: the line shows nothing (its last words may no longer hold); ready: read again.
        function onConnectionChanged() {
            ++root._serial
            if (root.core.connection === "ready") {
                root.reread()
            } else {
                root.watchState = ""
                root.folder = ""
                root.failure = ""
            }
        }
        function onWorkspaceChanged() {
            if (root._workspaceId() === root._workspace)
                return
            root._workspace = root._workspaceId()
            ++root._serial
            root.watchState = ""
            root.folder = ""
            root.failure = ""
            root.reread()
        }
    }

    implicitHeight: Math.max(lead.implicitHeight, folderText.implicitHeight)

    Accessible.role: Accessible.StaticText
    Accessible.name: text
    Accessible.description: tip

    HoverHandler {
        id: hover
    }

    Text {
        id: lead
        objectName: "inboxWatchText"
        anchors.verticalCenter: parent.verticalCenter
        width: root.watchState === "on" && root.folder !== "" ? implicitWidth : root.width
        text: root.watchState === "on" ? "Watching" : root.text
        textFormat: Text.PlainText
        elide: Text.ElideRight
        maximumLineCount: 1
        color: root.watchState === "failed" ? Theme.warning : Theme.textMuted
        font.pixelSize: Theme.fontSize
    }

    Text {
        id: folderText
        objectName: "inboxWatchFolder"
        anchors.verticalCenter: parent.verticalCenter
        x: lead.width + Theme.spacing / 2
        width: Math.max(0, root.width - x)
        visible: root.watchState === "on" && root.folder !== ""
        text: root.folder
        textFormat: Text.PlainText
        elide: Text.ElideMiddle
        maximumLineCount: 1
        color: Theme.text
        font.pixelSize: Theme.fontSize
    }

    QQC.ToolTip {
        objectName: "inboxWatchTip"
        visible: hover.hovered && root.tip !== ""
        text: root.tip
        font.family: Theme.fontFamily
        font.pixelSize: Theme.fontSize
    }
}
