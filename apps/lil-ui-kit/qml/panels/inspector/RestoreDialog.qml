// "Restore as new version" (CORE-177; Appendix H "Restore as new version and version detail"), a
// modal dialog over the window the Versions tab is in: what a restore does, the bump of the new
// version (one of major, minor or patch, minor at each open; each shows the version it gives when
// the asset has an approved version), "Restore" and "Cancel". It sends nothing itself:
// `restoreRequested(version, bump)` asks the tab, which sends `asset.restore_version`. While a call
// is out (`busy`) its controls are off. "Restore" follows `canWrite` too: while the panel can't
// write it is off, and the panel's reason (`writeBlock`) is its accessible description and the
// dialog's line. A refusal's words, or why a restore wasn't sent, go in `error` and it stays open;
// the tab closes it on success. Escape and "Cancel" close it, and the keyboard goes back to the item that
// had it when it opened. Once the call out has waited long (`slow`, CoreCall.SLOW_WAIT_MS) it says
// "This is taking longer than usual." with "Stop waiting" (SlowWaitLine, PDF-R23), which closes
// it; the tab lets go of the wait when it closes with a restore out.
//
// `openFor(parentItem, version)` opens it, put in `parentItem` (the window's content item) and
// centred there; `approved` and `nextVersions` are bound by the tab, so the preview follows a
// re-read while it is open (the chosen bump stays chosen); `serial` rises at each open, so an answer to a call
// sent from an earlier open can be told apart. Its controls are in a popup: `core` is where their
// `requiresCore` finds the core (CoreGate.js).
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit
import "../../core/PopupFocus.js" as PopupFocus

T.Popup {
    id: dialog

    property var core: null
    // The version restored, the asset's approved version ("" for none), and `nextVersions`
    // ({major, minor, patch}).
    property string version
    property string approved
    property var nextVersions: null
    property string bump: "minor"
    property bool busy: false
    // The call out has waited long (PDF-R23).
    property bool slow: false
    // The panel can write, and why not in words.
    property bool canWrite: true
    property string writeBlock
    // The last refusal's words, or "".
    property string error
    readonly property int serial: _serial

    readonly property string title: "Restore version " + version + " as a new version"
    readonly property string text: "A copy of version " + version + " is sealed as a new version. No version is "
                                   + "changed or removed. Open takes stay open."
    readonly property alias textItem: body
    readonly property alias errorItem: errorLine
    readonly property alias restoreButton: restore
    readonly property alias cancelButton: cancel
    readonly property alias slowLine: slowLine

    signal restoreRequested(string version, string bump)

    property int _serial: 0
    // The item that had the focus when it opened (PopupFocus.js).
    property var _focus: null

    function openFor(parentItem, version) {
        parent = parentItem
        dialog.version = version
        bump = "minor"
        error = ""
        _serial += 1
        open()
    }

    // The bump `b`'s button.
    function choice(b) {
        const i = ["major", "minor", "patch"].indexOf(b)
        return i >= 0 ? choices.itemAt(i) : null
    }

    // The bump `b`'s words: its name, and the version it gives when there is an approved one.
    function choiceText(b) {
        const name = b.charAt(0).toUpperCase() + b.slice(1)
        const next = approved !== "" && nextVersions ? nextVersions[b] : ""
        return next ? name + ", " + next : name
    }

    modal: true
    focus: true
    closePolicy: T.Popup.CloseOnEscape
    x: parent ? Math.round((parent.width - width) / 2) : 0
    y: parent ? Math.round((parent.height - height) / 3) : 0
    width: parent ? Math.min(parent.width - 2 * Theme.spacing, 36 * Theme.spacing) : 36 * Theme.spacing
    padding: Theme.spacing
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    font.pixelSize: Theme.fontSize
    font.family: Theme.fontFamily

    onAboutToShow: _focus = PopupFocus.remember(parent ? parent.Window.window : null)
    onOpened: {
        const first = dialog.choice(dialog.bump)
        if (first && first.enabled)
            first.forceActiveFocus(Qt.TabFocusReason)
        else
            group.forceActiveFocus(Qt.PopupFocusReason)
    }
    onAboutToHide: {
        PopupFocus.giveBack(_focus, group.parent)
        _focus = null
    }

    // The popup's own item (role Dialog) is what a screen reader names.
    Binding {
        target: group.parent ? group.parent.Accessible : null
        property: "name"
        value: dialog.title
    }

    contentItem: FocusScope {
        id: group
        // Where its controls' requiresCore finds the core.
        readonly property var core: dialog.core

        implicitHeight: column.implicitHeight

        Column {
            id: column
            width: parent.width
            spacing: Theme.spacing / 2

            Text {
                width: parent.width
                text: dialog.title
                textFormat: Text.PlainText
                color: Theme.text
                font.pixelSize: Theme.fontSize
                font.bold: true
                wrapMode: Text.Wrap
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }

            Text {
                id: body
                width: parent.width
                text: dialog.text
                textFormat: Text.PlainText
                color: Theme.text
                font.pixelSize: Theme.fontSize
                wrapMode: Text.Wrap
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            Text {
                width: parent.width
                text: "New version number:"
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            Flow {
                width: parent.width
                spacing: Theme.spacing / 2

                Repeater {
                    id: choices
                    model: ["major", "minor", "patch"]
                    delegate: LButton {
                        required property string modelData
                        objectName: "bump_" + modelData
                        text: dialog.choiceText(modelData)
                        primary: dialog.bump === modelData
                        enabled: !dialog.busy
                        Accessible.role: Accessible.RadioButton
                        Accessible.checkable: true
                        Accessible.checked: primary
                        onClicked: dialog.bump = modelData
                    }
                }
            }

            Text {
                id: errorLine
                objectName: "restoreError"
                visible: text !== ""
                width: parent.width
                text: !dialog.canWrite && dialog.writeBlock !== "" ? dialog.writeBlock : dialog.error
                textFormat: Text.PlainText
                color: Theme.warning
                font.pixelSize: Theme.fontSize
                wrapMode: Text.Wrap
                maximumLineCount: 4
                elide: Text.ElideRight
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            SlowWaitLine {
                id: slowLine
                objectName: "restoreSlowLine"
                shown: dialog.busy && dialog.slow
                buttonDescription: "Closes this dialog and stops waiting, so the Inspector's other actions come back. "
                                   + "The core carries on with the restore, and the Inspector says what it came to."
                onChosen: dialog.close()
            }

            Row {
                spacing: Theme.spacing / 2

                LButton {
                    id: restore
                    objectName: "restoreConfirm"
                    text: "Restore"
                    primary: true
                    requiresCore: true
                    enabled: !dialog.busy && dialog.canWrite
                    Accessible.description: !dialog.canWrite ? dialog.writeBlock : ""
                    onClicked: {
                        dialog.error = ""
                        dialog.restoreRequested(dialog.version, dialog.bump)
                    }
                }

                LButton {
                    id: cancel
                    objectName: "restoreCancel"
                    text: "Cancel"
                    enabled: !dialog.busy
                    onClicked: dialog.close()
                }
            }
        }
    }

    background: Rectangle {
        color: Theme.surface
        radius: Theme.radius
        border.color: Theme.textMuted
        border.width: 1
    }
}
