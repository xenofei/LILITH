// A text of several lines in the Generate panel: its label, and a field that grows with the text up
// to `maxLines` and scrolls from there. Tab and Shift+Tab move on, as in any field (APP-156);
// Ctrl+Enter is `submitted`, once for as long as it is held. What is typed goes nowhere but into `text`.
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.UiKit

Column {
    id: root

    property string label
    property string placeholder
    property int minLines: 2
    property int maxLines: 8
    property alias text: area.text
    readonly property alias field: area

    signal edited()
    signal submitted()

    spacing: Theme.spacing / 4

    LineText {
        tone: "muted"
        text: root.label
    }

    Rectangle {
        width: parent.width
        height: view.height + 2 * Theme.focusWidth
        radius: Theme.radius
        color: Theme.surfaceRaised
        border.color: area.activeFocus ? Theme.focus : Theme.textMuted
        border.width: area.activeFocus ? Theme.focusWidth : 1

        Flickable {
            id: view
            readonly property real lineHeight: metrics.height

            x: Theme.focusWidth
            y: Theme.focusWidth
            width: parent.width - 2 * Theme.focusWidth
            height: Math.min(Math.max(area.implicitHeight, linesHeight(root.minLines)), linesHeight(root.maxLines))
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            // The text area moves the view to its cursor, also while the field still has no height, and
            // leaves it above the first line then.
            onContentYChanged: if (contentY < 0) contentY = 0

            function linesHeight(n) {
                return Math.ceil(n * lineHeight) + area.topPadding + area.bottomPadding
            }

            FontMetrics {
                id: metrics
                font: area.font
            }

            QQC.TextArea.flickable: QQC.TextArea {
                id: area
                activeFocusOnTab: true
                padding: 6
                leftPadding: padding
                rightPadding: padding
                placeholderText: root.placeholder
                placeholderTextColor: Theme.textMuted
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.WrapAtWordBoundaryOrAnywhere
                color: Theme.text
                selectionColor: Theme.accent
                selectedTextColor: Theme.bg
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontSize
                background: null
                Accessible.name: root.label
                Accessible.description: "Tab moves on; Ctrl+Enter generates."
                onTextChanged: root.edited()
                Keys.onTabPressed: event => {
                    area.nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason)
                    event.accepted = true
                }
                Keys.onBacktabPressed: event => {
                    area.nextItemInFocusChain(false).forceActiveFocus(Qt.BacktabFocusReason)
                    event.accepted = true
                }
                Keys.onPressed: event => {
                    if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                            && (event.modifiers & Qt.ControlModifier)) {
                        if (!event.isAutoRepeat)
                            root.submitted()
                        event.accepted = true
                    }
                }
            }
        }
    }
}
