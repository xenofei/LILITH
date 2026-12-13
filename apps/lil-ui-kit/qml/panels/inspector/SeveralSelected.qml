// The Inspector with several selected in the grid (APP-145): how many, the scope chip ("Applies to N
// selected"), and the values they share, from the panel's `shared` (Selection.rows and the panel's
// own confirmed edits; no asset is read). A value not the same on all reads "‹mixed›" and is no link;
// a shared project, type, status, rating or label is a filter link as in the Info tab.
//
// Marks: the stars, the label dots and the tags edit every selected asset (the panel's `edit`). The
// stars show no star while the ratings are mixed, and say "‹mixed›"; a star chosen goes to all, the
// first Right or Up sets 1, Left or Down does nothing, and only the clear control (the stars' 0)
// sends 0. The label dots choose no dot while the labels are mixed, and say "‹mixed›". While an
// edit of more than 8 assets is out, "Changing N assets…" shows where its failure line will.
// The tags every selected asset has are chips (Delete removes the tag from all); "‹mixed›" follows
// when some have others. The tag field adds a tag to all: Return adds and keeps the field, Escape
// clears the text first and leaves the field (for the stars) second. Text typed and not added goes
// when the set of selected refs changes: it was typed for the ones before.
//
// The keyboard (APP-156): a control that takes it comes into view, and Page Up, Page Down, Home and
// End scroll the view when the focused control doesn't use them (InspectorScroll).
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "InspectorScroll.js" as Scroll
import "../../core/StatusWords.js" as StatusWords

