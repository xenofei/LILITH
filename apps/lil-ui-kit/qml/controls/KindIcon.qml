// A media kind's icon (APP-038, spec Appendix H): one glyph for each of image, video, audio,
// model_3d, document, text, archive, font and other, drawn where a file has no thumbnail (the
// `icon@1` renderer). Role Graphic, named after the kind ("3D model"). A kind it doesn't know
// shows other's glyph. `size` is its height in pixels.
import QtQuick
import Lilith.UiKit

Item {
    id: root

    property string kind: "other"
    property real size: 2 * Theme.fontSize + Theme.spacing

    // Monochrome glyphs that the bundled Inter holds, so no fallback font draws them: a sun for an
    // image, a box with its lid for an archive. Two have an emoji form too (☀ U+2600, ▶ U+25B6), with
    // text as their default presentation; they show in their text form, from Inter.
    readonly property var _glyphs: ({
        image: "☀", video: "▶", audio: "♫", model_3d: "◆", document: "▢", text: "¶",
        archive: "⬒", font: "Aa", other: "○"
    })
    readonly property var _names: ({
        image: "Image", video: "Video", audio: "Audio", model_3d: "3D model", document: "Document",
        text: "Text", archive: "Archive", font: "Font", other: "Other file"
    })
    readonly property string _known: Object.prototype.hasOwnProperty.call(_glyphs, kind) ? kind : "other"
    readonly property string glyph: _glyphs[_known]

    implicitWidth: size
    implicitHeight: size

    Accessible.role: Accessible.Graphic
    Accessible.name: _names[_known]

    Rectangle {
        anchors.fill: parent
        radius: Theme.radius
        color: Theme.surfaceRaised
    }

    Text {
        anchors.centerIn: parent
        text: root.glyph
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.family: Theme.fontFamily
        font.pixelSize: root.size / 2
    }
}
