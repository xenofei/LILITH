// tst_note_source's window of Loader, Repeater, ListView and Flickable items. The test asserts these
// lines: keep them where they are.
import QtQuick

Window {
    width: 320
    height: 400
    visible: true

    Column {
        objectName: "column"

        Loader {
            objectName: "inlineLoader"
            sourceComponent: Rectangle { objectName: "inlineLoaded"; width: 20; height: 20 }
        }
        Loader { objectName: "fileLoader"; source: "FixtureLoaded.qml" }
        Repeater {
            objectName: "repeater"
            model: 2
            delegate: Rectangle { objectName: "repeated"; width: 20; height: 10 }
        }
        ListView {
            objectName: "list"
            width: 100
            height: 60
            model: 3
            delegate: Rectangle { objectName: "row"; width: 100; height: 20 }
        }
        Flickable {
            objectName: "flick"
            width: 100
            height: 40
            contentHeight: 80
        }
    }
}
