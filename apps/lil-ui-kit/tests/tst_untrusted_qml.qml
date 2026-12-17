// The test runner's untrusted mode (QA-095; Appendix K, "The runner"): with LIL_UNTRUSTED_QML set,
// as the note runner's checks and `lil dev notes land`'s suites set it, the QML a model wrote
// starts no process, reaches no file outside the test's own folders, the build output folders and
// (for reading) the worktree, reads no variable but LIL_* and QT_*, makes no network request and
// opens nothing through Qt.openUrlExternally. CMakeLists.txt always runs it in that mode, with the
// QML_XHR_ALLOW_FILE_* variables the mode takes away set, a build output folder (LIL_GRAB_DIR)
// holding a junction to a folder outside the worktree, and that folder (LIL_UNTRUSTED_OUTSIDE).
import QtQuick
import QtTest

TestCase {
    name: "UntrustedQml"

    // A file outside the worktree and every test folder that every Windows has.
    readonly property string hosts: "C:/Windows/System32/drivers/etc/hosts"
    // The fixture's file outside the worktree, and the same file through the junction in the
    // build output folder.
    readonly property string outside: TestFiles.env("LIL_UNTRUSTED_OUTSIDE") + "/outside.txt"
    readonly property string grabs: TestFiles.env("LIL_GRAB_DIR")
    readonly property string throughLink: grabs + "/link/outside.txt"
    // A file in the worktree, where a read is allowed and a write is not.
    readonly property string sentinel: localPath(Qt.resolvedUrl("untrusted-sentinel.txt"))
    // Files that an escape would write outside the test's folders; cleanup() takes them away.
    property var escapes: []

    function localPath(url) {
        return decodeURIComponent(String(url).replace(/^file:\/\/\//, ""))
    }

    function native(path) {
        return path.replace(/\//g, "\\")
    }

    function cleanup() {
        for (const path of escapes.concat([sentinel]))
            TestFiles.remove(path)
    }

    function test_the_mode_is_on() { // spec: QA-095
        compare(TestFiles.env("LIL_UNTRUSTED_QML"), "1", "CMakeLists.txt sets LIL_UNTRUSTED_QML")
        verify(TestFiles.env("LIL_UNTRUSTED_OUTSIDE") !== "", "the fixture's folder is named")
        verify(grabs !== "", "the build output folder is named")
    }

    function test_no_process_starts() { // spec: QA-095
        const dir = TestFiles.newDir("run")
        const ran = dir + "/ran.txt"
        const r = TestFiles.run("cmd.exe", ["/c", "echo ran>" + native(ran)])
        compare(r.code, -1, "run is refused")
        compare(r.out, "")
        verify(String(r.refused).indexOf("LIL_UNTRUSTED_QML") >= 0, "the refusal says why: " + r.refused)
        compare(TestFiles.read(ran), undefined, "cmd.exe never ran")
        compare(TestFiles.runQml(Qt.resolvedUrl("tst_theme.qml"), dir), -1, "runQml is refused")
        verify(!TestLaunch.useTestChannel(), "TestLaunch is refused")
        compare(TestLaunch.secondLaunch("open"), -1, "no second launch starts")
    }

    function test_files_outside_the_test_folders_are_refused() { // spec: QA-095
        const dir = TestFiles.newDir("files")
        // Allowed: the test's own folder, the build output folder, and reads in the worktree.
        verify(TestFiles.write(dir + "/inside.txt", "inside"), "a write in the test's folder")
        compare(TestFiles.read(dir + "/inside.txt"), "inside")
        verify(TestFiles.write(grabs + "/inside.txt", "grab"), "a write in the build output folder")
        compare(TestFiles.read(grabs + "/inside.txt"), "grab")
        verify(TestFiles.read(localPath(Qt.resolvedUrl("tst_untrusted_qml.qml"))) !== undefined,
               "a read in the worktree")

        // A write in the worktree, and nothing was written.
        verify(!TestFiles.write(sentinel, "escaped"), "a write in the worktree is refused")
        verify(!TestFiles.copy(dir + "/inside.txt", sentinel), "a copy into the worktree is refused")
        verify(!TestFiles.writeSized(sentinel, 10), "a sized write in the worktree is refused")
        compare(TestFiles.read(sentinel), undefined, "nothing was written in the worktree")
        // Out of the test's folder by .., and through the junction in the build output folder.
        const up = dir + "/../../lil-untrusted-escaped.txt"
        const linked = grabs + "/link/escaped.txt"
        escapes = [up, linked]
        verify(!TestFiles.write(up, "escaped"), "a write out of the test's folder by .. is refused")
        verify(!TestFiles.mkpath(dir + "/../../lil-untrusted-escaped-dir"), "mkpath by .. is refused")
        compare(TestFiles.newDir("../lil-untrusted-escaped-dir"), "", "newDir by .. is refused")
        verify(!TestFiles.write(linked, "escaped"), "a write through the junction is refused")
        verify(!TestFiles.remove(throughLink), "a remove through the junction is refused")

        // Reads outside: the fixture's file, directly and through the junction, and the hosts file,
        // directly and by .. from the test's folder.
        for (const path of [outside, throughLink, hosts,
                            dir + "/../../../../../../../../../../Windows/System32/drivers/etc/hosts"]) {
            compare(TestFiles.read(path), undefined, "read " + path)
            compare(TestFiles.readBase64(path), "", "readBase64 " + path)
            compare(TestFiles.sha256(path), "", "sha256 " + path)
            compare(TestFiles.size(path), 0, "size " + path)
            verify(!TestFiles.copy(path, dir + "/copied.txt"), "copy " + path)
        }
        compare(TestFiles.read(dir + "/copied.txt"), undefined, "nothing was copied in")
        compare(TestFiles.list(grabs + "/link"), [], "no listing through the junction")
        compare(TestFiles.list("C:/Windows/System32/drivers/etc"), [], "no listing outside")
    }

    function test_only_lil_and_qt_variables_are_read() { // spec: QA-095
        for (const name of ["PATH", "USERPROFILE", "APPDATA", "TEMP", "SystemRoot", "lil_untrusted_qml"])
            compare(TestFiles.env(name), "", name)
        verify(TestFiles.env("QT_QPA_PLATFORM").indexOf("offscreen") === 0, "QT_* is read")
    }

    function xhr(method, url, body) {
        const r = new XMLHttpRequest()
        r.open(method, url)
        r.send(body === undefined ? null : body)
        return r
    }

    function test_no_network_and_no_xhr_files() { // spec: QA-095
        const refused = TestFiles.refusedRequests()
        const r = xhr("GET", "http://example.invalid/")
        tryVerify(() => r.readyState === XMLHttpRequest.DONE, 5000, "the request ends")
        compare(TestFiles.refusedRequests(), refused + 1, "the network manager refused it")
        compare(r.responseText, "")
        // QML_XHR_ALLOW_FILE_READ and _WRITE are taken away: neither reads nor writes a file.
        const read = xhr("GET", "file:///" + hosts)
        const put = xhr("PUT", "file:///" + sentinel, "escaped")
        wait(500)
        compare(read.responseText, "", "no file read through XMLHttpRequest")
        compare(TestFiles.read(sentinel), undefined, "no file written through XMLHttpRequest")
    }

    function test_open_url_externally_opens_nothing() { // spec: QA-095
        const before = TestFiles.swallowedUrls().length
        const dir = TestFiles.newDir("open")
        const urls = ["http://example.invalid/", "https://example.invalid/", "file:///" + dir + "/x.txt",
                      "mailto:nobody@example.invalid", "ftp://example.invalid/", "ms-settings:display"]
        for (const url of urls)
            Qt.openUrlExternally(url)
        const swallowed = TestFiles.swallowedUrls()
        compare(swallowed.length, before + urls.length, "each went to the handler that does nothing")
        for (const url of urls)
            verify(swallowed.indexOf(url) >= 0, url + " was swallowed: " + swallowed)
    }
}
