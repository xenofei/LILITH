// "Open from LILITH" (APP-010; Appendix J "Shared dialogs"): the shared dialog that finds something
// to open. It knows no routing: its caller makes it at first use, sets `core` and `opener`, opens
// it, and hands what `chosen(refOrPath)` gives to the shell (`shell.openTarget`). The Asset
// browser's toolbar and Home open it.
//
// - A search field, which waits for a pause in the typing as the browser's does (300 ms, the text
//   trimmed), and a type choice: "All types", then the types the list's facets have named since
//   the dialog opened.
// - The results: one AssetListModel over every project (source `all`), made only while the dialog
//   is open, so it costs nothing idle. Only its first page is shown; when there are more, a line
//   says "Search to narrow the list.". One tab stop; the arrow keys move in it.
// - For the asset chosen, "Version or take": its approved version first (the default), its other
//   sealed versions, then the takes of its open rounds, read with one AssetDetail that is active
//   only while an asset is chosen. A version's ref is the one the core gives; a take's is
//   `lil://<ws>/<project>/<asset_id>@candidate/<run_id>/<file>`.
// - "Open" (the default: Return in the search field or the list) emits `chosen` with that ref and
//   closes. "Loose file…" opens the native file dialog (a Loader, as DiagnosticsPanel's) and emits
//   `chosen` with the local path picked. Cancel and Escape close it; the focus goes back to
//   `opener` (after a choice the open request moves it).
// Every name shown is plain text through Core.shownText. While it is open the shell's app-wide
// shortcuts wait (OpenPrompts), and nothing typed in it reaches a panel's keys (it isn't in a
// panel's focus chain).
import QtQuick
import QtQuick.Controls.Basic as QQC
import QtQuick.Dialogs
import QtQuick.Templates as T
import QtQml.Models
import Lilith.Core
import Lilith.UiKit
import "../core/StatusWords.js" as StatusWords

