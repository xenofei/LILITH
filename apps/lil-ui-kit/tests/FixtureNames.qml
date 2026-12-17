// tst_note_source's window for label paths: noteName, objectName and the type. The test asserts
// these lines: keep them where they are.
import QtQuick

Window {
    width: 320
    height: 240
    visible: true

    Rectangle {
        property string noteName: "Preview"
        objectName: "previewRect"
        width: 200
        height: 100

        Item {
            objectName: ""
            width: 200
            height: 100

            Item {
                property string noteName: ""
                objectName: "inner"
                width: 100
                height: 50

                Text { text: "Hello" }
            }
            FixtureTile { y: 50 }
        }
    }
}
