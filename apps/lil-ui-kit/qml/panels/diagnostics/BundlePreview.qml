// The diagnostics bundle's redaction preview (QA-121; PDF-R17, PDF-R18; Appendix M "Bundles and
// the redaction preview"). The Diagnostics panel opens it with `diagnostics.bundle`'s preview
// answer; nothing is written outside the diagnostics folder until you save.
//
// - The files: each file of the bundle once, with how many things were removed from it, by kind.
// - The file opened: every line of it exactly as it will be saved (BundleReader reads it off the GUI
//   thread; nothing is cut, and a character you couldn't see is shown as ⟨U+XXXX⟩), each removed
//   span marked in place, and a line the full form holds otherwise marked at its left.
// - The search box: every line of the bundle that holds what you type, ignoring case, such as
//   your name or a project's title. BundleReader searches the files in this process; what you type
//   is never logged, stored or sent.
// - The save step: the form (the full form is previewed again, with its warning), where the zip
//   goes (the diagnostics folder, or a file you pick), and before anything is written the
//   warnings: a folder another program syncs to the cloud, or one the core couldn't judge
//   (`diagnostics.bundle_destination`), and on every save, of either form, that a bundle attached
//   to a public issue can be downloaded by anyone. It asks you to check the preview, and never says
//   the bundle holds no names. "Back" returns to the preview; "Save" writes the zip (`diagnostics.bundle_save`).
// - Making the other form and saving are long calls (PDF-R22): after `slowWaitMs` with no answer the
//   save step says so (SlowWaitLine, PDF-R23). "Stop waiting" keeps the form there is, and removes
//   the other when it comes; a save can only be hidden, as the zip may still be written.
// - "Discard" removes the preview (`diagnostics.bundle_discard`); a save removes it too, once the
//   zip is written.
//
// The panel shows nothing of its own under it (DiagnosticsPanel): what the preview leaves empty
// takes no click for something else. The keyboard focus stays on something that shows as its parts
// come and go: the save step's first control, "Save…" on the way back, the search box once no
// line is found.
pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Dialogs
import Lilith.Core
import Lilith.UiKit
import "DiagnosticsText.js" as Words

