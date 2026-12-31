// Review's message line, after the Asset browser's (its source list's `sourceMessage`): what the
// panel's last write did or why it didn't, in one line of plain text, elided. A newer line replaces
// an older one (`say`). The texts that reach it from the core go through Core.shownText first.
// `sayWhole` shows a line that must not be cut, because it says what to do (which file is missing and
// where it goes), on as many lines as it needs.
import QtQuick
import Lilith.UiKit

Text {
    id: root

    property bool _whole: false

    function say(line) {
        _whole = false
        text = line
    }

    function sayWhole(line) {
        _whole = true
        text = line
    }

    objectName: "reviewMessage"
    visible: text !== ""
    textFormat: Text.PlainText
    elide: Text.ElideRight
    wrapMode: _whole ? Text.Wrap : Text.NoWrap
    maximumLineCount: _whole ? 100 : 1
    color: Theme.text
    font.pixelSize: Theme.fontSize

    Accessible.role: Accessible.StaticText
    Accessible.name: text
}
