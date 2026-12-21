// A QML warning names its file and line in its message's context (QA-118): the app's log bridge
// places `ui.qt_warning` at `qml:<file>:<line>` by them, so this checks they arrive, with this Qt
// and this build type, and that the warning's text starts with the same file and line (the
// bridge's fallback when a context names no file).
import QtQuick
import QtTest

TestCase {
    id: tc
    name: "QmlWarningContext"
    when: windowShown
    width: 200
    height: 100

    function init() {
        TestFiles.captureMessages()
    }

    function cleanup() {
        TestFiles.stopCapture()
    }

    function test_a_binding_error_names_its_file_and_line() {
        ignoreWarning(/warning_source\.qml:4: ReferenceError: lilNoSuchName is not defined/)
        const item = Qt.createQmlObject(
            "import QtQuick\nItem {\n    property int n: 0\n    property int m: lilNoSuchName\n}\n",
            tc, "warning_source.qml")
        verify(item !== null)
        const seen = TestFiles.capturedContexts().filter(
            c => c.message.indexOf("lilNoSuchName") >= 0)
        compare(seen.length, 1, JSON.stringify(TestFiles.capturedContexts()))
        const c = seen[0]
        verify(c.file.endsWith("warning_source.qml"), JSON.stringify(c))
        compare(c.line, 4, JSON.stringify(c))
        verify(c.message.indexOf(c.file + ":4:") === 0, JSON.stringify(c))
        item.destroy()
    }
}
