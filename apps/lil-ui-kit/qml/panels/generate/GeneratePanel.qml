// The Generate panel (plan FP; Appendix H "Picture tools", Appendix J "App state"): you write what a
// picture should show, a model on this PC draws some quick ones, and they open in Review.
//
// The fields come from `image.profiles` (ModelField, SizeField, SeedField) and go out as one
// `image.generate` (generateCall.js); its job is RunStatus's. A second request while one runs is
// sent as the first was, and the core lets it wait. While Generate can't be used, the line beside it
// says why (`blocked`).
//
// Two reads, both only while the panel is on the screen: `image.profiles`, read again whenever the
// engine changes, when a job ends (its files are checked by then), by "Check again" and when somebody
// asks why "Finish this one" is off, since nothing tells of a file put into its folder; and
// `engines.status`, only to tell a PC without ComfyUI from a ComfyUI that can't be used.
//
// **What is kept** (`generate.json`, ShellState.generateState): the fields, and the last job with the
// workspace it was asked for in, so the panel finds its job again after a restart. It is written half
// a second after the last change, and at once when the panel sends, is hidden or goes. **The prompt is
// private:** it is in the fields, in that file and in the call, and in no log line, error or name.
//
// **A job belongs to its workspace**, as in the Jobs panel: while the window is in another one, the
// panel shows no job and counts none, and it follows its last one again when the window is back. The
// fields stay. What was sent before the change belongs to the workspace it was sent in, also when its
// answer comes after it (`_cameLate`).
//
// "Add to the last picture as a new round" shows once a request has made a picture that this
// workspace holds. After a restart that is known when the last job is found again.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "../../core/FinishState.js" as FinishState
import "../../core/Refs.js" as Refs
import "../inspector/InspectorScroll.js" as Scroll
import "generateCall.js" as Call

