// The Inspector's Info tab (APP-145, CORE-156; OD-16; P4c-R36), for the one asset shown: its marks
// (the tags as chips with an add field, the rating as stars, the label as dots), the fields of the
// preset chosen (Generation, File, QA, Usage), and the status log as a timeline.
//
// Edits go through the panel's `edit` (to what the scope chip says), which sends `asset.mark`:
// `add_tags` / `remove_tags`, `rating`, `label` (`null` clears). The controls show the asset as read
// (AssetDetail): a change shows when the core's `mark` event has been read. They are disabled while
// the panel can't write (`panel.canWrite`), the reason in their accessible description.
//
// Filter links (P4c-R36): the project, type, status, each tag (a chip's click, also while writes
// are off: only its remove control is), the rating ("N stars or more"), the label, each flag of the
// takes and every status of the status log and of the last status change set the Asset browser's
// filter. Every other value (the version, seeds, models, sizes, dates, counts) is plain text.
//
// The tag field (Review Focus 2): typing fires no key of the shell or the browser's scope (a text
// field keeps its keys); Return adds the tag and keeps the field focused; Escape clears the text
// first, and leaves the field (for the tab row) second. Text typed and not added goes when another
// asset is shown: it was typed for the one before.
//
// The keyboard (APP-156): a control that takes it comes into view (InspectorScroll); Page Up, Page
// Down, Home and End that the focused control doesn't use scroll the tab (the panel's asset view).
//
// What is shown is worked out again when the asset is read (`updated()`), a version's recipe comes
// in (`versionRead`) or the preset changes, and replaces what is shown only when it differs, so a
// read that changes nothing keeps the keyboard where it is.
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "InspectorScroll.js" as Scroll
import "../../core/StatusWords.js" as StatusWords

