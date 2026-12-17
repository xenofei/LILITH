// tst_note_source's window of Qt's own types, described after QtQuick.Layouts and
// QtQuick.Controls have registered theirs.
import QtQuick
import QtQuick.Controls.Basic

Window {
    width: 320
    height: 240
    visible: true

    Column {
        objectName: "types"

        Item { objectName: "item"; width: 10; height: 10 }
        Text { objectName: "text"; text: "t" }
        Rectangle { objectName: "rect"; width: 10; height: 10 }
        TextInput { objectName: "input"; width: 10; text: "i" }
        Image { objectName: "image"; width: 10; height: 10 }
        Button { objectName: "button"; text: "Go" }
        Item {
            width: 10
            height: 10
            Text { objectName: "nested"; text: "n" }
        }
    }
}
