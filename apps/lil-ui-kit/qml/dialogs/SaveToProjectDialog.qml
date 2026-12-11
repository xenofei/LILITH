// "Save to project" (APP-010; Appendix J "Shared dialogs"): the shared dialog that keeps something
// as an asset: its project, its asset name and its type. The Asset browser's Inbox opens it for
// Keep (CORE-179). It is a form and knows no tool: the caller fills it (`projects`, `types`, the
// defaults), opens it, sends the call on `accepted(project, assetId, type)`, sets `busy` until the
// answer and, on a refusal, `errorText` (the dialog then stays open); it closes it when it is done.
//
// - Project: one of `projects` ([{project, name}], as projects.list gives them), the default
//   `defaultProject` when it is listed, else the first. A project chosen stays chosen when the
//   list is read again, while it is listed.
// - Asset name: the asset id, prefilled with `defaultAssetId`. The core's rule for an asset id is
//   mirrored here (`idProblem`: a lowercase letter, then lowercase letters, digits and '_', at most
//   63 characters), only to enable Keep and say what is wrong under the field; the core decides.
// - Type: one of `types` (the types the index knows), then "Other…", which shows a field for a type
//   of one's own: after trimming, not empty and without control characters (the core's rule). The
//   default is `defaultType` when it is listed, else the first listed, else "Other…"; it is put
//   again when `types` changes until a type is chosen by hand.
//
// Keep is the default (Return in a field), Cancel and Escape close it. Keep is off while `busy`,
// while a field is wrong, with no project, and while the core isn't ready (requiresCore). The
// refusal is the core's text as given (the caller passes it through Core.shownText), plain,
// wrapped on at most three lines, whole in its tooltip and its accessible name. Every name shown
// is plain text, elided on one line.
//
// While it is open the shell's app-wide shortcuts wait (OpenPrompts), and nothing typed in it
// reaches the browser's keys (it isn't in the panel's focus chain).
import QtQuick
import QtQuick.Controls.Basic as QQC
import QtQuick.Templates as T
import Lilith.Core
import Lilith.UiKit