FocusScope {
    id: view

    required property var panel

    readonly property var shared: panel.shared
    readonly property int count: shared ? shared.count : 0
    readonly property bool ratingMixed: !!shared && shared.rating.mixed
    readonly property int rating: shared && !shared.rating.mixed ? Number(shared.rating.value) || 0 : 0
    readonly property bool labelMixed: !!shared && shared.label.mixed
    readonly property string labelValue: shared && !shared.label.mixed ? String(shared.label.value || "") : ""
    readonly property var commonTags: shared ? shared.tags.common : []

    // The shared fields as [{key, label, text, link, description}].
    readonly property var fields: {
        if (!shared)
            return []
        const out = []
        const mixed = "‹mixed›"
        const add = (key, label, f, words, link, description) => {
            const has = !f.mixed && f.value !== "" && f.value !== 0
            out.push({key: key, label: label, text: f.mixed ? mixed : words,
                      link: has && link ? link : null, description: description || ""})
        }
        add("project", "Project", shared.project, shared.project.value !== "" ? panel.shownText(shared.project.value, 100) : "None",
            {field: "project", value: String(shared.project.value)}, "Shows this project in the Asset browser")
        add("type", "Type", shared.type, shared.type.value !== "" ? panel.idWords(shared.type.value) : "None",
            {field: "type", value: String(shared.type.value)}, "Shows the assets of this type in the Asset browser")
        add("status", "Status", shared.status, shared.status.value !== "" ? StatusWords.word(shared.status.value, panel.shownText) : "None",
            {field: "status", value: String(shared.status.value)}, "Shows the assets with this status in the Asset browser")
        add("approved_version", "Version", shared.approved_version,
            shared.approved_version.value !== "" ? panel.shownText(shared.approved_version.value, 40) : "None sealed yet", null)
        const r = Number(shared.rating.value) || 0
        add("rating", "Rating", shared.rating, r > 0 ? r + " of 5" : "No rating",
            {field: "rating_min", value: r}, "Shows the assets rated " + r + " or more in the Asset browser")
        const l = String(shared.label.value || "")
        add("label", "Label", shared.label, l !== "" ? labelName(l) : "None",
            {field: "label", value: [l]}, "Shows the assets with this label in the Asset browser")
        return out
    }

    objectName: "severalSelected"
    focus: true

    function labelName(name) {
        return ["red", "yellow", "green", "blue", "purple"].indexOf(name) >= 0
               ? name.charAt(0).toUpperCase() + name.slice(1) : panel.shownText(name, 40)
    }

    // After a tag chip's removal, the keyboard goes to the chip in its place once the shared tags
    // are worked out again (the panel's refocusChips).
    property int _refocusAt: -1
    property string _refocusTag

    onCommonTagsChanged: {
        if (_refocusAt < 0 || commonTags.some(t => String(t).toLowerCase() === _refocusTag.toLowerCase()))
            return
        const at = _refocusAt
        _refocusAt = -1
        Qt.callLater(() => view.panel.refocusChips(view, chipRepeater, tagField, at))
    }

    // An arrow key on the stars while the ratings are mixed: Right or Up sets 1 on all, Left or Down
    // does nothing. Otherwise the stars' own keys.
    function arrowOnMixed(event, up) {
        if (!ratingMixed) {
            event.accepted = false
            return
        }
        event.accepted = true
        if (up)
            panel.edit("rating", {rating: 1})
    }

    function addTag(field) {
        const t = field.text.trim()
        if (t === "")
            return
        if (panel.edit("tags", {add_tags: [t]}))
            field.text = ""
    }

    Connections {
        target: view.panel
        function onSelectionGenerationChanged() {
            tagField.text = ""
        }
    }

    Keys.onPressed: event => Scroll.key(scroll, event)

    Connections {
        target: view.Window.window
        function onActiveFocusItemChanged() {
            Scroll.reveal(scroll, column, view.Window.window.activeFocusItem)
        }
    }

    Flickable {
        id: scroll
        objectName: "severalScroll"
        anchors.fill: parent
        anchors.margins: Theme.spacing
        contentWidth: width
        contentHeight: column.implicitHeight
        clip: true
        boundsBehavior: Flickable.StopAtBounds

        Column {
            id: column
            width: parent.width
            spacing: Theme.spacing / 2

            Text {
                objectName: "severalCount"
                width: column.width
                text: view.count + " selected"
                textFormat: Text.PlainText
                color: Theme.text
                font.pixelSize: Theme.fontSize + 3
                font.bold: true
                elide: Text.ElideRight
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }

            ScopeChip {
                text: view.panel.chipText
            }

            // While a long batch is out, where its failure line will show.
            Text {
                objectName: "editProgress"
                visible: text !== ""
                width: column.width
                text: view.panel.editProgress
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            Text {
                objectName: "editError"
                visible: text !== ""
                width: column.width
                text: view.panel.editError
                textFormat: Text.PlainText
                color: Theme.warning
                font.pixelSize: Theme.fontSize
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            Text {
                width: column.width
                text: "Tags on all"
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize - 2
                Accessible.ignored: true
            }

            Flow {
                width: column.width
                spacing: Theme.spacing / 2

                Repeater {
                    id: chipRepeater
                    model: view.commonTags

                    // A filter link always; its remove control (× and Delete) only while writes are on.
                    LChip {
                        required property string modelData
                        required property int index
                        readonly property string tag: modelData
                        objectName: "tagChip"
                        width: Math.min(implicitWidth, column.width)
                        text: view.panel.shownText(modelData, 80)
                        removable: view.panel.canWrite
                        Accessible.name: "Tag " + text
                        Accessible.description: view.panel.canWrite
                                                ? "Return shows the assets with this tag in the Asset browser; Delete removes it from all selected"
                                                : view.panel.tagChipDescription()
                        onClicked: view.panel.filter("tags", [modelData])
                        onRemoveRequested: {
                            if (view.panel.edit("tags", {remove_tags: [modelData]})) {
                                view._refocusAt = index
                                view._refocusTag = modelData
                            }
                        }
                    }
                }

                Text {
                    objectName: "tagsMixed"
                    visible: !!view.shared && view.shared.tags.mixed
                    height: Theme.fontSize + Theme.spacing
                    verticalAlignment: Text.AlignVCenter
                    text: "‹mixed›"
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize
                    Accessible.role: Accessible.StaticText
                    Accessible.name: "Other tags: mixed"
                }

                LTextField {
                    id: tagField
                    objectName: "tagField"
                    width: Math.min(180, column.width)
                    label: "Add a tag to all selected"
                    placeholderText: "Add a tag"
                    requiresCore: true
                    enabled: view.panel.canWrite
                    Accessible.description: view.panel.canWrite ? "Return adds the tag" : view.panel.writeBlock
                    Keys.onReturnPressed: event => {
                        view.addTag(tagField)
                        event.accepted = true
                    }
                    Keys.onEnterPressed: event => {
                        view.addTag(tagField)
                        event.accepted = true
                    }
                    Keys.onEscapePressed: event => {
                        if (tagField.text !== "")
                            tagField.text = ""
                        else
                            stars.forceActiveFocus(Qt.TabFocusReason)
                        event.accepted = true
                    }
                }
            }

            Row {
                spacing: Theme.spacing

                LStars {
                    id: stars
                    objectName: "ratingStars"
                    // -1 while mixed: no star shows, and any rating chosen (0 included) is sent.
                    value: view.ratingMixed ? -1 : view.rating
                    requiresCore: true
                    enabled: view.panel.canWrite
                    Accessible.name: view.ratingMixed ? "Rating, ‹mixed›" : "Rating, " + view.rating + " of 5"
                    Accessible.description: view.panel.canWrite ? "Applies to all selected" : view.panel.writeBlock
                    Keys.onRightPressed: event => view.arrowOnMixed(event, true)
                    Keys.onUpPressed: event => view.arrowOnMixed(event, true)
                    Keys.onLeftPressed: event => view.arrowOnMixed(event, false)
                    Keys.onDownPressed: event => view.arrowOnMixed(event, false)
                    onRated: value => view.panel.edit("rating", {rating: value})
                }

                LLabelDots {
                    // True while the selected assets' labels differ.
                    readonly property bool mixed: view.labelMixed
                    objectName: "labelDots"
                    // "mixed" (no label's name) while mixed: no dot shows as chosen.
                    value: view.labelMixed ? "mixed" : view.labelValue
                    requiresCore: true
                    enabled: view.panel.canWrite
                    Accessible.name: mixed ? "Label, ‹mixed›" : "Label"
                    Accessible.description: view.panel.canWrite ? "Applies to all selected" : view.panel.writeBlock
                    onLabelled: value => view.panel.edit("label", {label: value === "" ? null : value})
                }
            }

            Repeater {
                model: view.fields

                InspectorField {
                    required property var modelData
                    objectName: "shared_" + modelData.key
                    width: column.width
                    key: modelData.key
                    label: modelData.label
                    valueText: modelData.text
                    linkArg: modelData.link
                    linkDescription: modelData.description
                    onLinkActivated: view.panel.filter(modelData.link.field, modelData.link.value)
                }
            }

            Text {
                width: column.width
                text: "As the Asset browser listed them."
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize - 2
                wrapMode: Text.Wrap
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
        }
    }
}
