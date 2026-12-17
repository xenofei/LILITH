// tst_note_source's window of text items (a long text, one cut inside a surrogate pair, and markup
// read as plain text) and of an inline component.
import QtQuick

Window {
    width: 320
    height: 240
    visible: true

    component Badge: Rectangle { width: 10; height: 10 }

    Column {
        TextEdit { objectName: "long"; width: 300; text: "a".repeat(600) }
        Text {
            objectName: "rich"
            textFormat: Text.RichText
            text: "<b>Open</b> <a href='https://example.invalid/hidden'>the guide</a>"
        }
        Text { objectName: "auto"; text: "<i>Read</i> <a href='https://example.invalid/hidden'>the notes</a>" }
        Text {
            objectName: "markdown"
            textFormat: Text.MarkdownText
            text: "**Keep** [the take](https://example.invalid/hidden)"
        }
        // 499 characters and an emoji (a surrogate pair): the cap at 500 falls inside the pair.
        TextEdit { objectName: "emoji"; width: 300; text: "a".repeat(499) + "\uD83D\uDE00" }
        Item {
            objectName: "wrapper"
            width: 100
            height: 20
            Text { textFormat: Text.StyledText; text: "<a href='https://example.invalid/hidden'>Styled</a>" }
        }
        Item {
            objectName: "badgeHolder"
            width: 10
            height: 10
            Badge { }
        }
        Badge { objectName: "badgeExtra"; property int more: 2 }
        Rectangle { objectName: "rectExtra"; width: 10; height: 10; property int extra: 1 }
    }
}
