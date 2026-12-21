// The recent errors by code (ARCH-121, QA-083), each headed by its code's title (its page's first
// sentence, never the code), from `diagnostics.recent`, read again on each
// event of the `diagnostics` topic, at most once a second: an event names the code but not the
// message. The core keeps them redacted; they can still name your files, so they are shown as
// untrusted text and logged nowhere new. A row names no tool or job id: a row for a job's failure
// offers "Show the job", which opens it. Each row
// opens its code's page inline ("What this means", folded). The rows are kept by code and updated in
// place, so a re-read leaves the keyboard focus where it was.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "DiagnosticsText.js" as Words

LCard {
    id: root

    required property var core
    property bool active: true

    readonly property var rows: errorsRead.result && errorsRead.result.errors ? errorsRead.result.errors : []
    readonly property alias rowsModel: rowsModel

    signal showJob(string jobId)

    onRowsChanged: syncRows()

    // The keyboard focus out of `doomed` rows' buttons, to the next tab stop outside them, rather than
    // to nothing as they go.
    function leaveRows(doomed) {
        const holder = doomed.find(r => r && r.jobButton.activeFocus)
        if (!holder)
            return
        const inDoomed = item => {
            for (let p = item; p; p = p.parent) {
                if (doomed.indexOf(p) >= 0)
                    return true
            }
            return false
        }
        let next = holder.jobButton.nextItemInFocusChain(true)
        for (let n = 0; next && inDoomed(next) && n < 60; ++n)
            next = next.nextItemInFocusChain(true)
        if (next && !inDoomed(next))
            next.forceActiveFocus(Qt.TabFocusReason)
    }

    // `rowsModel` made the same as `rows`, moving a kept row rather than making it again.
    function syncRows() {
        const wanted = rows.map(r => ({
            code: String(r.code), times: r.count, first_at: String(r.first_at), last_at: String(r.last_at),
            last_message: String(r.last_message), last_tool: r.last_tool ? String(r.last_tool) : "",
            last_job_id: r.last_job_id ? String(r.last_job_id) : ""
        }))
        for (let i = 0; i < wanted.length; ++i) {
            let at = -1
            for (let j = i; j < rowsModel.count && at < 0; ++j) {
                if (rowsModel.get(j).code === wanted[i].code)
                    at = j
            }
            if (at < 0) {
                rowsModel.insert(i, wanted[i])
                continue
            }
            if (at !== i)
                rowsModel.move(at, i, 1)
            if (wanted[i].last_job_id === "")
                leaveRows([rowsRepeater.itemAt(i)])
            rowsModel.set(i, wanted[i])
        }
        if (rowsModel.count > wanted.length) {
            const going = []
            for (let i = wanted.length; i < rowsModel.count; ++i)
                going.push(rowsRepeater.itemAt(i))
            leaveRows(going)
            rowsModel.remove(wanted.length, rowsModel.count - wanted.length)
        }
    }

    function headLine(row) {
        const times = row.times === 1 ? "once" : MoneyText.count(String(row.times)) + " times"
        return Words.findingTitle(core, row.code) + " · " + times
    }

    function detailLine(row) {
        const parts = []
        if (row.times > 1)
            parts.push("first " + Words.when(core, row.first_at))
        parts.push("last " + Words.when(core, row.last_at))
        return parts.join(", ")
    }

    readonly property ToolRead errorsRead: ToolRead {
        id: errorsRead
        core: root.core
        tool: "diagnostics.recent"
        args: ({limit: 50})
        topic: "diagnostics"
        // Its refusal isn't recorded, so no event follows it: the window's end is its retry.
        retryWhenWindowEnds: true
        active: root.active
        onTopicEvent: root.errorsRead.request()
    }

    ListModel {
        id: rowsModel
    }

    title: "Recent errors"

    Column {
        width: parent.width
        spacing: Theme.spacing

        ErrorLine {
            core: root.core
            error: errorsRead.error
        }
        LineText {
            visible: errorsRead.loaded && root.rows.length === 0
            tone: "muted"
            text: "No errors since the core started."
        }

        Repeater {
            id: rowsRepeater
            model: rowsModel
            delegate: Column {
                id: row
                readonly property alias jobButton: jobButton
                required property string code
                required property int times
                required property string first_at
                required property string last_at
                required property string last_message
                required property string last_tool
                required property string last_job_id

                width: parent ? parent.width : 0
                spacing: 2

                LineText {
                    text: root.headLine(row)
                    font.bold: true
                }
                LineText {
                    tone: "muted"
                    text: root.detailLine(row)
                }
                LineText {
                    text: Words.shown(root.core, row.last_message, 600)
                }
                PageSection {
                    objectName: "errorPage"
                    core: root.core
                    code: row.code
                    expanded: false
                }
                LButton {
                    id: jobButton
                    visible: row.last_job_id !== ""
                    text: "Show the job"
                    Accessible.name: "Show the job that failed: " + Words.findingTitle(root.core, row.code)
                    onClicked: root.showJob(row.last_job_id)
                }
            }
        }
    }
}
