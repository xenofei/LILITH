// The Libraries panel (APP-078, Appendix J "Libraries"; P4c-R21): the generic view of the Library
// resources the session can see, the workspace's and your personal ones. On the left the kinds with
// their counts; in the middle the chosen kind's resources with their scope, name and when they were
// updated (ResourceList); on the right the selected one's data as read-only formatted JSON, with
// Rename, Delete and "Show in Explorer" (ResourceView). Kind-specific editors come with the studios.
//
// Its reads start when it is first shown (`shown`, P4c-R18): until then it makes no call and follows
// no topic. Then it reads `resource.list` with no scope (every scope the session can see: only the
// personal one when no workspace is open, and it says so) and follows the `resources` topic: a `saved`
// or `deleted` event reads the list again, and the selected resource again when it is the one changed;
// a `resync_required` or a snapshot reads again too (ToolRead). So does a new workspace, and the core's
// return after a lost connection.
//
// Every call names the resource's kind, id and scope, so it never acts on another resource of the same
// id in the other scope (`resource.ambiguous_scope` is said in words if it comes all the same).
// - Rename reads `resource.get` and saves the same id and data under the new name (`resource.save`);
//   the old file goes to the trash, as every save over a resource does.
// - Delete asks first, in a modal dialog of its own (the core asks only about agents' calls), then
//   calls `resource.delete`: the file goes to the trash, which keeps it for 30 days.
// - "Show in Explorer" selects the file: the scope's folder (the workspace's `library\resources\`, or
//   the personal folder, `personalRoot`) and the path the core returned for it, used only when it is
//   exactly `<kind>/<id>.json` for a kind and id that hold no separator and aren't `.` or `..` (the
//   core builds it from the file's own content). When Explorer can't, the panel says so.
// - A rename sends `data` back as JavaScript has read it, so it refuses, in words, data holding an
//   integer past 2^53, which would come back changed; the data view says such numbers are rounded.
// - A change of workspace closes Delete's question and ends a rename, sending nothing, drops the old
//   workspace's rows at once, and a delete or a rename under way sends and changes nothing for a
//   workspace other than the one it began in. A reconnect to the same workspace is no change.
// - A new read of the list keeps an open rename while its resource is still there; a resource that
//   goes (deleted elsewhere, or missing from the read) closes its question and ends its rename.
// - A blank name is shown and read out as the id.
// Writes need the core (`requiresCore`). Names, kinds, ids and data are untrusted: they go through
// Core.shownText and are drawn as plain text.
pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Templates as T
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "../diagnostics/DiagnosticsText.js" as Words

