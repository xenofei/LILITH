// Review's message line, after the Asset browser's (its source list's `sourceMessage`): what the
// panel's last write did or why it didn't, in one line of plain text, elided. A newer line replaces
// an older one (`say`). The texts that reach it from the core go through Core.shownText first.
import QtQuick
import Lilith.UiKit

Text {
    id: root

    function say(line) {
        text = line
    }

    objectName: "reviewMessage"
    visible: text !== ""
    textFormat: Text.PlainText
    elide: Text.ElideRight
    maximumLineCount: 1
    color: Theme.text
    font.pixelSize: Theme.fontSize

    Accessible.role: Accessible.StaticText
    Accessible.name: text
}