FocusScope {
    id: root

    required property var core
    required property string title
    // The shared panels' state folder (Panels.js wantsStateDir, sharedState).
    property string stateDir
    // True from the first time the panel is on the screen, then for good (P4c-R18).
    property bool shown
    // The shell (`openPanelOn`), or null.
    property var shell: null

    // How long after the last change the state is written; a test sets less.
    property int stateWriteMs: 500

    readonly property alias promptField: promptField
    readonly property alias negativeField: negativeField
    readonly property alias modelField: modelField
    readonly property alias sizeField: sizeField
    readonly property alias seedField: seedField
    readonly property alias countBox: countBox
    readonly property alias newRoundBox: newRoundBox
    readonly property alias generateButton: generateButton
    readonly property alias status: status
    readonly property alias scroller: scroller
    readonly property alias profilesRead: profilesRead
    readonly property alias enginesRead: enginesRead

    readonly property var profiles: profilesRead.result ? profilesRead.result.profiles || [] : []
    // The model used: the one chosen while it is there and can be used, else the default one, else
    // the first.
    readonly property var profile: profiles.find(p => p.id === _chosenProfile) || profiles.find(p => p.is_default)
                                   || profiles[0] || null
    property string _chosenProfile

    // The id of the workspace the window is in, "" for none.
    readonly property string workspaceId: core && core.workspace ? String(core.workspace.id) : ""
    // The last job {job_id, workspace}, as generate.json keeps it, or null.
    property var last: null
    // The ref of the asset that a request of this panel last put pictures into, "" for none.
    property string lastAsset
    readonly property bool canAddRound: lastAsset !== "" && Refs.ofWorkspace(lastAsset, workspaceId)
    property bool newRound: false

    // What came of the last request that didn't become a job.
    property string sendProblem
    // Why Generate can't be used now, "" when it can.
    readonly property string blocked: {
        if (!core || core.connection !== "ready")
            return "LILITH's core isn't connected. This comes back by itself."
        if (status.sending)
            return "Your request is on its way."
        if (workspaceId === "")
            return "No workspace is open. Open one first: the pictures are kept there."
        if (!profile)
            return profilesRead.loaded || profilesRead.error ? "There is no model to draw with. See “Model” above."
                                                             : "Reading which models there are."
        if (!modelField.usable)
            return "This model can't draw yet. “Model” above says why."
        if (promptField.text.trim() === "")
            return "Write what the picture should show."
        if (seedField.mode === "fixed" && seedField.seed === null)
            return "Type a seed from 0 to " + Call.MAX_SEED + ", or choose Random."
        return ""
    }

    Accessible.role: Accessible.Pane
    Accessible.name: title

    // ---- sending ------------------------------------------------------------------------------

    // The call whose answer the panel waits for, or null.
    property var _sendCall: null

    function generate() {
        // A number typed and not left yet counts too.
        sizeField.commit()
        if (blocked !== "") {
            Accessible.announce(blocked)
            return
        }
        const fields = {prompt: promptField.text, negative: negativeField.text, width: sizeField.sizeWidth,
                        height: sizeField.sizeHeight, seedMode: seedField.mode, seed: seedField.seed,
                        count: countBox.currentIndex + 1}
        const args = Call.request(fields, profile, String(core.project || ""),
                                  newRound && canAddRound ? Refs.assetOf(lastAsset) : null)
        const workspace = workspaceId
        sendProblem = ""
        status.sending = true
        flushState()
        const call = CoreCall.call(core, "image.generate", args, {
            owner: root,
            slow: () => {
                if (root._sendCall === call)
                    status.answerIsSlow()
            },
            ok: r => {
                const s = r.structured || {}
                const job = {job_id: String(s.job_id), workspace: workspace}
                if (root._sendCall !== call) {
                    root._cameLate(job)
                    return
                }
                root._sendCall = null
                root.last = job
                root._asked = {job: job.job_id, seeds: s.seeds || [], profile: String(s.profile || "")}
                status.answered(job.job_id, (s.seeds || []).length)
                root.flushState()
            },
            error: e => {
                if (root._sendCall !== call)
                    return
                root._sendCall = null
                status.sending = false
                root.sendProblem = e.code === "core.unreachable" && e.data && e.data.sent
                                   ? "The connection was lost before an answer came, so your request may have been taken. "
                                     + "Look in the Jobs panel before you send it again."
                                   : "Nothing was started. " + root._shownError(e)
                if (e.code === "model.missing")
                    profilesRead.request()
            }
        })
        _sendCall = call
    }

    function _shownError(e) {
        const hint = e.fix && e.fix.user_hint ? " " + core.shownText(String(e.fix.user_hint), 300) : ""
        return core.shownText(String(e.message || ""), 400) + hint
    }

    onSendProblemChanged: if (sendProblem !== "") Accessible.announce(sendProblem)

    // ---- the last job ---------------------------------------------------------------------------

    // What the answer to `job` told: its seeds and its model.
    property var _asked: ({job: "", seeds: [], profile: ""})
    // Only when every picture was made: then take n drew with the nth seed.
    readonly property var lastSeeds: status.result && !status.result.stopped && _asked.job === status.jobId ? _asked.seeds : []

    // The model of the job shown. A job found again doesn't tell its own, so its picture counts as the
    // chosen model's: the core decides by its recipe.
    readonly property string _drawnWith: _asked.job === status.jobId && _asked.profile !== "" ? _asked.profile
                                         : profile ? profile.id : ""

    // Follows the last job when it is of the workspace the window is in.
    function _followLast() {
        if (last && last.workspace === workspaceId)
            status.follow(last.job_id, 0)
    }

    // `job` {job_id, workspace} is what became of a call that was sent before the window's workspace
    // changed. It is the last job now, but it doesn't take the place of another workspace's that is shown.
    function _cameLate(job) {
        if (job.workspace !== workspaceId && status.jobId !== "")
            return
        last = job
        _followLast()
        flushState()
    }

    onWorkspaceIdChanged: {
        if (!_made)
            return
        _sendCall = null
        sendProblem = ""
        status.clear()
        if (shown)
            _followLast()
    }

    function _openInReview() {
        const r = status.result
        if (r && shell && typeof shell.openPanelOn === "function")
            shell.openPanelOn("review", "showView", {ref: String(r.ref).replace(/[@#].*$/, ""), view: "grid", run: r.run_id}, true)
    }

    // The keyboard goes on to what can be done next, when the button that had it is gone.
    function _refocus() {
        if (!activeFocus)
            return
        const next = [status.openButton, status.retryButton, status.cancelButton].find(b => b.visible && b.enabled)
        ;(next || promptField.field).forceActiveFocus(Qt.OtherFocusReason)
    }

    // ---- generate.json --------------------------------------------------------------------------

    property bool _made: false
    // What the file holds, as it was last read or written.
    property string _kept

    function _state() {
        return JSON.stringify({
            prompt: promptField.text, negative: negativeField.text,
            width: sizeField.sizeWidth || null, height: sizeField.sizeHeight || null,
            seed_mode: seedField.mode, seed: seedField.seed, count: countBox.currentIndex + 1,
            profile: _chosenProfile !== "" ? _chosenProfile : null, new_round: newRound, last: last
        })
    }

    function _readState() {
        const s = JSON.parse(ShellState.generateState(stateDir))
        promptField.text = s.prompt || ""
        negativeField.text = s.negative || ""
        sizeField.set(s.width || 0, s.height || 0)
        seedField.set(s.seed_mode || "random", s.seed)
        countBox.currentIndex = (s.count || 4) - 1
        _chosenProfile = s.profile || ""
        newRound = s.new_round === true
        last = s.last || null
        _kept = _state()
    }

    function changed() {
        if (_made)
            writeWait.restart()
    }

    function flushState() {
        writeWait.stop()
        const state = _state()
        if (!_made || stateDir === "" || state === _kept)
            return
        const why = ShellState.setGenerateState(stateDir, state)
        if (why === "")
            _kept = state
        else
            console.log("Generate: its state wasn't kept: " + why)
    }

    onLastChanged: changed()
    onNewRoundChanged: changed()

    Timer {
        id: writeWait
        interval: root.stateWriteMs
        onTriggered: root.flushState()
    }

    Component.onCompleted: {
        // The keyboard starts in the prompt.
        promptField.field.focus = true
        _readState()
        _made = true
        if (shown)
            _followLast()
    }
    Component.onDestruction: flushState()
    onShownChanged: {
        if (shown && _made)
            _followLast()
    }
    onVisibleChanged: if (!visible) flushState()

    // ---- the reads ------------------------------------------------------------------------------

    ToolRead {
        id: profilesRead
        core: root.core
        tool: "image.profiles"
        args: root.core && root.core.project ? {project: root.core.project} : {}
        active: root.shown && root.visible
        onArgsChanged: if (root._made && root.core) request()
    }

    ToolRead {
        id: enginesRead
        core: root.core
        tool: "engines.status"
        topic: "engines"
        active: root.shown && root.visible
        onReloading: profilesRead.request()
        onTopicEvent: {
            request()
            profilesRead.request()
        }
    }

    readonly property bool _unconfigured: {
        const engines = enginesRead.result ? enginesRead.result.engines || [] : null
        const comfy = engines ? engines.find(e => e.engine === "comfyui") : null
        return !!engines && (!comfy || (comfy.class === "none" && !comfy.launch_profile))
    }

    Connections {
        target: root.Window.window
        function onActiveFocusItemChanged() {
            Scroll.reveal(scroller, content, root.Window.window ? root.Window.window.activeFocusItem : null)
        }
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.surface
    }

    Keys.onPressed: event => Scroll.key(scroller, event)

    Flickable {
        id: scroller
        anchors.fill: parent
        anchors.margins: Theme.spacing
        clip: true
        contentWidth: width
        contentHeight: content.height
        boundsBehavior: Flickable.StopAtBounds

        Column {
            id: content
            width: scroller.width
            spacing: Theme.spacing * 1.5

            ModelField {
                id: modelField
                width: parent.width
                core: root.core
                profiles: root.profiles
                profileId: root.profile ? root.profile.id : ""
                refused: profilesRead.result ? profilesRead.result.refused || [] : []
                loaded: profilesRead.loaded
                error: profilesRead.error
                unconfigured: root._unconfigured
                onChosen: id => {
                    root._chosenProfile = id
                    root.changed()
                }
                onCheckAgain: {
                    profilesRead.request()
                    enginesRead.request()
                }
            }

            PromptField {
                id: promptField
                width: parent.width
                label: "Prompt"
                placeholder: "What the picture should show"
                minLines: 3
                maxLines: 10
                onEdited: root.changed()
                onSubmitted: root.generate()
            }

            PromptField {
                id: negativeField
                width: parent.width
                visible: !!root.profile && root.profile.uses_negative === true
                label: "Avoid"
                placeholder: "What it should not show"
                maxLines: 6
                onEdited: root.changed()
                onSubmitted: root.generate()
            }

            SizeField {
                id: sizeField
                width: parent.width
                profile: root.profile
                onEdited: root.changed()
            }

            Grid {
                id: pair
                width: parent.width
                columns: width >= 300 ? 2 : 1
                columnSpacing: Theme.spacing * 2
                rowSpacing: Theme.spacing * 1.5
                readonly property real cell: columns === 2 ? (width - columnSpacing) / 2 : width

                Column {
                    width: pair.cell
                    spacing: Theme.spacing / 2

                    LineText {
                        tone: "muted"
                        text: "Pictures"
                    }
                    LComboBox {
                        id: countBox
                        width: Math.min(parent.width, 100)
                        label: "Pictures"
                        model: Array.from({length: Call.MAX_COUNT}, (_, i) => String(i + 1))
                        onCurrentIndexChanged: root.changed()
                    }
                }

                SeedField {
                    id: seedField
                    width: pair.cell
                    lastSeeds: root.lastSeeds
                    onEdited: root.changed()
                }
            }

            LCheckBox {
                id: newRoundBox
                visible: root.canAddRound
                width: Math.min(parent.width, implicitWidth)
                text: "Add to the last picture as a new round"
                checked: root.newRound
                onToggled: root.newRound = checked
                // On two lines in a narrow panel, where the kit's own cuts the text.
                contentItem: Text {
                    leftPadding: newRoundBox.indicator.width + newRoundBox.spacing
                    text: newRoundBox.text
                    textFormat: Text.PlainText
                    font: newRoundBox.font
                    color: Theme.text
                    wrapMode: Text.Wrap
                }
            }

            Flow {
                width: parent.width
                spacing: Theme.spacing

                LButton {
                    id: generateButton
                    primary: true
                    requiresCore: true
                    core: root.core
                    enabled: root.blocked === ""
                    text: "Generate"
                    onClicked: root.generate()
                }

                LineText {
                    id: blockedLine
                    objectName: "blocked"
                    readonly property real beside: parent.width - generateButton.width - parent.spacing
                    width: beside >= 160 ? beside : parent.width
                    visible: text !== ""
                    tone: root.sendProblem !== "" && root.blocked === "" ? "warning" : "muted"
                    text: root.blocked !== "" ? root.blocked : root.sendProblem
                }
            }

            RunStatus {
                id: status
                width: parent.width
                core: root.core
                workspace: root.workspaceId
                firstCheck: !!root.profile && root.profile.state === "unchecked"
                finishState: FinishState.of(profilesRead.result ? root.profiles : null, root._drawnWith)
                onWaitStopped: {
                    if (root._sendCall)
                        root._sendCall.cancel()
                    root._sendCall = null
                    status.sending = false
                    root.sendProblem = "The answer was too slow in coming, so your request may still be taken. "
                                       + "Look in the Jobs panel before you send it again."
                }
                onRetried: job => {
                    // It draws with new seeds, which nobody tells.
                    root._asked = {job: job.job_id, seeds: [], profile: root._drawnWith}
                    root.last = {job_id: job.job_id, workspace: root.workspaceId}
                    root.flushState()
                }
                onFinishing: answer => {
                    // Its seed is the draft's, when that is known.
                    root._asked = {job: String(answer.job_id), seeds: root.lastSeeds, profile: String(answer.profile || "")}
                    root.last = {job_id: String(answer.job_id), workspace: root.workspaceId}
                    root.flushState()
                }
                onCameLate: (id, workspace) => root._cameLate({job_id: id, workspace: workspace})
                onFinishAskedWhy: profilesRead.request()
                onFinishRefused: error => {
                    if (error.code === "model.missing")
                        profilesRead.request()
                }
                onOpenAsked: root._openInReview()
                onFocusFreed: Qt.callLater(root._refocus)
                onResultChanged: {
                    if (result)
                        root.lastAsset = String(result.ref || "")
                }
                onSettledChanged: {
                    if (settled && jobId !== "")
                        profilesRead.request()
                }
            }
        }
    }
}
