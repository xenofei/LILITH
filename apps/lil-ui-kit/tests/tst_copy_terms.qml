// The copy scan (QA-089, APP-163, APP-165): the strings of every QML and JS file under the kit's
// qml/ folder are free of the glossary's avoided words. Every string literal is read, outside
// comments, so the strings a panel builds in a function are read as well as `text:`, `title:`,
// `Accessible.name:` and `Accessible.description:`. The words: "candidate" (a take, in copy),
// "approval" (a confirmation), "pin" alone (a note pin; "pinned" stays the word for a kept run),
// "downloads" and "staging" (the Inbox), and "stars" (a rating). A code identifier that holds one
// of them is in `allowed`, each with its reason. The files that landed after the scan was written
// (`late`: the region notes files) are checked to be among those read. The explanation pages the
// suite ships (lil-protocol's explanations.toml, which the panels show inline) are read the same
// way, every text of every page.
import QtQuick
import QtTest
import Qt.labs.folderlistmodel

TestCase {
    id: tc
    name: "CopyTerms"

    // The avoided words, as whole words, in any case.
    readonly property var avoided: /\b(candidates?|approvals?|downloads|staging|pins?|stars?)\b/gi
    // String literals that are code, not copy: the literal, and why.
    readonly property var allowed: ({
        "candidate": "the status and the ref kind as the core spells them, compared in code",
        "@candidate/": "the candidate ref's own syntax, built in code",
        "staging": "a backup run's first phase as the core spells it on the wire (`phase`), compared in code; the owner sees Getting ready"
    })
    // The files that landed after the scan was written, under qml/.
    readonly property var late: ["core/NotePins.qml", "core/NoteWords.js", "panels/inspector/NotesTab.qml",
                                 "panels/review/NoteEditor.qml"]

    Component {
        id: folderModel
        FolderListModel {
            showDirs: true
            showDotAndDotDot: false
            sortField: FolderListModel.Name
        }
    }

    // The string literals of a QML or JS source, outside comments: [{line, text}]. A `/` where an
    // operand starts (after an operator, or after a keyword such as `return`) begins a regular
    // expression, which is skipped, so a quote inside one isn't read as a string. An escape is
    // read as what it stands for, so "\nCandidates" is two words.
    function literals(src) {
        const regexAfter = ["return", "typeof", "case", "in", "of", "throw", "else", "void", "delete", "new",
                            "await", "yield"]
        const out = []
        let line = 1
        let i = 0
        let prev = ""
        const n = src.length
        while (i < n) {
            const c = src[i]
            if (c === "\n") { ++line; ++i; continue }
            if (c === "/" && src[i + 1] === "/") {
                while (i < n && src[i] !== "\n") ++i
                continue
            }
            if (c === "/" && src[i + 1] === "*") {
                const end = src.indexOf("*/", i + 2)
                const stop = end < 0 ? n : end + 2
                for (let k = i; k < stop; ++k)
                    if (src[k] === "\n") ++line
                i = stop
                continue
            }
            if (c === "\"" || c === "'" || c === "`") {
                const start = line
                let text = ""
                let j = i + 1
                while (j < n && src[j] !== c) {
                    if (src[j] === "\\") {
                        const e = src[j + 1] || ""
                        const hex = e === "u" ? /^[0-9A-Fa-f]{4}/.exec(src.slice(j + 2, j + 6))
                                  : e === "x" ? /^[0-9A-Fa-f]{2}/.exec(src.slice(j + 2, j + 4)) : null
                        if (hex) {
                            text += String.fromCharCode(parseInt(hex[0], 16))
                            j += 2 + hex[0].length
                            continue
                        }
                        if (e === "\n") ++line
                        text += /[nrtbfv0]/.test(e) ? " " : e
                        j += 2
                        continue
                    }
                    if (src[j] === "\n") ++line
                    text += src[j]
                    ++j
                }
                out.push({line: start, text: text})
                i = j + 1
                prev = c
                continue
            }
            if (c === "/" && (prev === "" || "(,=:[!&|?{};+-*%<>~^".indexOf(prev) >= 0)) {
                let j = i + 1
                let inClass = false
                while (j < n && src[j] !== "\n") {
                    if (src[j] === "\\") { j += 2; continue }
                    if (src[j] === "[") inClass = true
                    else if (src[j] === "]") inClass = false
                    else if (src[j] === "/" && !inClass) break
                    ++j
                }
                i = j + 1
                prev = "/"
                continue
            }
            if (/[A-Za-z0-9_$]/.test(c)) {
                let j = i
                while (j < n && /[A-Za-z0-9_$]/.test(src[j])) ++j
                // After a `.` a word is a property, never a keyword.
                prev = prev !== "." && regexAfter.indexOf(src.slice(i, j)) >= 0 ? "" : "a"
                i = j
                continue
            }
            if (c !== " " && c !== "\t" && c !== "\r")
                prev = c
            ++i
        }
        return out
    }

    // The avoided words in `text`: "pin" and "pins" count only when "note " isn't just before.
    function hitsIn(text) {
        const words = []
        avoided.lastIndex = 0
        let m
        while ((m = avoided.exec(text)) !== null) {
            const word = m[0].toLowerCase()
            if ((word === "pin" || word === "pins") && /note $/i.test(text.slice(0, m.index)))
                continue
            words.push(word)
        }
        return words
    }

    // Every .qml and .js file under `folderUrl`, by local path.
    function sources(folderUrl) {
        const files = []
        const queue = [folderUrl]
        while (queue.length > 0) {
            const model = folderModel.createObject(tc, {folder: queue.shift()})
            tryCompare(model, "status", FolderListModel.Ready, 10000)
            for (let r = 0; r < model.count; ++r) {
                const path = String(model.get(r, "filePath"))
                if (model.get(r, "fileIsDir"))
                    queue.push(model.get(r, "fileUrl"))
                else if (/\.(qml|js)$/.test(path))
                    files.push(path)
            }
            model.destroy()
        }
        return files
    }

    function test_the_matcher() { // spec: APP-163, APP-165
        compare(hitsIn("Takes waiting"), [])
        compare(hitsIn("Candidate 2"), ["candidate"])
        compare(hitsIn("the candidate's file"), ["candidate"])
        compare(hitsIn("Waiting for approval"), ["approval"])
        compare(hitsIn("Note pins hidden"), [])
        compare(hitsIn("Note pin 3"), [], "a region note's marker is a note pin")
        compare(hitsIn("Pin 3, open"), ["pin"], "a bare pin is still flagged")
        compare(hitsIn("Pins hidden"), ["pins"])
        compare(hitsIn("Pinned run"), [], "\"pinned\" is the word for a kept run")
        compare(hitsIn("3 stars or more"), ["stars"])
        compare(hitsIn("Open your downloads"), ["downloads"])
        const lits = literals("// \"a candidate\" in a comment\ntext: \"Take 1\" /* 'pin' */\n"
                              + "const r = /\"candidate\"/g\nname: 'Approval'\n")
        compare(lits.map(l => l.line + ":" + l.text), ["2:Take 1", "4:Approval"],
                "comments and regular expressions are skipped")
        compare(literals("text: \"No assets yet.\\nCandidates wait.\"").map(l => hitsIn(l.text)), [["candidates"]],
                "an escape doesn't join two words")
        compare(literals("text: \"Wait\\u2026candidate\"").map(l => hitsIn(l.text)), [["candidate"]],
                "nor does a \\u escape")
        compare(literals("function q(s) { return /\"/.test(s) }\nname: \"Approval\"\n").map(l => l.line + ":" + l.text),
                ["2:Approval"], "a regular expression after `return`")
        compare(literals("const half = total / 2; const t = \"Pins\"").map(l => l.text), ["Pins"],
                "a division after a name stays a division")
        compare(literals("return panel.of / 2 ? \"No candidates yet.\" : \"\"").map(l => l.text), ["No candidates yet.", ""],
                "a property named like a keyword is a name")
    }

    function test_the_kit_copy_avoids_the_glossarys_avoided_words() { // spec: APP-163, APP-164, APP-165
        const root = Qt.resolvedUrl("../qml")
        const files = sources(root)
        verify(files.length > 100, "the scan reads the kit's files (" + files.length + ")")
        for (const name of late)
            verify(files.some(f => f.endsWith("/qml/" + name)), "the scan reads " + name)
        const hits = []
        for (const path of files) {
            const src = TestFiles.read(path)
            verify(src !== null, "read " + path)
            for (const lit of literals(String(src))) {
                if (Object.prototype.hasOwnProperty.call(allowed, lit.text))
                    continue
                const words = hitsIn(lit.text)
                if (words.length > 0)
                    hits.push(path.slice(path.lastIndexOf("/qml/") + 1) + ":" + lit.line + ": " + words.join(", ")
                              + ": " + JSON.stringify(lit.text))
            }
        }
        verify(hits.length === 0, hits.length + " string(s) use an avoided word:\n" + hits.join("\n"))
    }

    // The pages' texts: each `happened`, `matters` and `todo` of explanations.toml, as
    // [{line, code, text}].
    function pageTexts(src) {
        const out = []
        let code = ""
        const lines = String(src).split(/\r?\n/)
        for (let i = 0; i < lines.length; ++i) {
            const head = /^\["([^"]+)"\]/.exec(lines[i])
            if (head) {
                code = head[1]
                continue
            }
            const field = /^(happened|matters|todo) = "(.*)"$/.exec(lines[i])
            if (field)
                out.push({line: i + 1, code: code, text: field[2].replace(/\\"/g, "\"")})
        }
        return out
    }

    function test_the_explanation_pages_avoid_the_glossarys_avoided_words() { // spec: APP-163, APP-165, QA-111
        const url = String(Qt.resolvedUrl("../../../crates/lil-protocol/src/explanations.toml"))
        const path = url.replace(/^file:\/\/\/?/, Qt.platform.os === "windows" ? "" : "/")
        const src = TestFiles.read(path)
        verify(src !== null, "read " + path)
        const texts = pageTexts(src)
        verify(texts.length > 300, "the scan reads every page (" + texts.length + " texts)")
        const hits = []
        for (const t of texts) {
            const words = hitsIn(t.text)
            if (words.length > 0)
                hits.push("explanations.toml:" + t.line + " (" + t.code + "): " + words.join(", ") + ": " + JSON.stringify(t.text))
        }
        verify(hits.length === 0, hits.length + " page text(s) use an avoided word:\n" + hits.join("\n"))
    }
}
