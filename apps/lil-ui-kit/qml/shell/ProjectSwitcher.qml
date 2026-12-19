// The project switcher (APP-006, ARCH-088, ARCH-098). Two values, kept apart:
//
// - **`Core.project`** is what you chose: `app/set_context {project}`'s answer (noteProject). The
//   core keeps a session's project per connection, so after a reconnect it is sent again. One the
//   core no longer knows is dropped, and another workspace forgets it. Each resend also rewrites the
//   workspace's hint, so a reconnect can undo a choice a CLI made since.
// - **`effectiveProject`** is what the bar shows: the answer's `effective_project`, the project a
//   call naming none would really use (the session's, else the hint, else `sketchbook`). It is never
//   sent back, so showing the fallback never pins it or rewrites the hint. It is read with
//   `app/set_context {}` on every `ready`, after a workspace change, after a failed resend or switch,
//   and when the list opens. It is true when read: another client can move the hint, and a call
//   naming a project moves the session's, with no event for either.
//
// With no workspace there is no project (APP-016): "No project". The list is `projects.list`, read
// each time it opens. While the core refuses the workspace, the button stays usable and offers the
// way out (SwitcherPopup).
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "../core/CoreGate.js" as CoreGate

Item {
    id: root

    required property var core
    // The core is ready and has a workspace: a project is set within one (`workspace.required`).
    required property bool ready
    // Why the core refuses this session while connected (WorkspaceSwitcher), shown text.
    property string movedReason

    readonly property bool refused: CoreGate.refusedWorkspace(core) || movedReason !== ""
    readonly property bool hasWorkspace: !!core && !!core.workspace && !refused
    // See the header; empty until it is read.
    property string effectiveProject
    // The slug the rows and the label go by.
    readonly property string current: effectiveProject !== "" ? effectiveProject : core && core.project ? core.project : ""
    readonly property string currentName: {
        if (!hasWorkspace)
            return "No project"
        return current === "" ? "—" : shown(_names[current] || current, 60)
    }
    property alias button: button
    property alias popup: popup
    // projects.list's rows.
    property var projects: []
    // slug -> name, from the last list. No prototype: `constructor` is a legal slug.
    property var _names: Object.create(null)
    property var _listCall: null
    property var _setCall: null
    property var _readCall: null
    property string _workspaceId

    // As the workspace switcher's.
    signal workspaceRefused(string message)
    // The session's project has been set, by a choice or again on a new connection, and calls made
    // from now on use it: a call naming no project made before this answered for whatever the hint
    // says. `Core.project` alone can't say so: choosing the project it still holds doesn't change it.
    signal contextSet()

    implicitWidth: Math.min(button.implicitWidth, 200)
    implicitHeight: button.implicitHeight

    onReadyChanged: {
        if (!ready && !refused)
            popup.close()
    }
    // A list left open as the refusal ends has nothing in it, and would stay empty.
    onRefusedChanged: {
        if (!refused)
            popup.close()
    }

    function shown(text, max) {
        return core ? core.shownText(String(text), max) : ""
    }

    function refusedText(what, error) {
        return what + ": " + shown(error && error.message ? error.message : "the core didn't answer.", 300)
    }

    function open() {
        popup.message = ""
        if (refused) {
            popup.message = movedReason !== "" ? movedReason : shown(core.unavailable.reason, 300)
        } else if (ready) {
            read()
            readEffective()
        } else {
            return
        }
        popup.open()
    }

    function read() {
        if (_listCall)
            _listCall.cancel()
        const asked = workspaceId()
        // Every page (ARCH-025); a later page that fails leaves the rows read so far listed.
        const listed = r => {
            const rows = (r.structured || {}).projects || []
            const names = Object.create(null)
            for (const p of rows)
                names[p.project] = p.name
            root._names = names
            root.projects = rows
            popup.view.currentIndex = rows.findIndex(p => p.project === root.current)
        }
        _listCall = CoreCall.callPages(core, "projects.list", {}, "projects", p => p && p.project, {
            owner: root,
            ok: r => {
                root._listCall = null
                listed(r)
            },
            error: (e, partial) => {
                root._listCall = null
                if (partial)
                    listed(partial)
                if (e && e.code === "workspace.unsupported" && asked === root.workspaceId()) {
                    root.workspaceRefused(String(e.message))
                    popup.message = root.movedReason
                    return
                }
                popup.message = root.refusedText("Couldn't list the projects", e)
            }
        })
    }

    function readEffective() {
        if (_readCall)
            _readCall.cancel()
        _readCall = CoreCall.appCall(core, "app/set_context", {}, {
            owner: root,
            ok: r => {
                root._readCall = null
                root.effectiveProject = r.effective_project || ""
            },
            error: () => { root._readCall = null }
        })
    }

    function choose(slug) {
        if (!ready || _setCall)
            return
        // The row that is shown already: a plain close, as the workspace switcher's. Sending it
        // would pin a fallback nobody chose.
        if (slug === current) {
            popup.close()
            return
        }
        popup.message = ""
        if (_readCall)
            _readCall.cancel()
        _readCall = null
        const asked = workspaceId()
        _setCall = CoreCall.appCall(core, "app/set_context", {project: slug}, {
            owner: root,
            ok: r => {
                root._setCall = null
                // A late answer from before a switch must not put the old project in the new workspace.
                if (root.workspaceId() === asked) {
                    root.core.noteProject(r.project || "")
                    root.effectiveProject = r.effective_project || ""
                    root.contextSet()
                }
                popup.close()
            },
            error: e => {
                root._setCall = null
                if (root.workspaceId() !== asked) {
                    popup.close()
                    return
                }
                popup.message = root.refusedText("Couldn't switch the project", e)
                root.readEffective()
            },
            pending: () => { root._setCall = null }
        })
    }

    function useDefault() {
        CoreCall.useDefaultWorkspace(core, {
            owner: root,
            ok: () => popup.close(),
            error: e => { popup.message = root.refusedText("Couldn't use the default workspace", e) }
        })
    }

    // A new connection has no project of its own yet.
    function sendAgain() {
        const slug = core.project
        const asked = workspaceId()
        // A late answer from before a switch must not put the old project in the new workspace.
        const same = () => root.workspaceId() === asked && root.core.project === slug
        CoreCall.appCall(core, "app/set_context", {project: slug}, {
            owner: root,
            ok: r => {
                if (!same())
                    return
                root.core.noteProject(r.project || "")
                root.effectiveProject = r.effective_project || ""
                root.contextSet()
            },
            error: e => {
                if (!same())
                    return
                if (e && e.code === "project.unknown")
                    root.core.noteProject("")
                root.readEffective()
            }
        })
    }

    function workspaceId() {
        return core && core.workspace ? String(core.workspace.id) : ""
    }

    Component.onCompleted: {
        _workspaceId = workspaceId()
        if (ready)
            readEffective()
    }

    Connections {
        target: root.core
        ignoreUnknownSignals: true
        function onConnectionChanged() {
            if (root.core.connection !== "ready" || !root.core.workspace)
                return
            if (root.core.project)
                root.sendAgain()
            else
                root.readEffective()
        }
        function onWorkspaceChanged() {
            const id = root.workspaceId()
            if (id === root._workspaceId)
                return
            root._workspaceId = id
            root.core.noteProject("")
            root.effectiveProject = ""
            // The names and rows are the old workspace's: another one may use a slug differently.
            root._names = Object.create(null)
            root.projects = []
            if (root.core.connection === "ready" && id !== "")
                root.readEffective()
        }
    }

    LButton {
        id: button
        requiresCore: !root.refused
        width: root.width
        height: 28
        enabled: root.ready || root.refused
        text: root.currentName + " ▾"
        Accessible.name: "Project: " + root.currentName
        onClicked: popup.visible ? popup.close() : root.open()
    }

    SwitcherPopup {
        id: popup
        listName: "Projects"
        rows: root.projects
        offerDefault: root.refused
        onUseDefault: root.useDefault()
        onActivated: index => {
            if (index >= 0 && index < root.projects.length)
                root.choose(root.projects[index].project)
        }
        rowDelegate: Rectangle {
            id: row
            required property var modelData
            required property int index
            readonly property string name: root.shown(modelData.name || modelData.project, 60)
            readonly property string detail: {
                // A project too large to list comes as a stub of its slug (`row_cut`, ARCH-025): it
                // can still be chosen by it.
                if (modelData.row_cut)
                    return "too large to list"
                const n = Number(modelData.assets) || 0
                const assets = n === 1 ? "1 asset" : MoneyText.count(n) + " assets"
                return modelData.status ? assets + " · " + root.shown(modelData.status, 24) : assets
            }
            readonly property bool isCurrent: modelData.project === root.current
            width: ListView.view.width
            height: rowText.implicitHeight + 8
            radius: Theme.radius
            color: ListView.isCurrentItem ? Theme.bg : "transparent"
            Accessible.role: Accessible.ListItem
            Accessible.name: name + ", " + detail + (isCurrent ? ", current" : "")
            Accessible.onPressAction: root.choose(modelData.project)

            MouseArea {
                anchors.fill: parent
                onClicked: {
                    row.ListView.view.currentIndex = row.index
                    root.choose(row.modelData.project)
                }
            }

            Column {
                id: rowText
                x: Theme.spacing
                y: 4
                width: parent.width - 2 * Theme.spacing

                Text {
                    width: parent.width
                    text: row.name + (row.isCurrent ? " (current)" : "")
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: Theme.text
                    font.pixelSize: Theme.fontSize
                }
                Text {
                    width: parent.width
                    text: row.detail
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize - 1
                }
            }
        }
    }
}