Flickable {
    id: tab

    required property var panel

    // The preset shown: "generation", "file", "qa" or "usage".
    property string preset: "generation"
    readonly property var presets: [{value: "generation", text: "Generation"}, {value: "file", text: "File"},
                                    {value: "qa", text: "QA"}, {value: "usage", text: "Usage"}]
    // What is shown: [{key, label, text, link, description}], the tags as given, the rating, the
    // label, and the timeline's entries.
    property var fields: []
    property var tagList: []
    property int rating: 0
    property string label: ""
    property var timeline: []
    // The asset (its key) whose read values are shown: when it goes (trash, moved, unknown) or a
    // later read of it fails, they stay shown.
    property string _shownKey

    // The recipe keys shown first, in this order (a map reaches QML with its keys sorted), and
    // their names; any other key follows by its own name.
    readonly property var recipeOrder: ["tool", "source", "model", "seed", "prompt", "negative", "steps", "cfg",
                                        "sampler", "scheduler", "width", "height"]
    readonly property var recipeNames: ({tool: "Tool", source: "Source", model: "Model", seed: "Seed",
                                         prompt: "Prompt", negative: "Negative prompt", steps: "Steps", cfg: "CFG",
                                         sampler: "Sampler", scheduler: "Scheduler", width: "Width",
                                         height: "Height"})

    objectName: "infoTab"
    contentWidth: width
    contentHeight: column.implicitHeight + Theme.spacing
    clip: true
    boundsBehavior: Flickable.StopAtBounds

    function _set(name, value) {
        if (JSON.stringify(tab[name]) !== JSON.stringify(value))
            tab[name] = value
    }

    function _list(v) {
        return v === undefined || v === null ? [] : Array.from(v)
    }

    function refresh() {
        const d = panel.detail
        const key = panel.keyOf(panel.assetRef)
        if ((d.gone || d.error !== undefined) && _shownKey === key)
            return
        _shownKey = d.loaded && !d.gone && d.error === undefined ? key : ""
        const s = d.summary || {}
        _set("tagList", _list(s.tags).map(t => String(t)))
        _set("rating", Number(s.rating) || 0)
        _set("label", typeof s.label === "string" ? s.label : "")
        _set("timeline", panel.rowsOf(d.timeline).map(e => ({
            from: String(e.from || ""), to: String(e.to || ""),
            fromText: StatusWords.word(e.from, panel.shownText), toText: StatusWords.word(e.to, panel.shownText),
            who: "by " + panel.shownText(e.by, 80) + ", " + panel.when(e.utc)
        })))
        _set("fields", fieldsFor(preset, s, d))
    }

    // A verdict of a QA check as text.
    function verdict(v) {
        if (v && typeof v === "object")
            return panel.shownText(v.verdict !== undefined ? v.verdict : JSON.stringify(v), 60)
        return panel.shownText(v, 60)
    }

    function fieldsFor(which, s, d) {
        const out = []
        const add = (key, label, text, link, description, detail) =>
            out.push({key: key, label: label, text: text, link: link || null, description: description || "",
                      detail: detail || ""})
        add("project", "Project", s.project ? panel.shownText(s.project, 100) : "None",
            s.project ? {field: "project", value: String(s.project)} : null, "Shows this project in the Asset browser")
        add("type", "Type", s.type ? panel.idWords(s.type) : "None",
            s.type ? {field: "type", value: String(s.type)} : null, "Shows the assets of this type in the Asset browser")
        add("status", "Status", s.status ? StatusWords.word(s.status, panel.shownText) : "None",
            s.status ? {field: "status", value: String(s.status)} : null,
            "Shows the assets with this status in the Asset browser")
        if (which === "generation") {
            const v = typeof s.approved_version === "string" ? s.approved_version : ""
            add("version", "Version", v !== "" ? panel.shownText(v, 40) : "None sealed yet")
            if (v !== "") {
                const vd = d.version(v)
                const recipe = vd && !vd.error && vd.recipe && typeof vd.recipe === "object" ? vd.recipe : null
                if (vd === null || vd === undefined) {
                    add("recipe", "Recipe", "Reading the recipe…")
                } else if (vd.error) {
                    add("recipe", "Recipe", "Couldn't read the recipe: "
                        + panel.shownText(vd.error.message || vd.error.code, 200))
                } else if (!recipe || Object.keys(recipe).filter(k => k !== "untrusted").length === 0) {
                    add("recipe", "Recipe", "No recipe recorded.")
                } else {
                    const keys = Object.keys(recipe).filter(k => k !== "untrusted")
                    const known = recipeOrder.filter(k => keys.indexOf(k) >= 0)
                    const rest = keys.filter(k => recipeOrder.indexOf(k) < 0).sort()
                    for (const k of known.concat(rest)) {
                        const value = recipe[k]
                        const text = value !== null && typeof value === "object" ? JSON.stringify(value) : value
                        add("recipe_" + k, recipeNames[k] || panel.shownText(k, 60), panel.shownText(text, 2000))
                    }
                    if (recipe.untrusted === true)
                        add("recipe_untrusted", "Trust", "Untrusted: read from an imported file")
                }
            }
        } else if (which === "file") {
            const display = s.display && typeof s.display === "object" ? s.display : null
            const path = display && typeof display.path === "string" ? display.path : ""
            add("display", "Display file", path !== "" ? panel.shownText(path.slice(path.lastIndexOf("/") + 1), 200) : "None")
            add("kind", "Kind", display && display.media_kind ? panel.shownText(display.media_kind, 40) : "None")
            add("hash", "Content hash", display && display.sha256 ? panel.shownText(String(display.sha256).slice(0, 16), 20) + "…"
                                                                    : "None")
            add("updated", "Updated", s.updated ? panel.when(s.updated) : "Unknown")
            add("versions", "Versions", String(d.versions.rowCount()))
            const external = Array.isArray(s.external) ? s.external.length > 0
                           : s.external && typeof s.external === "object" ? _list(s.external).length > 0
                           : s.external === true
            add("external", "Linked outside file", external ? "Yes" : "No")
            add("working_doc", "Working document", s.working_doc === true ? "Yes" : "No")
        } else if (which === "qa") {
            const repair = s.repair && typeof s.repair === "object" && s.repair.kind ? ": " + panel.idWords(s.repair.kind) : ""
            add("repair", "Needs repair", s.needs_repair === true ? "Yes" + repair : "No")
            const trust = s.trust && typeof s.trust === "object" ? s.trust : {}
            const untrusted = Object.keys(trust).filter(k => trust[k] && trust[k].state === "untrusted").length
            add("untrusted", "Untrusted files", untrusted === 0 ? "None" : untrusted === 1 ? "1 file" : untrusted + " files")
            let checks = 0
            for (const t of panel.rowsOf(d.takes)) {
                const qa = t.qa && typeof t.qa === "object" ? t.qa : {}
                const names = Object.keys(qa)
                if (names.length === 0)
                    continue
                ++checks
                add("qa_" + t.round + "_" + t.take, "Round " + t.round + ", take " + t.take,
                    panel.shownText(names.map(n => n + ": " + verdict(qa[n])).join(", "), 500))
            }
            if (checks === 0)
                add("qa", "QA checks", "None recorded")
        } else if (which === "usage") {
            add("runs_waiting", "Rounds waiting", String(Number(s.runs_waiting) || 0))
            add("open_notes", "Open notes", String(Number(s.open_notes) || 0))
            add("uses", "Uses", String(d.uses.rowCount()))
            add("used_by", "Used by", String(d.usedBy.rowCount()))
            const lc = s.last_change && typeof s.last_change === "object" ? s.last_change : null
            if (lc && lc.to)
                add("last_change", "Last status change", StatusWords.word(lc.to, panel.shownText), {field: "status", value: String(lc.to)},
                    "Shows the assets with this status in the Asset browser",
                    "by " + panel.shownText(lc.by, 40) + ", " + panel.when(lc.utc))
            else
                add("last_change", "Last status change", "None")
            const counts = {pick: 0, reject: 0}
            for (const t of panel.rowsOf(d.takes)) {
                if (t.flag === "pick" || t.flag === "reject")
                    counts[t.flag] += 1
            }
            const takes = n => n + (n === 1 ? " take" : " takes")
            if (counts.pick > 0)
                add("flag_pick", "Flag", "Picked: " + takes(counts.pick), {field: "flag", value: ["pick"]},
                    "Shows the assets with a picked take in the Asset browser")
            if (counts.reject > 0)
                add("flag_reject", "Flag", "Rejected: " + takes(counts.reject), {field: "flag", value: ["reject"]},
                    "Shows the assets with a rejected take in the Asset browser")
            if (counts.pick + counts.reject === 0)
                add("flags", "Flags", "No take is flagged")
        }
        return out
    }

    // After a tag chip's removal, the keyboard goes to the chip in its place once the tags are read
    // again (the panel's refocusChips).
    property int _refocusAt: -1
    property string _refocusTag

    onTagListChanged: {
        if (_refocusAt < 0 || tagList.some(t => t.toLowerCase() === _refocusTag.toLowerCase()))
            return
        const at = _refocusAt
        _refocusAt = -1
        Qt.callLater(() => tab.panel.refocusChips(tab, chipRepeater, tagField, at))
    }

    function addTag(field) {
        const t = field.text.trim()
        if (t === "")
            return
        if (panel.edit("tags", {add_tags: [t]}))
            field.text = ""
    }

    function labelName(name) {
        return ["red", "yellow", "green", "blue", "purple"].indexOf(name) >= 0
               ? name.charAt(0).toUpperCase() + name.slice(1) : panel.shownText(name, 40)
    }

    onPresetChanged: refresh()
    Component.onCompleted: refresh()

    // The asset shown (its key): text typed for another one is cleared.
    readonly property string _assetKey: panel.keyOf(panel.assetRef)
    on_AssetKeyChanged: tagField.text = ""

    Connections {
        target: tab.Window.window
        function onActiveFocusItemChanged() {
            Scroll.reveal(tab, column, tab.Window.window.activeFocusItem)
        }
    }

    Connections {
        target: tab.panel.detail
        function onUpdated() {
            tab.refresh()
        }
        function onVersionRead(version) {
            tab.refresh()
        }
    }

    Column {
        id: column
        width: tab.width
        spacing: Theme.spacing

        Text {
            objectName: "editError"
            visible: text !== ""
            width: parent.width
            text: tab.panel.editError
            textFormat: Text.PlainText
            color: Theme.warning
            font.pixelSize: Theme.fontSize
            wrapMode: Text.Wrap
            maximumLineCount: 3
            elide: Text.ElideRight
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Column {
            width: parent.width
            spacing: Theme.spacing / 4

            Text {
                text: "Tags"
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize - 2
                Accessible.ignored: true
            }

            Flow {
                width: parent.width
                spacing: Theme.spacing / 2

                Repeater {
                    id: chipRepeater
                    model: tab.tagList

                    // A filter link always; its remove control (× and Delete) only while writes are on.
                    LChip {
                        required property string modelData
                        required property int index
                        readonly property string tag: modelData
                        objectName: "tagChip"
                        width: Math.min(implicitWidth, tab.width)
                        text: tab.panel.shownText(modelData, 80)
                        removable: tab.panel.canWrite
                        Accessible.name: "Tag " + text
                        Accessible.description: tab.panel.tagChipDescription()
                        onClicked: tab.panel.filter("tags", [modelData])
                        onRemoveRequested: {
                            if (tab.panel.edit("tags", {remove_tags: [modelData]})) {
                                tab._refocusAt = index
                                tab._refocusTag = modelData
                            }
                        }
                    }
                }

                LTextField {
                    id: tagField
                    objectName: "tagField"
                    width: Math.min(180, tab.width)
                    label: "Add a tag"
                    placeholderText: "Add a tag"
                    requiresCore: true
                    enabled: tab.panel.canWrite
                    Accessible.description: tab.panel.canWrite ? "Return adds the tag" : tab.panel.writeBlock
                    Keys.onReturnPressed: event => {
                        tab.addTag(tagField)
                        event.accepted = true
                    }
                    Keys.onEnterPressed: event => {
                        tab.addTag(tagField)
                        event.accepted = true
                    }
                    Keys.onEscapePressed: event => {
                        if (tagField.text !== "")
                            tagField.text = ""
                        else
                            tab.panel.focusTabs()
                        event.accepted = true
                    }
                }
            }
        }

        Column {
            width: parent.width
            spacing: Theme.spacing / 4

            Text {
                text: "Rating"
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize - 2
                Accessible.ignored: true
            }

            Row {
                spacing: Theme.spacing

                LStars {
                    objectName: "ratingStars"
                    value: tab.rating
                    requiresCore: true
                    enabled: tab.panel.canWrite
                    Accessible.description: tab.panel.canWrite ? "" : tab.panel.writeBlock
                    onRated: value => tab.panel.edit("rating", {rating: value})
                }

                InspectorLink {
                    objectName: "ratingLink"
                    visible: tab.rating > 0
                    anchors.verticalCenter: parent.verticalCenter
                    text: tab.rating + " or more"
                    Accessible.name: "Rating " + text
                    Accessible.description: "Shows the assets rated " + tab.rating + " or more in the Asset browser"
                    onClicked: tab.panel.filter("rating_min", tab.rating)
                }
            }
        }

        Column {
            width: parent.width
            spacing: Theme.spacing / 4

            Text {
                text: "Label"
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize - 2
                Accessible.ignored: true
            }

            Row {
                spacing: Theme.spacing

                LLabelDots {
                    objectName: "labelDots"
                    value: tab.label
                    requiresCore: true
                    enabled: tab.panel.canWrite
                    Accessible.description: tab.panel.canWrite ? "" : tab.panel.writeBlock
                    onLabelled: value => tab.panel.edit("label", {label: value === "" ? null : value})
                }

                InspectorLink {
                    objectName: "labelLink"
                    visible: tab.label !== ""
                    anchors.verticalCenter: parent.verticalCenter
                    text: tab.labelName(tab.label)
                    Accessible.name: "Label " + text
                    Accessible.description: "Shows the assets with this label in the Asset browser"
                    onClicked: tab.panel.filter("label", [tab.label])
                }
            }
        }

        Row {
            spacing: Theme.spacing

            Text {
                anchors.verticalCenter: parent.verticalCenter
                text: "Fields"
                textFormat: Text.PlainText
                color: Theme.text
                font.pixelSize: Theme.fontSize
                font.bold: true
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }

            LComboBox {
                objectName: "presetSwitch"
                label: "Fields shown"
                model: tab.presets
                textRole: "text"
                valueRole: "value"
                currentIndex: Math.max(0, tab.presets.findIndex(p => p.value === tab.preset))
                onActivated: index => tab.preset = tab.presets[index].value
            }
        }

        Repeater {
            model: tab.fields

            InspectorField {
                required property var modelData
                width: column.width
                key: modelData.key
                label: modelData.label
                valueText: modelData.text
                linkArg: modelData.link
                linkDescription: modelData.description
                detail: modelData.detail
                onLinkActivated: tab.panel.filter(modelData.link.field, modelData.link.value)
            }
        }

        StatusTimeline {
            width: parent.width
            entries: tab.timeline
            onStatusActivated: id => tab.panel.filter("status", id)
        }
    }
}