Rectangle {
    id: root

    required property var core

    // The core's preview answer ({preview, dir, form, warning?, files}), or null while closed.
    property var preview: null
    // The finding the bundle is made from (QA-120), or "": a preview of the other form keeps it.
    property string finding
    // That finding's title, for the line that says so; "" for a bundle of everything.
    property string findingTitle
    // The file opened, by its index in `preview.files`.
    property int selected: 0
    // The file opened as BundleReader read it: [{text, marks: [{start, len, kind}], differs}].
    property var lines: []
    property bool reading: false
    property string readFailed
    // The search's last answer.
    property var hits: []
    property int moreHits: 0
    property string searchedFor
    property bool searching: false
    // The save step: shown, where the zip goes ("" for the diagnostics folder), and whether that
    // folder is synced (null until answered, "unknown" when the core couldn't tell).
    property bool saveStep: false
    property string destination
    property var synced: null
    property bool busy: false
    // Busy with the save, not with a change of form.
    property bool saving: false
    // What has waited `slowWaitMs` (CoreCall.SLOW_WAIT_MS; a test sets less): "form", "save" or "".
    property string slowFor
    property int slowWaitMs: CoreCall.SLOW_WAIT_MS

    readonly property bool opened: preview !== null
    readonly property var files: preview ? preview.files || [] : []
    readonly property string form: preview ? String(preview.form || "shareable") : "shareable"
    readonly property var file: selected >= 0 && selected < files.length ? files[selected] : null
    // Every file's counts together.
    readonly property var totals: {
        const all = {}
        for (const f of files) {
            for (const k in (f.redactions || {}))
                all[k] = (all[k] || 0) + f.redactions[k]
        }
        return all
    }

    readonly property alias fileList: fileList
    readonly property alias lineView: lineView
    readonly property alias searchField: searchField
    readonly property alias hitList: hitList
    readonly property alias reader: reader
    readonly property alias saveButton: saveButton
    readonly property alias discardButton: discardButton
    readonly property alias confirmSaveButton: confirmSaveButton
    readonly property alias backButton: backButton
    readonly property alias fullForm: fullForm
    readonly property alias chooseButton: chooseButton
    readonly property alias folderButton: folderButton
    readonly property alias warnings: warnings
    readonly property alias slowLine: slowLine
    readonly property alias banner: previewBanner
    readonly property alias saveDialog: dialogLoader

    // The zip was written: the core's answer ({path, bytes, files, redactions}), in `form`, to a
    // folder that is `synced` (true, false or "unknown").
    signal saved(var result, var synced, string form)
    // The preview is gone (discarded, or saved and removed).
    signal closed()

    visible: opened
    color: Theme.surface

    Accessible.role: Accessible.Pane
    Accessible.name: "Diagnostics bundle preview"

    // Shows `answer`, a preview the core made, with an empty search box; the zip goes to the
    // diagnostics folder again unless `keepDestination` (a switch of form keeps the file picked).
    // The focus stays where it is: the panel gives it to the preview (`takeFocus`) when it may.
    function open(answer, keepDestination) {
        preview = answer
        selected = 0
        hits = []
        moreHits = 0
        searchedFor = ""
        searchField.text = ""
        searchDelay.stop()
        if (!keepDestination)
            destination = ""
        saveStep = false
        synced = null
        ++_asked
        fullForm.checked = Qt.binding(() => root.form === "full")
        previewBanner.close()
        fileList.currentIndex = 0
        readFile()
    }

    // Gives the keyboard focus to the file list, the preview's first part.
    function takeFocus() {
        fileList.forceActiveFocus(Qt.OtherFocusReason)
    }

    function readFile() {
        _goToLine = -1
        lines = []
        readFailed = ""
        if (!file)
            return
        reading = true
        root._readRequest = reader.open(String(preview.dir), String(file.name))
    }

    function select(index) {
        if (index === selected)
            return
        selected = index
        readFile()
    }

    // Searches the bundle's files for `text`.
    function search(text) {
        searchedFor = text
        hits = []
        moreHits = 0
        if (!preview || text === "") {
            searching = false
            return
        }
        searching = true
        root._searchRequest = reader.search(String(preview.dir), JSON.stringify(files.map(f => String(f.name))),
                                            form === "full", text)
    }

    // A hit's file opened at its line, once it is read: another file chosen meanwhile forgets it
    // (readFile).
    function showHit(hit) {
        const index = files.findIndex(f => String(f.name) === hit.file)
        if (index < 0)
            return
        fileList.currentIndex = index
        _goToLine = hit.line - 1
        if (!reading)
            goToLine()
    }

    // Shows the line a hit named, once: the next file opens at its top.
    function goToLine() {
        if (_goToLine < 0)
            return
        lineView.currentIndex = _goToLine
        lineView.positionViewAtIndex(_goToLine, ListView.Center)
        _goToLine = -1
    }

    function problem(text) {
        previewBanner.kind = "danger"
        previewBanner.show(text)
    }

    // Whether the keyboard focus is in the preview: only then does a part that goes hand it on,
    // so focus in another panel stays there.
    function holdsFocus() {
        for (let i = Window.activeFocusItem; i; i = i.parent) {
            if (i === root)
                return true
        }
        return false
    }

    // The save step, asking at once where the zip would go.
    function startSave() {
        const held = holdsFocus()
        saveStep = true
        if (held)
            (fullForm.enabled ? fullForm : chooseButton).forceActiveFocus(Qt.TabFocusReason)
        askDestination()
    }

    // Back to the files.
    function leaveSave() {
        const held = holdsFocus()
        saveStep = false
        if (held)
            saveButton.forceActiveFocus(Qt.TabFocusReason)
    }

    // Asks whether the folder picked is synced; only the last one asked is answered for.
    function askDestination() {
        synced = null
        const asked = ++_asked
        const args = destination !== "" ? {to: destination} : {}
        CoreCall.call(core, "diagnostics.bundle_destination", args, {
            owner: root,
            ok: r => {
                if (asked !== root._asked)
                    return
                const synced = r.structured ? r.structured.synced : null
                root.synced = typeof synced === "boolean" ? synced : "unknown"
            },
            error: e => {
                if (asked !== root._asked)
                    return
                root.synced = "unknown"
                root.problem("Whether that folder is synced can't be told: " + Words.errorText(root.core, e, false))
            }
        })
    }

    // The full form, or the shareable form again: a new preview of it, the old one removed.
    function chooseForm(full) {
        const wanted = full ? "full" : "shareable"
        if (!preview || wanted === form || busy)
            return
        busy = true
        const asked = ++_formAsked
        const old = String(preview.preview)
        const args = {preview: true, form: wanted}
        if (finding !== "")
            args.finding = finding
        CoreCall.call(core, "diagnostics.bundle", args, {
            owner: root,
            slowAfterMs: root.slowWaitMs,
            slow: () => {
                if (asked === root._formAsked)
                    root.slowFor = "form"
            },
            ok: r => {
                const made = Words.isPreview(r.structured)
                if (asked !== root._formAsked) {
                    if (made)
                        root.discardQuietly(String(r.structured.preview))
                    return
                }
                if (!made) {
                    root.stopForm()
                    root.problem("The " + wanted + " bundle wasn't made: " + Words.cutPreviewLine)
                    return
                }
                root._ended(fullForm)
                root.discardQuietly(old)
                const step = root.saveStep
                root.open(r.structured, true)
                if (step)
                    root.startSave()
            },
            error: e => {
                if (asked !== root._formAsked)
                    return
                root.stopForm()
                root.problem("The " + wanted + " bundle wasn't made: " + Words.errorText(root.core, e, false))
            }
        })
    }

    // The other form isn't waited for: the box shows the form there still is.
    function stopForm() {
        ++_formAsked
        _ended(fullForm)
        fullForm.checked = Qt.binding(() => root.form === "full")
    }

    // The call is over, or no longer waited for: the keyboard, if it was on the slow line's button
    // (or on the preview itself, once that was hidden), goes to `next`.
    function _ended(next) {
        const held = slowLine.button.activeFocus || root.activeFocus
        busy = false
        saving = false
        slowFor = ""
        if (held)
            next.forceActiveFocus(Qt.TabFocusReason)
    }

    // The slow line's button: a save's line only hides, with every control off until it answers.
    function slowChosen() {
        if (slowFor === "form") {
            stopForm()
            return
        }
        const held = slowLine.button.activeFocus
        slowFor = ""
        if (held)
            root.forceActiveFocus(Qt.OtherFocusReason)
    }

    function save() {
        if (!preview || busy || synced === null)
            return
        busy = true
        saving = true
        const args = {preview: String(preview.preview), form: form}
        const where = synced
        if (destination !== "")
            args.to = destination
        CoreCall.call(core, "diagnostics.bundle_save", args, {
            owner: root,
            slowAfterMs: root.slowWaitMs,
            slow: () => root.slowFor = "save",
            ok: r => {
                root.busy = false
                root.saving = false
                root.slowFor = ""
                const id = String(root.preview.preview)
                root.saved(r.structured, where, root.form)
                root.discardQuietly(id)
                root.preview = null
                root.closed()
            },
            error: e => {
                root._ended(confirmSaveButton)
                root.problem("The diagnostics bundle wasn't saved: " + Words.errorText(root.core, e, false))
            }
        })
    }

    function discard() {
        if (!preview)
            return
        discardQuietly(String(preview.preview))
        preview = null
        closed()
    }

    // Removes preview `id`; one that can't be removed goes by age.
    function discardQuietly(id) {
        CoreCall.call(core, "diagnostics.bundle_discard", {preview: id}, {owner: root, ok: () => {}, error: () => {}})
    }

    function localPath(url) {
        const s = String(url || "")
        if (s.startsWith("file:///"))
            return decodeURIComponent(s.slice(8))
        if (s.startsWith("file://"))
            return "//" + decodeURIComponent(s.slice(7))
        return s
    }

    // The rectangles a span of `edit`'s text covers, from UTF-16 unit `start` for `len`, line by
    // line as it wraps. `width` and `height` are there so a new layout draws them again.
    function spanRects(edit, start, len, width, height) {
        if (!edit || len <= 0 || width <= 0 || height <= 0)
            return []
        const a = edit.positionToRectangle(start)
        const b = edit.positionToRectangle(start + len)
        if (Math.abs(a.y - b.y) < 1)
            return [{x: a.x, y: a.y, w: Math.max(2, b.x - a.x), h: a.height}]
        const out = [{x: a.x, y: a.y, w: Math.max(2, edit.width - a.x), h: a.height}]
        for (let y = a.y + a.height; y < b.y - 1; y += a.height)
            out.push({x: 0, y: y, w: edit.width, h: a.height})
        if (b.x > 0)
            out.push({x: 0, y: b.y, w: b.x, h: b.height})
        return out
    }

    property int _readRequest: -1
    property int _searchRequest: -1
    property int _goToLine: -1
    // The last `diagnostics.bundle_destination` asked.
    property int _asked: 0
    // The last other form asked for: one no longer waited for is removed when it comes.
    property int _formAsked: 0

    BundleReader {
        id: reader
        onOpened: (request, linesJson, failed) => {
            if (request !== root._readRequest)
                return
            root.reading = false
            root.readFailed = failed
            root.lines = JSON.parse(linesJson || "[]")
            root.goToLine()
        }
        onFound: (request, hitsJson, more) => {
            if (request !== root._searchRequest)
                return
            root.searching = false
            root.hits = JSON.parse(hitsJson || "[]")
            root.moreHits = more
        }
    }

    Loader {
        id: dialogLoader
        active: false
        sourceComponent: FileDialog {
            title: "Save the diagnostics bundle"
            fileMode: FileDialog.SaveFile
            nameFilters: ["ZIP files (*.zip)"]
            defaultSuffix: "zip"
            onAccepted: {
                root.destination = root.localPath(selectedFile)
                root.askDestination()
            }
        }
        onLoaded: item.open()
    }

    LBanner {
        id: previewBanner
        width: parent.width
    }

    Column {
        id: head
        anchors.top: previewBanner.visible ? previewBanner.bottom : parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: Theme.spacing
        spacing: Theme.spacing / 2

        LineText {
            text: root.form === "full"
                  ? "The diagnostics bundle, file by file, as its shareable form holds it. Each marked span is "
                    + "something the shareable form removes; a line marked at its left is different in the full "
                    + "form you're saving, which keeps every name."
                  : "The diagnostics bundle, file by file, exactly as it will be saved. Each marked span is "
                    + "something LILITH removed; a line marked at its left is different in the full form."
        }
        LineText {
            objectName: "findingLine"
            visible: root.findingTitle !== ""
            text: Words.findingBundleLine(root.findingTitle)
        }
        LineText {
            objectName: "crashMessageLine"
            visible: root.form !== "full" && (root.totals.crash_message || 0) > 0
            text: Words.crashMessageLine
        }
        LineText {
            tone: "muted"
            text: Object.keys(root.totals).length > 0
                  ? "Removed: " + Words.removedText(root.totals) + "."
                  : "Nothing was removed."
        }

        Flow {
            width: parent.width
            spacing: Theme.spacing

            LTextField {
                id: searchField
                visible: !root.saveStep
                width: Math.min(420, parent.width)
                label: "Search the bundle"
                placeholderText: "Search the bundle for any text, such as your name"
                onAccepted: root.search(text)
                onTextChanged: searchDelay.restart()
            }
            LButton {
                id: saveButton
                text: "Save…"
                primary: true
                visible: !root.saveStep
                enabled: !root.busy
                onClicked: root.startSave()
            }
            LButton {
                id: discardButton
                text: "Discard"
                visible: !root.saveStep
                enabled: !root.busy
                onClicked: root.discard()
            }
        }

        LineText {
            visible: root.searchedFor !== "" && !root.saveStep
            tone: "muted"
            text: root.searching ? "Searching…"
                  : root.hits.length === 0 ? "Not found in the bundle's files."
                  : "Found in " + Words.grouped(root.hits.length + root.moreHits)
                    + (root.hits.length + root.moreHits === 1 ? " line" : " lines")
                    + (root.moreHits > 0 ? "; the first " + Words.grouped(root.hits.length) + " are listed." : ".")
        }
    }

    Timer {
        id: searchDelay
        interval: 300
        onTriggered: root.search(searchField.text)
    }

    // The save step, over the files.
    Column {
        id: saveColumn
        visible: root.saveStep
        anchors.top: head.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: Theme.spacing
        spacing: Theme.spacing

        LCheckBox {
            id: fullForm
            text: "Full form: keeps every name and what each job was given"
            checked: root.form === "full"
            requiresCore: true
            enabled: !root.busy
            onToggled: root.chooseForm(checked)
        }

        LineText {
            text: "Where: " + (root.destination === "" ? "the diagnostics folder"
                                                       : Words.shown(root.core, root.destination, 260))
        }

        Flow {
            width: parent.width
            spacing: Theme.spacing
            LButton {
                id: chooseButton
                text: "Choose a file…"
                enabled: !root.busy
                onClicked: {
                    if (dialogLoader.item)
                        (dialogLoader.item as FileDialog).open()
                    else
                        dialogLoader.active = true
                }
            }
            LButton {
                id: folderButton
                visible: root.destination !== ""
                text: "Use the diagnostics folder"
                enabled: !root.busy
                onClicked: {
                    // It goes with its press.
                    if (activeFocus)
                        chooseButton.forceActiveFocus(Qt.TabFocusReason)
                    root.destination = ""
                    root.askDestination()
                }
            }
        }

        Column {
            id: warnings
            width: parent.width
            spacing: Theme.spacing / 2

            LineText {
                objectName: "syncedLine"
                visible: root.synced === true
                tone: "warning"
                text: Words.syncedLine
            }
            LineText {
                objectName: "syncUnknownLine"
                visible: root.synced === "unknown"
                tone: "warning"
                text: Words.syncUnknownLine
            }
            LineText {
                objectName: "publicIssueLine"
                tone: "warning"
                text: Words.publicIssueLine
            }
            LineText {
                objectName: "fullWarningLine"
                visible: !!(root.preview && root.preview.warning)
                tone: "warning"
                text: root.preview && root.preview.warning ? Words.shown(root.core, root.preview.warning, 400) : ""
            }
            LineText {
                objectName: "checkPreviewLine"
                text: Words.checkPreviewLine(root.form)
            }
        }

        Flow {
            width: parent.width
            spacing: Theme.spacing
            LButton {
                id: confirmSaveButton
                text: root.saving ? "Saving…" : "Save"
                primary: true
                requiresCore: true
                enabled: !root.busy && root.synced !== null
                onClicked: root.save()
            }
            LButton {
                id: backButton
                text: "Back"
                enabled: !root.busy
                onClicked: root.leaveSave()
            }
        }

        SlowWaitLine {
            id: slowLine
            objectName: "bundleSlowLine"
            shown: root.slowFor !== ""
            kind: root.slowFor === "save" ? "hide" : "stop"
            buttonDescription: root.slowFor === "save"
                               ? "Hides this line. The save goes on, and how it ends is still shown."
                               : "Stops waiting for the other form. The core carries on with it; this one stays."
            onChosen: root.slowChosen()
        }
    }

    // The files, the file opened and the search's lines.
    Item {
        id: body
        visible: !root.saveStep
        anchors.top: head.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Theme.spacing

        ListView {
            id: fileList
            width: Math.min(280, Math.floor(parent.width / 3))
            // With a search's lines, only as tall as its rows (at most half), so the lines sit
            // right under the files.
            height: root.hits.length > 0 ? Math.min(contentHeight, Math.floor(parent.height / 2)) : parent.height
            clip: true
            model: root.files
            activeFocusOnTab: true
            keyNavigationEnabled: true
            onCurrentIndexChanged: root.select(currentIndex)

            Accessible.role: Accessible.List
            Accessible.name: "The bundle's files"

            delegate: Rectangle {
                id: fileRow
                required property var modelData
                required property int index
                width: ListView.view.width
                height: fileColumn.height + Theme.spacing
                color: index === root.selected ? Theme.surfaceRaised : "transparent"

                Accessible.role: Accessible.ListItem
                Accessible.name: fileName.text + ", " + fileCount.text

                Column {
                    id: fileColumn
                    x: Theme.spacing / 2
                    y: Theme.spacing / 2
                    width: parent.width - Theme.spacing
                    LineText {
                        id: fileName
                        text: Words.shown(root.core, fileRow.modelData.name, 200)
                    }
                    LineText {
                        id: fileCount
                        tone: "muted"
                        readonly property int n: Object.values(fileRow.modelData.redactions || {}).reduce((a, b) => a + b, 0)
                        text: n === 0 ? "nothing removed" : Words.grouped(n) + " removed"
                    }
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: fileList.currentIndex = fileRow.index
                }
            }
        }

        // The panels' focus ring round the file list while it has the keyboard focus.
        Rectangle {
            objectName: "fileListFocus"
            x: fileList.x
            y: fileList.y
            width: fileList.width
            height: fileList.height
            visible: fileList.activeFocus
            color: "transparent"
            radius: Theme.radius
            border.color: Theme.focus
            border.width: Theme.focusWidth
        }

        ListView {
            id: hitList
            visible: root.hits.length > 0
            anchors.top: fileList.bottom
            anchors.topMargin: Theme.spacing
            anchors.bottom: parent.bottom
            width: fileList.width
            clip: true
            model: root.hits
            activeFocusOnTab: true
            // No line found any more: the search box has the keyboard, not a list that is gone.
            onVisibleChanged: {
                if (!visible && activeFocus && root.hits.length === 0)
                    searchField.forceActiveFocus(Qt.TabFocusReason)
            }
            // Enter opens the hit, as a click does.
            Keys.onReturnPressed: openCurrent()
            Keys.onEnterPressed: openCurrent()

            function openCurrent() {
                if (currentIndex >= 0 && currentIndex < root.hits.length)
                    root.showHit(root.hits[currentIndex])
            }

            Accessible.role: Accessible.List
            Accessible.name: "Lines that hold what you searched for"

            delegate: Rectangle {
                id: hitRow
                required property var modelData
                required property int index
                width: ListView.view.width
                height: hitText.height + Theme.spacing
                // The one Enter opens.
                color: ListView.isCurrentItem && ListView.view.activeFocus ? Theme.surfaceRaised : "transparent"

                Accessible.role: Accessible.ListItem
                Accessible.name: hitText.text

                LineText {
                    id: hitText
                    x: Theme.spacing / 2
                    y: Theme.spacing / 2
                    width: parent.width - Theme.spacing
                    text: Words.shown(root.core, hitRow.modelData.file, 200) + ", line "
                          + Words.grouped(hitRow.modelData.line) + ": " + hitRow.modelData.text
                    maximumLineCount: 3
                    elide: Text.ElideRight
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: {
                        hitList.currentIndex = hitRow.index
                        root.showHit(hitRow.modelData)
                    }
                }
            }
        }

        // The same ring round the search's lines while they have the keyboard focus, as tall as
        // the lines (the list itself reaches the bottom).
        Rectangle {
            objectName: "hitListFocus"
            x: hitList.x
            y: hitList.y
            width: hitList.width
            height: Math.min(hitList.height, hitList.contentHeight)
            visible: hitList.visible && hitList.activeFocus
            color: "transparent"
            radius: Theme.radius
            border.color: Theme.focus
            border.width: Theme.focusWidth
        }

        Column {
            id: fileHead
            anchors.left: fileList.right
            anchors.leftMargin: Theme.spacing
            anchors.right: parent.right
            spacing: Theme.spacing / 2
            LineText {
                text: root.file ? Words.shown(root.core, root.file.name, 200) : ""
                font.bold: true
            }
            LineText {
                tone: "muted"
                text: !root.file ? ""
                      : root.reading ? "Reading…"
                      : root.readFailed !== "" ? "This file can't be read: " + Words.shown(root.core, root.readFailed, 300)
                      : Object.keys(root.file.redactions || {}).length > 0
                        ? "Removed here: " + Words.removedText(root.file.redactions) + "."
                        : "Nothing was removed here."
            }
        }

        ListView {
            id: lineView
            anchors.top: fileHead.bottom
            anchors.topMargin: Theme.spacing
            anchors.left: fileHead.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            clip: true
            model: root.lines
            activeFocusOnTab: true
            reuseItems: false

            Accessible.role: Accessible.List
            Accessible.name: "The file's lines"

            delegate: Item {
                id: line
                required property var modelData
                required property int index
                width: ListView.view.width
                height: Math.max(number.height, edit.height) + 2

                Accessible.role: Accessible.ListItem
                Accessible.name: "Line " + (index + 1) + (modelData.differs ? ", different in the full form" : "")
                                 + ((modelData.marks || []).length > 0
                                    ? ", " + modelData.marks.length + " removed: " + modelData.marks.map(m => Words.removedKind(m.kind)).join(", ")
                                    : "")
                                 + ": " + modelData.text

                Rectangle {
                    anchors.fill: parent
                    visible: line.ListView.isCurrentItem && lineView.activeFocus
                    color: Theme.surfaceRaised
                }
                Rectangle {
                    objectName: "differsMark"
                    visible: line.modelData.differs
                    width: 3
                    height: parent.height
                    color: Theme.warning
                }
                Text {
                    id: number
                    x: 6
                    width: 48
                    horizontalAlignment: Text.AlignRight
                    textFormat: Text.PlainText
                    text: String(line.index + 1)
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize
                    font.family: "Consolas"
                }
                Item {
                    x: 62
                    width: parent.width - x
                    height: edit.height

                    Repeater {
                        model: line.modelData.marks || []
                        delegate: Repeater {
                            id: markRects
                            required property var modelData
                            model: root.spanRects(edit, markRects.modelData.start, markRects.modelData.len,
                                                  edit.width, edit.contentHeight)
                            delegate: Rectangle {
                                required property var modelData
                                objectName: "removedMark"
                                x: modelData.x
                                y: modelData.y
                                width: modelData.w
                                height: modelData.h
                                radius: 2
                                color: Qt.rgba(Theme.accent.r, Theme.accent.g, Theme.accent.b, 0.35)
                                border.color: Theme.accent
                            }
                        }
                    }
                    // A TextEdit only for where each character falls (positionToRectangle); the
                    // row is what the keyboard and a screen reader reach, so this takes no input.
                    TextEdit {
                        id: edit
                        width: parent.width
                        readOnly: true
                        enabled: false
                        activeFocusOnPress: false
                        Accessible.ignored: true
                        textFormat: TextEdit.PlainText
                        wrapMode: TextEdit.WrapAnywhere
                        text: line.modelData.text
                        color: Theme.text
                        selectionColor: Theme.accent
                        font.pixelSize: Theme.fontSize
                        font.family: "Consolas"
                    }
                }
            }
        }

        // The same ring round the file's lines.
        Rectangle {
            objectName: "lineViewFocus"
            x: lineView.x
            y: lineView.y
            width: lineView.width
            height: lineView.height
            visible: lineView.activeFocus
            color: "transparent"
            radius: Theme.radius
            border.color: Theme.focus
            border.width: Theme.focusWidth
        }
    }
}