T.Popup {
    id: root

    property var core: null
    // [{project, name}], the projects to choose from.
    property var projects: []
    // The types the index knows, in the order to show them.
    property var types: []
    property string defaultProject: "sketchbook"
    property string defaultAssetId
    property string defaultType
    // A call is out: Keep waits for it.
    property bool busy: false
    // The core's refusal, shown under the fields, or "".
    property string errorText

    readonly property string title: "Save to project"
    readonly property string otherText: "Other…"

    readonly property alias projectBox: projectBox
    readonly property alias nameField: nameField
    readonly property alias typeBox: typeBox
    readonly property alias otherField: otherField
    readonly property alias keepButton: keepButton
    readonly property alias cancelButton: cancelButton
    readonly property alias errorLine: errorLine
    readonly property alias errorTip: errorTip

    // What would be sent.
    readonly property string chosenProject: projectBox.currentIndex >= 0 && projectBox.currentIndex < projects.length
                                            ? String(projects[projectBox.currentIndex].project) : ""
    readonly property string assetId: nameField.text
    readonly property bool otherChosen: typeBox.currentIndex === types.length
    readonly property string chosenType: otherChosen ? otherField.text.trim()
                                         : typeBox.currentIndex >= 0 ? String(types[typeBox.currentIndex]) : ""
    // What is wrong with the name and the type, or "".
    readonly property string nameProblem: idProblem(nameField.text)
    readonly property string typeProblem: otherChosen ? typeProblemOf(otherField.text) : ""
    readonly property bool ready: !busy && chosenProject !== "" && nameProblem === "" && typeProblem === ""
                                  && chosenType !== ""

    signal accepted(string project, string assetId, string type)

    // The core's asset id rule (lil_schema::refs::is_asset_id, checked by inbox.keep through
    // asset.import): ^[a-z][a-z0-9_]{0,62}$.
    function idProblem(id) {
        if (id === "")
            return "Give it a name."
        if (!/^[a-z][a-z0-9_]{0,62}$/.test(id))
            return "A name is a lowercase letter, then lowercase letters, digits and '_', at most 63 characters."
        return ""
    }

    // The core's type rule (import_inbox_file): trimmed, not empty, no control character.
    function typeProblemOf(text) {
        const t = text.trim()
        if (t === "")
            return "Give it a type."
        if (/[\u0000-\u001f\u007f-\u009f]/.test(t))
            return "A type is one line of text."
        return ""
    }

    // The keep asked: sends `accepted` when the form is right.
    function keep() {
        if (!ready || !keepButton.enabled)
            return
        errorText = ""
        busy = true
        accepted(chosenProject, assetId, chosenType)
    }

    // The type chosen by hand ("\u0000other" for "Other…"), kept while it is listed; "" while the
    // default rules.
    property string _typeChosen
    // The project chosen by hand (its slug), kept while it is listed.
    property string _projectChosen
    property bool _held: false

    function _placeProject() {
        const want = _projectChosen !== "" ? _projectChosen : defaultProject
        let at = projects.findIndex(p => p && p.project === want)
        if (at < 0)
            at = projects.findIndex(p => p && p.project === defaultProject)
        projectBox.currentIndex = at >= 0 ? at : projects.length > 0 ? 0 : -1
    }

    function _placeType() {
        if (_typeChosen === "\u0000other") {
            typeBox.currentIndex = types.length
            return
        }
        let at = _typeChosen !== "" ? types.indexOf(_typeChosen) : -1
        if (at < 0)
            at = types.indexOf(defaultType)
        typeBox.currentIndex = at >= 0 ? at : types.length > 0 ? 0 : types.length
    }

    function _hold(on) {
        if (_held !== on) {
            _held = on
            OpenPrompts.count += on ? 1 : -1
        }
    }

    Component.onDestruction: _hold(false)
    // After the boxes took their new model (a box may reset its current entry then).
    onProjectsChanged: placeLater.restart()
    onTypesChanged: placeLater.restart()

    Timer {
        id: placeLater
        interval: 0
        onTriggered: {
            root._placeProject()
            root._placeType()
        }
    }

    objectName: "saveToProjectDialog"
    modal: true
    focus: true
    closePolicy: T.Popup.CloseOnEscape
    x: parent ? Math.round((parent.width - width) / 2) : 0
    y: parent ? Math.round((parent.height - height) / 2) : 0
    width: parent ? Math.min(parent.width - 40, 460) : 460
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
        _typeChosen = ""
        _projectChosen = ""
        errorText = ""
        busy = false
        nameField.text = defaultAssetId
        otherField.text = ""
        _placeProject()
        _placeType()
    }
    onOpened: {
        _hold(true)
        nameField.forceActiveFocus(Qt.TabFocusReason)
        nameField.selectAll()
    }
    onClosed: {
        _hold(false)
        busy = false
    }

    Column {
        id: column
        width: root.availableWidth
        spacing: Theme.spacing

        Accessible.role: Accessible.Dialog
        Accessible.name: root.title

        Text {
            objectName: "saveTitle"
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

        Text {
            width: parent.width
            text: "Project"
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 1
        }

        LComboBox {
            id: projectBox
            objectName: "saveProject"
            width: parent.width
            label: "Project"
            textRole: "text"
            model: root.projects.map(p => ({text: Core.shownText(typeof p.name === "string" && p.name.trim() !== ""
                                                                 ? p.name : String(p.project), 80)}))
            onActivated: index => {
                if (index >= 0 && index < root.projects.length)
                    root._projectChosen = String(root.projects[index].project)
            }
        }

        Text {
            width: parent.width
            text: "Asset name"
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 1
        }

        LTextField {
            id: nameField
            objectName: "saveAssetName"
            width: parent.width
            label: "Asset name"
            placeholderText: "Asset name"
            onAccepted: root.keep()
        }

        Text {
            objectName: "saveAssetNameProblem"
            width: parent.width
            visible: text !== ""
            text: root.nameProblem
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 2
            elide: Text.ElideRight
            color: Theme.warning
            font.pixelSize: Theme.fontSize - 1
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Text {
            width: parent.width
            text: "Type"
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 1
        }

        LComboBox {
            id: typeBox
            objectName: "saveType"
            width: parent.width
            label: "Type"
            model: root.types.map(t => Core.shownText(String(t), 80)).concat([root.otherText])
            onActivated: index => root._typeChosen = index >= root.types.length ? "\u0000other" : String(root.types[index])
        }

        LTextField {
            id: otherField
            objectName: "saveTypeOther"
            width: parent.width
            visible: root.otherChosen
            label: "A type of your own"
            placeholderText: "A type of your own"
            onAccepted: root.keep()
        }

        Text {
            objectName: "saveTypeProblem"
            width: parent.width
            visible: text !== ""
            text: root.typeProblem
            textFormat: Text.PlainText
            elide: Text.ElideRight
            maximumLineCount: 1
            color: Theme.warning
            font.pixelSize: Theme.fontSize - 1
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        // The core's refusal: wrapped, at most three lines, whole in the tooltip.
        Item {
            width: parent.width
            height: visible ? errorLine.height : 0
            visible: root.errorText !== ""

            HoverHandler {
                id: errorHover
            }

            Text {
                id: errorLine
                objectName: "saveError"
                width: parent.width
                visible: text !== ""
                text: root.errorText
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
                color: Theme.danger
                font.pixelSize: Theme.fontSize
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            QQC.ToolTip {
                id: errorTip
                objectName: "saveErrorTip"
                visible: errorHover.hovered && root.errorText !== ""
                text: root.errorText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontSize
            }
        }

        Row {
            spacing: Theme.spacing

            LButton {
                id: cancelButton
                objectName: "saveCancel"
                text: "Cancel"
                onClicked: root.close()
            }

            LButton {
                id: keepButton
                objectName: "saveKeep"
                text: "Keep"
                primary: true
                core: root.core
                requiresCore: true
                enabled: root.ready
                onClicked: root.keep()
            }
        }
    }
}
