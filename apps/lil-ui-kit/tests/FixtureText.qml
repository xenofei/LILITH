// tst_note_source's window of text items: a long text, and markup read as plain text.
import QtQuick

Window {
    width: 320
    height: 240
    visible: true

    Column {
        TextEdit { objectName: "long"; width: 300; text: "a".repeat(600) }
        Text {
            objectName: "rich"
            textFormat: Text.RichText
            text: "<b>Open</b> <a href='https://example.invalid/hidden'>the guide</a>"
        }
        Text { objectName: "auto"; text: "<i>Read</i> <a href='https://example.invalid/hidden'>the notes</a>" }
        Item {
            objectName: "wrapper"
            width: 100
            height: 20
            Text { textFormat: Text.StyledText; text: "<a href='https://example.invalid/hidden'>Styled</a>" }
        }
    }
}
