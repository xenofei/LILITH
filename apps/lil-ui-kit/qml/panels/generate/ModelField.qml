// The Generate panel's model: its name (a choice when there are several), what it is best for, how
// many add-ons are on, and in plain words whether it can draw now and what to do when it can't. Each
// file it lacks has a line, with what stands in its place when something does: then a download alone
// doesn't help. Below that, each model the core refuses, with its reason: a broken copy hides the
// model it is a copy of, so there may be none left. It knows no tool: the panel gives it
// `image.profiles`' rows and answers `checkAgain`. What the core says goes through Core.shownText
// (P4a-R8); a file's name, size and folder show as they are.
import QtQuick
import Lilith.UiKit
import "../backups/BackupWords.js" as BackupWords

Column {
    id: root

    required property var core
    // `image.profiles`' rows, and the id of the one that is used.
    property var profiles: []
    property string profileId
    readonly property var profile: profiles.find(p => p.id === profileId) || null
    // The models that can't be used: `image.profiles`' {name, why} and more.
    property var refused: []
    // The rows were read, and why the last read failed (an ErrorBody), or null.
    property bool loaded: false
    property var error: null
    // No ComfyUI is set up on this PC.
    property bool unconfigured: false

    // Whether the model can be asked for pictures now.
    readonly property bool usable: !!profile && (profile.state === "installed" || profile.state === "unchecked")
    readonly property var missing: profile && profile.state === "missing" ? profile.missing || [] : []
    // How many of them have nothing in their place, and have to be downloaded.
    readonly property int _absent: missing.filter(f => !f.instead).length

    readonly property string stateText: {
        if (!profile)
            return error ? "The list of models can't be read: " + root.shown(error.message, 300)
                 : !loaded ? "Reading which models there are."
                 : refused.length === 1
                   ? "No model can be used. The library holds a broken copy, named below. Correct it, or take it out "
                     + "of the library, then press “Check again”."
                 : refused.length > 1
                   ? "No model can be used. The library holds broken copies, named below. Correct them, or take them out "
                     + "of the library, then press “Check again”."
                 : "There is no model to draw with. It comes with LILITH, so something is wrong: open Diagnostics."
        switch (profile.state) {
        case "installed":
            return "Ready."
        case "unchecked":
            return "Ready. Its files are checked once, before the first picture. That can take a few minutes."
        case "missing":
            if (_absent === 0)
                return (missing.length === 1 ? "A file of this model can't be used yet. The line below says why."
                                             : "Files of this model can't be used yet. The lines below say why.")
                       + " Put that right, then press “Check again”."
            return (missing.length === 1 ? "A file of this model is missing. Download it into the folder named here, below"
                    : _absent === missing.length
                      ? "Files of this model are missing. Download each into the folder named here, below"
                    : "Files of this model are missing or can't be used yet. Where a line below says why a file can't be "
                      + "used, put that right. Download the rest, each into the folder named here, below")
                   + " ComfyUI's folder “models”, then press “Check again”."
        default:
            return unconfigured
                   ? "ComfyUI isn't set up yet. It is the free program that draws the pictures on this PC. Install it, "
                     + "write its folder into suite.toml as “root” under [engines.comfyui], then start LILITH again."
                   : "This model can't be used right now. " + root.shown(profile.why || "", 400)
                     + " When that is put right, press “Check again”."
        }
    }

    readonly property alias box: box
    readonly property alias checkButton: checkButton

    signal chosen(string id)
    signal checkAgain()

    function shown(text, max) {
        return core ? core.shownText(String(text), max) : ""
    }

    // The core's words for what stands in a file's place, as a sentence.
    function sentence(words) {
        const said = shown(words, 200)
        return said.charAt(0).toUpperCase() + said.slice(1) + "."
    }

    spacing: Theme.spacing / 2

    LineText {
        tone: "muted"
        text: "Model"
    }

    LineText {
        objectName: "modelName"
        visible: root.profiles.length === 1
        text: root.profile ? root.shown(root.profile.name, 80) : ""
    }

    LComboBox {
        id: box
        visible: root.profiles.length > 1
        width: Math.min(parent.width, 280)
        label: "Model"
        model: root.profiles.map(p => ({text: root.shown(p.name, 80), value: p.id}))
        textRole: "text"
        valueRole: "value"
        onActivated: index => root.chosen(root.profiles[index].id)

        function follow() {
            currentIndex = root.profiles.findIndex(p => p.id === root.profileId)
        }
        onModelChanged: follow()
        Connections {
            target: root
            function onProfileIdChanged() { box.follow() }
        }
    }

    LineText {
        objectName: "modelHint"
        visible: text !== ""
        tone: "muted"
        text: root.profile && (root.profile.best_for || []).length > 0
              ? "Best for " + root.profile.best_for.map(w => root.shown(w, 60)).join(", ") + "." : ""
    }

    LineText {
        objectName: "modelAddOns"
        readonly property int count: root.profile ? (root.profile.add_ons || []).length : 0
        visible: count > 0
        tone: "muted"
        text: count === 1 ? "1 add-on is on." : count + " add-ons are on."
    }

    LineText {
        objectName: "modelState"
        tone: root.usable || (!root.profile && !root.loaded && !root.error) ? "muted" : "warning"
        text: root.stateText
    }

    Repeater {
        model: root.missing

        LineText {
            required property var modelData
            objectName: "missingFile"
            width: root.width
            text: root.shown(modelData.name, 200) + ", " + BackupWords.sizeText(modelData.size) + ", folder “"
                  + root.shown(modelData.folder, 80) + "”"
                  + (modelData.instead ? ". " + root.sentence(modelData.instead) : "")
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
        }
    }

    Repeater {
        model: root.refused

        LineText {
            required property var modelData
            objectName: "refusedModel"
            width: root.width
            tone: "warning"
            text: "“" + root.shown(modelData.name, 80) + "” can't be used: " + root.shown(modelData.why, 400)
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
        }
    }

    LButton {
        id: checkButton
        visible: !root.usable && (root.loaded || root.error !== null)
        requiresCore: true
        core: root.core
        text: "Check again"
        onClicked: root.checkAgain()
    }
}
