// tst_note_source's window of text items: what the description reads from them.
import QtQuick

Window {
    width: 320
    height: 240
    visible: true

    Column {
        TextEdit { objectName: "long"; width: 300; text: "a".repeat(600) }
    }
}
