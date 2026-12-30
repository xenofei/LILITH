// What a session of the app ran (Appendix M "App sessions"; QA-114), as the shim's session watch
// tells it: each QML and JavaScript file the engine loads, once, from the kit's compiled module
// and from a folder, and the first key press or click, once. lil_qt's own tests cover what a
// session makes of them.
import QtQuick
import QtTest
import Lilith.UiKit
import "ShellScene.js" as Scene

TestCase {
    name: "AppSession"
    when: windowShown
    width: 200
    height: 100

    Component {
        id: badge

        LBadge { }
    }

    function test_each_qml_file_loaded_is_told_once() { // spec: QA-114, QA-118
        compare(SessionProbe.loaded("FixturePlain.qml"), 0)
        for (let i = 0; i < 2; ++i) {
            const made = Qt.createComponent("FixturePlain.qml")
            compare(made.status, Component.Ready, made.errorString())
        }
        compare(SessionProbe.loaded("FixturePlain.qml"), 1)
        verify(createTemporaryObject(badge, this) !== null)
        compare(SessionProbe.loaded("LBadge.qml"), 1)
    }

    // ShellScene.js imports CoreShapes.js itself. A warning names the file as the error does.
    function test_each_javascript_file_loaded_is_told_as_a_warning_names_it() { // spec: QA-114, QA-118
        compare(SessionProbe.loaded("ShellScene.js"), 1)
        compare(SessionProbe.loaded("CoreShapes.js"), 1)
        let file = ""
        try {
            Scene.answerOpen(null, {}, {})
        } catch (e) {
            file = e.fileName
        }
        verify(file.endsWith("/ShellScene.js"), file)
        compare(SessionProbe.loaded(file.slice(file.indexOf("/") + 1)), 1, file)
    }

    function test_the_first_input_is_told_once() { // spec: QA-114
        SessionProbe.watchInput()
        compare(SessionProbe.inputs(), 0)
        mouseClick(this)
        compare(SessionProbe.inputs(), 1)
        keyClick(Qt.Key_A)
        compare(SessionProbe.inputs(), 1)
    }
}
