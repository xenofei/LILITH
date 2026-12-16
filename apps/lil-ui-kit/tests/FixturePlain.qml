// tst_note_source's window of plain items. The test asserts these lines: keep them where they are.
import QtQuick

Window {
    width: 320
    height: 240
    visible: true

    Rectangle {
        objectName: "panel"
        x: 5
        y: 3
        width: 200
        height: 120

        Text { objectName: "greeting"; text: "Hello" }
        Text { objectName: "hidden"; visible: false; text: "Not shown" }
        TextInput { objectName: "field"; y: 40; width: 100; text: "Select me" }
        Rectangle { objectName: "box"; x: 6; y: 4; width: 101; height: 33 }
        TextInput { objectName: "password"; y: 60; width: 100; echoMode: TextInput.Password; text: "s3cret-value" }
    }
}