Rectangle {
    id: root

    required property var core
    required property string title

    // True from the first time the panel is on the screen (visible in front of its tabs, in a shown
    // window), then for good (P4c-R18): the panel's reads start then. Set by its dock.
    property bool shown
    // What reaches Explorer: LilShim, or a test's fake.
    property var shim: LilShim
    // The personal resources folder (`%APPDATA%\LILITH\resources`, as the core has it); "" when it
    // can't be known. A test sets its own.
    property string personalRoot: ShellState.personalResourcesDir()

    // The kinds the core has (lil-core resources::RESOURCE_KINDS), in its order, with their names.
    readonly property var knownKinds: [
        {kind: "swatch", label: "Swatches"},
        {kind: "palette", label: "Palettes"},
        {kind: "prompt_preset", label: "Prompt presets"},
        {kind: "style_preset", label: "Style presets"},
        {kind: "model_profile", label: "Model profiles"},
        {kind: "prompt_brief", label: "Prompt briefs"},
        {kind: "workflow", label: "Workflows"}
    ]

    // resource.list's rows, as the last good read gave them.
    property var resources: []
    // The chosen kind.
    property string selectedKind: "swatch"
    // The selected resource's row, or null.
    property var selected: null
    // resource.get's `structured` for it, or null.
    property var detail: null
    property var detailError: null
    // A rename or a delete is out.
    property bool busy: false
    // A lost connection or a resync: until a read made after it answers, the list may be old.
    property bool reloading: false
    // A read is owed for when the core is back.
    property bool _owed: false
    property var _detailCall: null
    // The row the delete dialog asks about.
    property var _deleting: null
    // Counts the changes of workspace: what began before one sends nothing after it.
    property int _workspaceTurn: 0
    // The workspace's id when last seen ("" for none): the real Core signals `workspaceChanged` with
    // every `ready`, so only another id is a change (review L-4).
    property string _workspaceId
    property int _deletingTurn: 0
    property bool _popupCounted: false

    // The kinds on the left: the known ones, then any other the core listed, each with its count.
    readonly property var kinds: {
        const counts = {}
        for (const r of resources)
            counts[r.kind] = (counts[r.kind] || 0) + 1
        const out = knownKinds.map(k => ({kind: k.kind, label: k.label, count: counts[k.kind] || 0}))
        for (const kind in counts) {
            if (!knownKinds.some(k => k.kind === kind))
                out.push({kind: kind, label: Words.shown(core, kind, 60), count: counts[kind]})
        }
        return out
    }
    readonly property var kindRows: resources.filter(r => r.kind === selectedKind)
    readonly property string selectedKindLabel: {
        const k = kinds.find(k => k.kind === selectedKind)
        return k ? k.label : Words.shown(core, selectedKind, 60)
    }
    readonly property bool noWorkspace: !!core && !core.workspace
    readonly property bool coreReady: !!core && core.connection === "ready"
    // Whether what the list shows is the core's word now.
    readonly property bool fresh: listRead.loaded && !listRead.error && !reloading && coreReady

    // Why the list isn't live, in words; "" when it is.
    readonly property string status: {
        if (!shown || fresh)
            return ""
        const known = listRead.loaded
        if (!coreReady)
            return known ? "The core isn't connected, so this shows what it last said and nothing can be changed now. It is read again when the core is back."
                         : "The core isn't connected, so the resources can't be read yet. They are read when it's back."
        if (listRead.error)
            return "The resources couldn't be read: " + Words.errorText(core, listRead.error)
                   + (known ? " The list shows what the core last said." : "")
        return known ? "Reading the resources again…" : "Reading the resources…"
    }

    readonly property alias banner: panelBanner
    readonly property alias statusLine: statusLine
    readonly property alias listRead: listRead
    readonly property alias readAgainButton: readAgainButton
    readonly property alias scopeLine: scopeLine
    readonly property alias kindList: kindList
    readonly property alias resourceList: resourceList
    readonly property alias view: resourceView
    readonly property alias deleteDialog: deleteDialog
    readonly property alias deleteQuestion: deleteQuestion
    readonly property alias confirmDeleteButton: confirmDeleteButton
    readonly property alias cancelDeleteButton: cancelDeleteButton
    readonly property alias reader: listRead

    // It was said, as a screen reader hears it.
    signal announced(string text)

    color: Theme.surface

    Accessible.role: Accessible.Pane
    Accessible.name: title

    Component.onCompleted: _workspaceId = workspaceId()

    function workspaceId() {
        return core && core.workspace ? String(core.workspace.id) : ""
    }

    function say(text) {
        Accessible.announce(text)
        announced(text)
    }

    function key(row) {
        return row ? row.scope + "/" + row.kind + "/" + row.id : ""
    }

    function sameResource(row, kind, id, scope) {
        return !!row && row.kind === kind && row.id === id && row.scope === scope
    }

    function target(row) {
        return {kind: row.kind, id: row.id, scope: row.scope}
    }

    // The name in quotes, or the id when the name is blank, so it never reads as nothing.
    function shownName(row) {
        const name = typeof row.name === "string" && row.name.trim() !== "" ? row.name : row.id
        return "“" + Words.shown(core, name, 120) + "”"
    }

    function scopeWord(scope) {
        return scope === "workspace" ? "the workspace" : scope === "personal" ? "your personal resources"
                                                                               : Words.shown(core, scope, 40)
    }

    // An ErrorBody in words; `resource.ambiguous_scope` in the panel's own.
    function errorWords(error) {
        if (error && error.code === "resource.ambiguous_scope") {
            const data = error.data || {}
            return "there is a resource with the id " + Words.shown(core, data.id || "", 80)
                   + " in the workspace and in your personal resources, and the core couldn't tell which one was meant."
                   + " Nothing was changed. Read the list again and choose the one you mean."
        }
        return Words.errorText(core, error)
    }

    // resource.list's answer: the rows, and the selection kept on the same resource or ended.
    function applyList(structured) {
        // Through the signal the list may come as a sequence rather than an Array: copied into one.
        const rows = structured && structured.resources ? Array.from(structured.resources) : []
        resources = rows.filter(r => r && typeof r.kind === "string" && typeof r.id === "string")
        if (selected) {
            const still = resources.find(r => key(r) === key(selected)) || null
            if (!still)
                loseSelection()
            else
                selected = still
        }
    }

    // The selected resource is gone (deleted elsewhere, or missing from a new read of the list): its
    // question closes and its rename ends, sending nothing, and if the keyboard was on what goes with
    // it, it goes to the list rather than staying on something hidden.
    function loseSelection() {
        const refocus = focusOnWhatGoes()
        if (deleteDialog.visible && key(_deleting) === key(selected))
            deleteDialog.close()
        select(null)
        if (refocus)
            focusList()
    }

    function chooseKind(kind) {
        if (kind === selectedKind)
            return
        selectedKind = kind
        select(null)
    }

    function select(row) {
        if (key(row) === key(selected))
            return
        selected = row
        readDetail()
    }

    // resource.get for the selected resource; the one before it is dropped.
    function readDetail() {
        if (_detailCall) {
            _detailCall.cancel()
            _detailCall = null
        }
        detail = null
        detailError = null
        if (!selected || !shown)
            return
        const asked = selected
        _detailCall = CoreCall.call(core, "resource.get", target(asked), {
            owner: root,
            ok: r => {
                root._detailCall = null
                if (root.key(asked) === root.key(root.selected))
                    root.detail = r.structured || null
            },
            error: e => {
                root._detailCall = null
                if (root.key(asked) === root.key(root.selected))
                    root.detailError = e
            }
        })
    }

    // Rename: the resource as the core has it now, saved under the new name with the same id and data.
    function rename(name) {
        const row = selected
        if (!row || busy)
            return
        busy = true
        panelBanner.close()
        // A switch before either answer: it changes nothing after it.
        const turn = _workspaceTurn
        const failed = e => {
            root.busy = false
            if (turn !== root._workspaceTurn)
                return
            panelBanner.kind = "danger"
            panelBanner.show(root.shownName(row) + " wasn't renamed: " + root.errorWords(e))
        }
        CoreCall.call(core, "resource.get", target(row), {
            owner: root,
            ok: r => {
                const current = r.structured.resource
                if (turn !== root._workspaceTurn) {
                    root.busy = false
                    return
                }
                if (resourceView.hasRoundedNumbers(current.data)) {
                    root.busy = false
                    panelBanner.kind = "danger"
                    panelBanner.show(root.shownName(row) + " wasn't renamed: this resource holds numbers too large for "
                                     + "LILITH to rename it here safely.")
                    return
                }
                CoreCall.call(root.core, "resource.save",
                              {kind: row.kind, id: row.id, name: name, data: current.data, scope: row.scope}, {
                    owner: root,
                    ok: saved => {
                        root.busy = false
                        // Answered after a switch: nothing here is about the new workspace.
                        if (turn !== root._workspaceTurn)
                            return
                        resourceView.endRename()
                        if (root.key(row) === root.key(root.selected))
                            root.detail = {resource: saved.structured.resource, path: saved.structured.path,
                                           scope: row.scope}
                        root.say("Renamed to “" + Words.shown(root.core, name, 120) + "”.")
                        listRead.request()
                    },
                    error: failed
                })
            },
            error: failed
        })
    }

    function askDelete() {
        if (!selected || busy)
            return
        _deleting = selected
        _deletingTurn = _workspaceTurn
        deleteDialog.open()
    }

    // Only the dialog's "Move to the trash" calls this.
    function deleteNow() {
        const row = _deleting
        const turn = _deletingTurn
        // Untested: a switch closes the dialog first, so no path reaches this with another turn.
        const sameWorkspace = turn === _workspaceTurn
        deleteDialog.close()
        if (!row || !sameWorkspace)
            return
        busy = true
        panelBanner.close()
        CoreCall.call(core, "resource.delete", target(row), {
            owner: root,
            ok: r => {
                root.busy = false
                // Answered after a switch: the list and the keyboard belong to the new workspace now.
                if (turn === root._workspaceTurn)
                    root.afterDelete(row)
                panelBanner.kind = "ok"
                panelBanner.show(root.shownName(row) + " was moved to the trash. It stays there for 30 days.")
                listRead.request()
            },
            error: e => {
                root.busy = false
                panelBanner.kind = "danger"
                panelBanner.show(root.shownName(row) + " wasn't deleted: " + root.errorWords(e))
            }
        })
    }

    // The deleted row goes from the list at once, and the keyboard goes on from where it was: to the
    // next row of the kind (or the last), else the list, else the kinds list.
    function afterDelete(row) {
        const rows = kindRows
        const at = rows.findIndex(r => key(r) === key(row))
        resources = resources.filter(r => key(r) !== key(row))
        if (key(row) !== key(selected))
            return
        const left = kindRows
        select(left.length > 0 ? left[Math.min(Math.max(at, 0), left.length - 1)] : null)
        focusList()
    }

    // The keyboard to the resource list, or to the kinds list when that isn't shown.
    function focusList() {
        if (resourceList.visible)
            resourceList.forceActiveFocus(Qt.TabFocusReason)
        else
            kindList.forceActiveFocus(Qt.TabFocusReason)
    }

    // Whether the keyboard is on something that goes with the selected resource: the detail column
    // (the rename field and its buttons, Rename, Delete, Show in Explorer, the data) or the delete
    // question. The lists and "Read again" stay, and so does the keyboard on them.
    function focusOnWhatGoes() {
        for (let item = root.Window.activeFocusItem; item; item = item.parent) {
            if (item === resourceView || item === deleteDialog.contentItem)
                return true
            if (item === root)
                return false
        }
        return false
    }

    // Whether a part of a path the core gave is a plain name: not empty, no separator or drive colon,
    // not `.` or `..`.
    function plainPart(part) {
        return typeof part === "string" && part !== "" && part !== "." && part !== ".." && !/[\\/:]/.test(part)
    }

    // The core's path for `row` when it is the one it must be, `<kind>/<id>.json`; "" otherwise.
    function trustedPath(row, relative) {
        if (!plainPart(row.kind) || !plainPart(row.id))
            return ""
        return relative === row.kind + "/" + row.id + ".json" ? relative : ""
    }

    // The file's full path: its scope's folder and the path the core returned for it; "" when the
    // folder isn't known.
    function filePath(row, relative) {
        let base = ""
        if (row.scope === "workspace")
            base = core.workspace && core.workspace.path ? core.workspace.path + "/library/resources/" : ""
        else if (row.scope === "personal")
            base = personalRoot !== "" ? personalRoot + (/[\\/]$/.test(personalRoot) ? "" : "/") : ""
        return base === "" ? "" : base + relative
    }

    function showInExplorer() {
        const row = selected
        if (!row || !detail)
            return
        const relative = trustedPath(row, detail.path)
        const path = relative === "" ? "" : filePath(row, relative)
        panelBanner.kind = "warning"
        if (relative === "") {
            panelBanner.show("Explorer can't show " + shownName(row) + ": the core gave a place for its file that "
                             + "isn't its own, so LILITH doesn't open it.")
        } else if (path === "") {
            panelBanner.show("Explorer can't show " + shownName(row) + ": LILITH can't tell where the folder of "
                             + scopeWord(row.scope) + " is.")
        } else if (!shim.showInExplorer(path)) {
            panelBanner.show("Explorer can't show " + Words.shown(core, path, 260)
                             + ": the file has moved or been deleted since, or Explorer didn't start.")
        }
    }

    function _holdShortcuts(on) {
        if (_popupCounted !== on) {
            _popupCounted = on
            OpenPrompts.count += on ? 1 : -1
        }
    }

    Component.onDestruction: _holdShortcuts(false)

    ToolRead {
        id: listRead
        core: root.core
        tool: "resource.list"
        // Every page (ARCH-025): a resource is its scope, kind and id.
        pagesOf: "resources"
        rowId: r => root.key(r)
        topic: "resources"
        active: root.shown
        onTopicEvent: data => {
            if (!data || (data.kind !== "saved" && data.kind !== "deleted"))
                return
            listRead.request()
            if (root.sameResource(root.selected, data.resource_kind, data.id, data.scope)) {
                if (data.kind === "deleted")
                    root.loseSelection()
                else if (!root.busy)
                    root.readDetail()
            }
        }
        onReloading: root.reloading = true
        onAnswered: (structured, current) => {
            // A read that began before a change of workspace (see onWorkspaceChanged) holds the old
            // workspace's rows: not applied, and the read that follows it is.
            if (!current)
                return
            root.reloading = false
            root.applyList(structured)
        }
    }

    Connections {
        target: root.core
        function onConnectionChanged() {
            if (root.core.connection === "ready") {
                if (root._owed && listRead.loaded && !listRead.error) {
                    listRead.request()
                    root.readDetail()
                }
                root._owed = false
            } else {
                root._owed = true
                root.reloading = true
            }
        }
        function onWorkspaceChanged() {
            const id = root.workspaceId()
            if (id === root._workspaceId)
                return
            root._workspaceId = id
            root._workspaceTurn++
            // What was open for the old workspace ends, sending nothing. If the keyboard was on what
            // goes with the selection, it goes to the list rather than staying on something hidden.
            const refocus = root.focusOnWhatGoes()
            if (deleteDialog.visible)
                deleteDialog.close()
            resourceView.cancelRename()
            // The old workspace's rows go at once, so none can be chosen, renamed or deleted before
            // the new list answers; personal ones belong to no workspace and stay.
            root.resources = root.resources.filter(r => r.scope !== "workspace")
            // A list read still out began for the old workspace: its answer comes as not current, is
            // not applied, and ToolRead reads again (ToolRead's own mark for a state changed under
            // an open read). The detail read needs nothing: select(null) cancels it.
            listRead.eventApplied()
            if (!root.shown)
                return
            root.select(null)
            root.reloading = true
            listRead.request()
            if (refocus)
                root.focusList()
        }
    }

    LBanner {
        id: panelBanner
        width: parent.width
    }

    Column {
        id: topLines
        anchors.top: panelBanner.visible ? panelBanner.bottom : parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: Theme.spacing
        spacing: Theme.spacing / 2

        Row {
            width: parent.width
            visible: root.status !== ""
            spacing: Theme.spacing

            LineText {
                id: statusLine
                width: parent.width - (readAgainButton.visible ? readAgainButton.width + parent.spacing : 0)
                anchors.verticalCenter: parent.verticalCenter
                tone: listRead.error ? "warning" : "muted"
                text: root.status
            }

            LButton {
                id: readAgainButton
                visible: !!listRead.error && root.coreReady
                requiresCore: true
                text: "Read again"
                onClicked: listRead.request()
            }
        }

        LineText {
            id: scopeLine
            visible: root.shown && root.noWorkspace
            tone: "muted"
            text: "No workspace is open, so these are your personal resources."
        }
    }

    Item {
        id: columns
        anchors.top: topLines.height > 0 ? topLines.bottom : (panelBanner.visible ? panelBanner.bottom : parent.top)
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Theme.spacing

        readonly property real kindsWidth: Math.min(220, Math.max(160, width * 0.2))
        readonly property real listWidth: Math.min(380, Math.max(220, width * 0.3))

        Text {
            id: kindsHeading
            width: columns.kindsWidth
            text: "Kinds"
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            font.bold: true
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }

        ListView {
            id: kindList
            anchors.top: kindsHeading.bottom
            anchors.topMargin: Theme.spacing / 2
            anchors.bottom: parent.bottom
            width: columns.kindsWidth
            clip: true
            activeFocusOnTab: true
            boundsBehavior: Flickable.StopAtBounds
            highlightMoveDuration: 0
            spacing: 2

            property bool _placing: false

            // The current row follows the chosen kind; nothing done here counts as a choice.
            function place() {
                _placing = true
                if (model !== root.kinds)
                    model = root.kinds
                currentIndex = root.kinds.findIndex(k => k.kind === root.selectedKind)
                _placing = false
            }

            Component.onCompleted: place()

            Connections {
                target: root
                function onKindsChanged() { kindList.place() }
                function onSelectedKindChanged() { kindList.place() }
            }

            Accessible.role: Accessible.List
            Accessible.name: "Resource kinds"

            onCurrentIndexChanged: {
                if (!_placing && currentIndex >= 0 && currentIndex < root.kinds.length)
                    root.chooseKind(root.kinds[currentIndex].kind)
            }

            // Home and End: the first and the last kind.
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Home && count > 0)
                    currentIndex = 0
                else if (event.key === Qt.Key_End && count > 0)
                    currentIndex = count - 1
                else
                    return
                event.accepted = true
            }

            delegate: Rectangle {
                id: kindRow
                required property var modelData
                required property int index

                width: ListView.view.width
                height: kindText.implicitHeight + Theme.spacing
                radius: Theme.radius
                color: ListView.isCurrentItem ? Theme.surfaceRaised : "transparent"
                border.width: ListView.isCurrentItem && kindList.activeFocus ? Theme.focusWidth : 0
                border.color: Theme.focus

                Accessible.role: Accessible.ListItem
                // No count before the list has been read: a 0 then would say there are none.
                Accessible.name: listRead.loaded ? modelData.label + ", " + modelData.count : modelData.label
                Accessible.selected: ListView.isCurrentItem

                Text {
                    id: kindText
                    x: Theme.spacing
                    y: Theme.spacing / 2
                    width: parent.width - countText.width - 3 * Theme.spacing
                    text: kindRow.modelData.label
                    textFormat: Text.PlainText
                    color: Theme.text
                    font.pixelSize: Theme.fontSize
                    font.bold: kindRow.ListView.isCurrentItem
                    elide: Text.ElideRight
                }

                Text {
                    id: countText
                    anchors.right: parent.right
                    anchors.rightMargin: Theme.spacing
                    y: Theme.spacing / 2
                    text: listRead.loaded ? String(kindRow.modelData.count) : ""
                    textFormat: Text.PlainText
                    color: kindRow.modelData.count > 0 ? Theme.text : Theme.textMuted
                    font.pixelSize: Theme.fontSize
                }

                MouseArea {
                    anchors.fill: parent
                    onClicked: {
                        kindList.forceActiveFocus(Qt.MouseFocusReason)
                        root.chooseKind(kindRow.modelData.kind)
                    }
                }
            }
        }

        Rectangle {
            id: firstRule
            x: columns.kindsWidth + Theme.spacing
            width: 1
            height: parent.height
            color: Theme.surfaceRaised
        }

        Text {
            id: listHeading
            x: firstRule.x + 1 + Theme.spacing
            width: columns.listWidth
            text: root.selectedKindLabel
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            font.bold: true
            elide: Text.ElideRight
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }

        ResourceList {
            id: resourceList
            x: listHeading.x
            anchors.top: listHeading.bottom
            anchors.topMargin: Theme.spacing / 2
            anchors.bottom: parent.bottom
            width: columns.listWidth
            core: root.core
            rows: root.kindRows
            label: root.selectedKindLabel
            selectedKey: root.key(root.selected)
            emptyText: !listRead.loaded ? ""
                       : root.selectedKindLabel + ": none yet"
                         + (root.noWorkspace ? " in your personal resources." : " in the workspace or your personal resources.")
            onSelected: row => root.select(row)
        }

        Rectangle {
            id: secondRule
            x: resourceList.x + resourceList.width + Theme.spacing
            width: 1
            height: parent.height
            color: Theme.surfaceRaised
        }

        ResourceView {
            id: resourceView
            x: secondRule.x + 1 + Theme.spacing
            width: parent.width - x
            height: parent.height
            core: root.core
            row: root.selected
            detail: root.detail
            problem: root.detailError ? "This resource couldn't be read: " + root.errorWords(root.detailError) : ""
            kindLabel: root.selectedKindLabel
            hasRows: root.kindRows.length > 0
            renaming: root.busy
            onRenameAsked: name => root.rename(name)
            onDeleteAsked: root.askDelete()
            onExplorerAsked: root.showInExplorer()
        }
    }

    // Delete's own question: the core asks only about agents' calls. Cancel has the focus first;
    // Escape is Cancel. Only "Move to the trash" calls resource.delete.
    T.Popup {
        id: deleteDialog
        parent: root.Window.contentItem
        modal: true
        focus: true
        closePolicy: T.Popup.CloseOnEscape
        x: parent ? Math.round((parent.width - width) / 2) : 0
        y: parent ? Math.round((parent.height - height) / 2) : 0
        width: parent ? Math.min(parent.width - 40, 480) : 480
        padding: 2 * Theme.spacing
        contentHeight: deleteColumn.implicitHeight
        height: contentHeight + topPadding + bottomPadding

        T.Overlay.modal: Rectangle {
            color: Qt.rgba(0, 0, 0, 0.5)
        }

        background: Rectangle {
            color: Theme.surface
            border.color: Theme.surfaceRaised
            radius: Theme.radius
        }

        onOpened: {
            root._holdShortcuts(true)
            cancelDeleteButton.forceActiveFocus(Qt.TabFocusReason)
        }
        onClosed: {
            root._holdShortcuts(false)
            root._deleting = null
            if (resourceView.deleteButton.visible && resourceView.deleteButton.enabled)
                resourceView.deleteButton.forceActiveFocus(Qt.TabFocusReason)
        }

        Column {
            id: deleteColumn
            width: deleteDialog.availableWidth
            spacing: Theme.spacing

            Accessible.role: Accessible.Dialog
            Accessible.name: "Delete a resource"

            Text {
                id: deleteQuestion
                width: parent.width
                text: root._deleting ? "Move " + root.shownName(root._deleting) + " to the trash?" : ""
                textFormat: Text.PlainText
                color: Theme.text
                font.pixelSize: Theme.fontSize + 1
                font.bold: true
                wrapMode: Text.Wrap
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            Text {
                width: parent.width
                text: !root._deleting ? ""
                      : "It goes from " + root.scopeWord(root._deleting.scope)
                        + " to the trash, which keeps it for 30 days; it can be restored from there."
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
                wrapMode: Text.Wrap
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            Row {
                spacing: Theme.spacing

                LButton {
                    id: cancelDeleteButton
                    text: "Cancel"
                    onClicked: deleteDialog.close()
                }

                LButton {
                    id: confirmDeleteButton
                    text: "Move to the trash"
                    core: root.core
                    requiresCore: true
                    onClicked: root.deleteNow()
                }
            }
        }
    }
}
