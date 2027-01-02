// The Generate panel's size: the model's own sizes by shape and numbers, then the two numbers. A
// number the model doesn't take is changed to the nearest one it takes on leaving the field, or
// when the panel sends (`commit()`), and a line says so. With another model, one of the old model's own
// sizes becomes the new model's size of the nearest shape; any other size is corrected the same way.
import QtQuick
import Lilith.UiKit
import "generateCall.js" as Call

Column {
    id: root

    // The model's row of `image.profiles` (its sizes and its rules), or null before it is read: then
    // nothing is corrected.
    property var profile: null
    property int sizeWidth: 0
    property int sizeHeight: 0
    // What was corrected, "" for nothing.
    property string note

    readonly property var presets: profile ? profile.presets || [] : []
    readonly property alias box: box
    readonly property alias widthField: widthField
    readonly property alias heightField: heightField

    signal edited()

    function set(width, height) {
        const same = width === sizeWidth && height === sizeHeight
        sizeWidth = width
        sizeHeight = height
        _show()
        if (!same)
            edited()
    }

    // Takes what stands in the two fields, corrected.
    function commit() {
        const w = _taken(widthField.text, sizeWidth)
        const h = _taken(heightField.text, sizeHeight)
        const said = [[widthField, w, "width"], [heightField, h, "height"]]
                     .filter(([field, side]) => field.text.trim() !== String(side))
                     .map(([field, side, name]) => "The " + name + " was changed to " + side + ".")
        if (said.length > 0)
            note = said.join(" ") + (profile ? " Each side is a multiple of " + profile.multiple + ", from " + profile.min_side
                                               + " to " + profile.max_side + "." : "")
        set(w, h)
    }

    // The side `text` means: the nearest one the model takes, or `before` when it is no number.
    function _taken(text, before) {
        const digits = text.trim()
        const n = /^\d{1,6}$/.test(digits) ? Number(digits) : /^\d+$/.test(digits) ? 999999 : before
        return profile ? Call.nearestSide(n, profile) : n
    }

    function _show() {
        widthField.text = sizeWidth > 0 ? String(sizeWidth) : ""
        heightField.text = sizeHeight > 0 ? String(sizeHeight) : ""
        _showChoice()
    }

    function _showChoice() {
        const i = presets.findIndex(p => p[0] === sizeWidth && p[1] === sizeHeight)
        box.currentIndex = i >= 0 ? i : presets.length
    }

    // The model the size was last made to fit, or null before the first one.
    property var _fits: null

    // A first size, and one for another model (PFP-R22). The same model read again changes nothing: a
    // number may be half typed.
    onProfileChanged: {
        if (!profile)
            return
        const before = _fits
        _fits = profile
        if (before && before.id === profile.id)
            return
        const sizes = profile.presets || []
        // What stands in the fields, so a number that is half typed is none of the old model's sizes.
        const old = ((before && before.presets) || []).find(p => String(p[0]) === widthField.text
                                                                 && String(p[1]) === heightField.text)
        const size = sizeWidth <= 0 || sizeHeight <= 0 ? sizes[0]
                   : old ? Call.nearestShape(old[0], old[1], sizes) : null
        if (size) {
            note = ""
            set(size[0], size[1])
        } else if (sizeWidth > 0 && sizeHeight > 0) {
            commit()
        }
    }

    spacing: Theme.spacing / 2

    LineText {
        tone: "muted"
        text: "Size"
    }

    LComboBox {
        id: box
        width: Math.min(parent.width, 280)
        label: "Size"
        model: root.presets.map(p => Call.sizeName(p[0], p[1])).concat(["Your own size"])
        // A new list starts at its first entry.
        onModelChanged: root._showChoice()
        onActivated: index => {
            root.note = ""
            if (index < root.presets.length)
                root.set(root.presets[index][0], root.presets[index][1])
            else
                widthField.forceActiveFocus(Qt.OtherFocusReason)
        }
    }

    Row {
        spacing: Theme.spacing

        LTextField {
            id: widthField
            width: 72
            label: "Width in pixels"
            inputMethodHints: Qt.ImhDigitsOnly
            onTextEdited: root.note = ""
            onEditingFinished: root.commit()
        }
        Text {
            anchors.verticalCenter: parent.verticalCenter
            text: "×"
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            Accessible.ignored: true
        }
        LTextField {
            id: heightField
            width: 72
            label: "Height in pixels"
            inputMethodHints: Qt.ImhDigitsOnly
            onTextEdited: root.note = ""
            onEditingFinished: root.commit()
        }
    }

    LineText {
        objectName: "sizeNote"
        visible: text !== ""
        tone: "muted"
        text: root.note
        onTextChanged: if (text !== "") Accessible.announce(text)
    }
}