T.Popup {
    id: root

    property var core: null
    // Where the keyboard goes back to when it closes.
    property Item opener: null

    readonly property string title: "Open from LILITH"
    readonly property string allTypesText: "All types"

    // The list while open (an AssetListModel), else null.
    readonly property var list: listMaker.object
    // The first page's rows, as AssetListModel.get gives them.
    property var rows: []
    // There are more matches than the first page shows.
    readonly property bool more: !!list && list.loaded && list.total > rows.length
    // The search and the type asked (the type "" for all of them).
    property string searchText
    property string typeText
    // The types the facets have named since it opened, in the order they came.
    property var types: []
    // The asset chosen (its row), or null.
    readonly property var chosenRow: resultList.currentIndex >= 0 && resultList.currentIndex < rows.length
                                     ? rows[resultList.currentIndex] : null
    readonly property string chosenKey: chosenRow ? keyOf(chosenRow.ref) : ""
    // The versions and takes of the asset chosen: [{text, ref}], the approved version first.
    property var choices: []
    readonly property string chosenRef: choiceBox.currentIndex >= 0 && choiceBox.currentIndex < choices.length
                                        ? choices[choiceBox.currentIndex].ref : ""

    readonly property alias searchField: searchField
    readonly property alias typeBox: typeBox
    readonly property alias resultList: resultList
    readonly property alias choiceBox: choiceBox
    readonly property alias openButton: openButton
    readonly property alias looseButton: looseButton
    readonly property alias cancelButton: cancelButton
    readonly property alias fileDialog: fileLoader
    readonly property alias detail: detail

    signal chosen(string refOrPath)

    // `lil://<ws>/<project>/<asset_id>` of a ref, or "".
    function keyOf(ref) {
        const m = /^(?:lil|ww):\/\/([^\/]+)\/([^\/@#]+)\/([^\/@#]+)/.exec(String(ref || ""))
        return m ? "lil://" + m[1] + "/" + m[2] + "/" + m[3] : ""
    }

    function shown(text, max) {
        return Core.shownText(text === undefined || text === null ? "" : String(text), max)
    }

    // "Open": the version or take chosen.
    function openChosen() {
        if (chosenRef === "" || !openButton.enabled)
            return
        const ref = chosenRef
        _choosing = true
        close()
        chosen(ref)
    }

    // "Loose file…": the native dialog.
    function chooseLooseFile() {
        if (fileLoader.item)
            fileLoader.item.open()
        else
            fileLoader.active = true
    }

    // The file picked in the native dialog (a URL): its local path, then closed.
    function chooseLoose(url) {
        const path = localPath(url)
        if (path === "")
            return
        _choosing = true
        close()
        chosen(path)
    }

    // `file:///D:/x` → `D:/x`, `file://server/share/x` → `//server/share/x`.
    function localPath(url) {
        const s = String(url || "")
        if (s.startsWith("file:///"))
            return decodeURIComponent(s.slice(8))
        if (s.startsWith("file://"))
            return "//" + decodeURIComponent(s.slice(7))
        return s
    }

    function _readRows() {
        const out = []
        const l = list
        if (l) {
            const n = l.rowCount()
            for (let i = 0; i < n; ++i) {
                const r = l.get(i)
                if (r)
                    out.push(r)
            }
        }
        const kept = chosenKey
        rows = out
        // The asset chosen stays chosen while it is listed.
        const at = kept !== "" ? out.findIndex(r => keyOf(r.ref) === kept) : -1
        resultList.currentIndex = at >= 0 ? at : out.length > 0 ? 0 : -1
    }

    function _readTypes() {
        let f = null
        try {
            f = list && list.facetsJson !== "" ? JSON.parse(list.facetsJson) : null
        } catch (e) {
            f = null
        }
        const named = f && Array.isArray(f.type) ? f.type.map(e => e && e.value).filter(v => typeof v === "string" && v !== "") : []
        const next = types.slice()
        for (const t of named) {
            if (next.indexOf(t) < 0)
                next.push(t)
        }
        if (next.length !== types.length)
            types = next
    }

    function _readChoices() {
        const out = []
        const row = chosenRow
        if (row && detail.assetRef === chosenKey) {
            const approved = row.approved_version ? String(row.approved_version) : ""
            const versions = []
            for (let i = 0; i < detail.versions.rowCount(); ++i) {
                const v = detail.versions.get(i)
                if (v && v.ref)
                    versions.push(v)
            }
            const first = versions.filter(v => String(v.version) === approved)
            for (const v of first.concat(versions.filter(v => String(v.version) !== approved)))
                out.push({text: "Version " + shown(v.version, 40) + (String(v.version) === approved ? ", approved" : ""),
                          ref: String(v.ref)})
            for (let i = 0; i < detail.takes.rowCount(); ++i) {
                const t = detail.takes.get(i)
                if (!t || !t.open || !t.run_id || !t.file)
                    continue
                out.push({text: "Take " + t.take + " of round " + t.round + " (" + shown(t.file, 80) + ")",
                          ref: chosenKey + "@candidate/" + t.run_id + "/" + t.file})
            }
        }
        choices = out
        choiceBox.currentIndex = out.length > 0 ? 0 : -1
    }

    // Closed by a choice: the open request moves the keyboard, not the dialog.
    property bool _choosing: false
    property bool _held: false
    function _hold(on) {
        if (_held !== on) {
            _held = on
            OpenPrompts.count += on ? 1 : -1
        }
    }

    Component.onDestruction: _hold(false)

    onChosenKeyChanged: _readChoices()

    objectName: "openFromLilithDialog"
    modal: true
    focus: true
    closePolicy: T.Popup.CloseOnEscape
    x: parent ? Math.round((parent.width - width) / 2) : 0
    y: parent ? Math.round((parent.height - height) / 2) : 0
    width: parent ? Math.min(parent.width - 40, 520) : 520
    padding: 2 * Theme.spacing
    contentHeight: column.implicitHeight
    height: contentHeight + topPadding + bottomPadding

    T.Overlay.modal: Rectangle {
        color: Qt.rgba(0, 0, 0, 0.5)
    }

    background: Rectangle {
        color: Theme.surface
        border.color: Theme.surfaceRaised
        radius: Theme.radius
    }

    onAboutToShow: {
        searchWait.stop()
        searchField.text = ""
        searchText = ""
        typeText = ""
        types = []
        rows = []
        choices = []
        typeBox.currentIndex = 0
    }
    onOpened: {
        _hold(true)
        searchField.forceActiveFocus(Qt.TabFocusReason)
    }
    onClosed: {
        _hold(false)
        searchWait.stop()
        if (!_choosing && opener)
            opener.forceActiveFocus(Qt.OtherFocusReason)
        _choosing = false
    }

    // The list, only while the dialog shows.
    Instantiator {
        id: listMaker
        active: root.visible
        AssetListModel {
            core: root.core
            source: "all"
            filtersJson: JSON.stringify(Object.assign({}, root.searchText !== "" ? {text: root.searchText} : {},
                                                      root.typeText !== "" ? {type: root.typeText} : {}))
            sortJson: JSON.stringify({field: "asset_id", dir: "asc"})
            onLoadedChanged: root._readRows()
            onModelReset: root._readRows()
            onRowsInserted: root._readRows()
            onRowsRemoved: root._readRows()
            onFacetsJsonChanged: root._readTypes()
        }
        onObjectChanged: root._readRows()
    }

    // The versions and takes of the asset chosen.
    AssetDetail {
        id: detail
        core: root.core
        assetRef: root.chosenKey
        active: root.visible && root.chosenKey !== ""
        onLoadedChanged: root._readChoices()
    }
    Connections {
        target: detail.versions
        function onModelReset() { root._readChoices() }
        function onRowsInserted() { root._readChoices() }
        function onRowsRemoved() { root._readChoices() }
        function onDataChanged() { root._readChoices() }
    }
    Connections {
        target: detail.takes
        function onModelReset() { root._readChoices() }
        function onRowsInserted() { root._readChoices() }
        function onRowsRemoved() { root._readChoices() }
        function onDataChanged() { root._readChoices() }
    }

    // The search waits for a pause in the typing, as the browser's.
    Timer {
        id: searchWait
        interval: 300
        onTriggered: {
            const text = searchField.text.trim()
            if (root.searchText !== text)
                root.searchText = text
        }
    }

    Column {
        id: column
        width: root.availableWidth
        spacing: Theme.spacing

        Accessible.role: Accessible.Dialog
        Accessible.name: root.title

        Text {
            objectName: "openTitle"
            width: parent.width
            text: root.title
            textFormat: Text.PlainText
            elide: Text.ElideRight
            maximumLineCount: 1
            color: Theme.text
            font.pixelSize: Theme.fontSize + 1
            font.bold: true
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }

        Row {
            width: parent.width
            spacing: Theme.spacing

            LTextField {
                id: searchField
                objectName: "openSearch"
                width: parent.width - typeBox.width - Theme.spacing
                label: "Search assets"
                placeholderText: "Search"
                onTextEdited: searchWait.restart()
                onAccepted: root.openChosen()
                Keys.onDownPressed: resultList.forceActiveFocus(Qt.TabFocusReason)
            }

            LComboBox {
                id: typeBox
                objectName: "openType"
                width: 170
                label: "Type"
                model: [root.allTypesText].concat(root.types.map(t => root.shown(t, 60)))
                onActivated: index => root.typeText = index > 0 && index <= root.types.length
                                                      ? String(root.types[index - 1]) : ""
            }
        }

        ListView {
            id: resultList
            objectName: "openResults"
            width: parent.width
            height: 240
            clip: true
            activeFocusOnTab: true
            boundsBehavior: Flickable.StopAtBounds
            model: root.rows
            currentIndex: -1
            highlightMoveDuration: 0

            Accessible.role: Accessible.List
            Accessible.name: "Assets"

            Keys.onReturnPressed: root.openChosen()
            Keys.onEnterPressed: root.openChosen()

            QQC.ScrollBar.vertical: QQC.ScrollBar {}

            delegate: Rectangle {
                id: row
                required property var modelData
                required property int index
                readonly property string nameText: root.shown(modelData.asset_id, 80)
                readonly property string whereText: root.shown(modelData.project, 60) + " · "
                                                    + root.shown(modelData.type, 40) + " · " + StatusWords.word(modelData.status, root.shown, 40)

                width: ListView.view.width
                height: rowText.implicitHeight + Theme.spacing
                color: ListView.isCurrentItem ? Theme.surfaceRaised : "transparent"
                radius: Theme.radius

                Accessible.role: Accessible.ListItem
                Accessible.name: nameText + ", " + whereText

                Text {
                    id: rowText
                    x: Theme.spacing / 2
                    y: Theme.spacing / 2
                    width: parent.width - Theme.spacing
                    text: row.nameText + "   " + row.whereText
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    maximumLineCount: 1
                    color: Theme.text
                    font.pixelSize: Theme.fontSize
                }

                TapHandler {
                    onTapped: resultList.currentIndex = row.index
                    onDoubleTapped: {
                        resultList.currentIndex = row.index
                        root.openChosen()
                    }
                }
            }
        }

        Text {
            objectName: "openListLine"
            width: parent.width
            visible: text !== ""
            text: !root.list || !root.list.loaded ? (root.list && root.list.error ? "The list couldn't be read." : "Reading the list…")
                  : root.rows.length === 0 ? "Nothing matches." : root.more ? "Search to narrow the list." : ""
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 2
            elide: Text.ElideRight
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 1
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Text {
            width: parent.width
            text: "Version or take"
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 1
        }

        LComboBox {
            id: choiceBox
            objectName: "openChoice"
            width: parent.width
            label: "Version or take"
            enabled: root.choices.length > 0
            textRole: "text"
            model: root.choices
        }

        Text {
            objectName: "openChoiceLine"
            width: parent.width
            visible: text !== ""
            text: !root.chosenRow ? "" : !detail.loaded ? "Reading its versions and takes…"
                  : root.choices.length === 0 ? "This asset has no version or take to open yet." : ""
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 2
            elide: Text.ElideRight
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 1
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Row {
            spacing: Theme.spacing

            LButton {
                id: looseButton
                objectName: "openLooseFile"
                text: "Loose file…"
                Accessible.description: "Picks a file with the system's file dialog"
                onClicked: root.chooseLooseFile()
            }

            LButton {
                id: cancelButton
                objectName: "openCancel"
                text: "Cancel"
                onClicked: root.close()
            }

            LButton {
                id: openButton
                objectName: "openOpen"
                text: "Open"
                primary: true
                enabled: root.chosenRef !== ""
                onClicked: root.openChosen()
            }
        }
    }

    Loader {
        id: fileLoader
        active: false
        sourceComponent: FileDialog {
            title: "Open a loose file"
            fileMode: FileDialog.OpenFile
            onAccepted: root.chooseLoose(selectedFile)
        }
        onLoaded: item.open()
    }
}
