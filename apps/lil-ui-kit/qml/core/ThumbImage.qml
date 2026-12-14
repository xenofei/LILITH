// A thumbnail (APP-038; spec Appendix J "Thumbnails in the panels"): the PNG the core's thumbnail
// service made for `path`, through the Thumbs singleton (Lilith.Core). It decodes no workspace or
// inbox file itself (P4c-R14): it shows the cached PNG through its `file:` URL, loaded off the GUI
// thread at the size it was rendered at (`asynchronous`, `sourceSize`), the media kind's icon
// (KindIcon) when the file has no picture or none came in time (until it comes), and a neutral
// placeholder while the core makes it. It asks again whenever Thumbs says the path's thumbnail
// changed, Thumbs.forget(path) included.
//
// `path` is workspace-relative; with `tier` (96, 160, 256, 384 or 512, the tier nearest above the
// size shown) and `scalePct` (the screen's scale in percent, 100 to 400; the screen's by default),
// or with `largePx` (1024, 2048 or 4096) instead of the tier. `thumbState` says what it shows:
// "ready", "icon" or "pending".
//
// In a grid, the model asks instead: a delegate sets `thumb` to the model's `thumb` role (the map
// Thumbs.request returns, {state, url, px, mediaKind, originalWidth, originalHeight, late}), and
// the item then shows that, asks Thumbs for nothing and doesn't follow Thumbs.changed, so an
// answer for many tiles isn't handled by every tile. Left undefined (a single picture: the
// Inspector, the Loupe), it asks for itself.
//
// Role Graphic, named after the file and what it shows ("Thumbnail of crane.png"). It is not a tab
// stop of its own: the tile or the viewer holding it has the focus.
//
//   ThumbImage { path: model.path; tier: 256; width: 128; height: 128 }
//   ThumbImage { path: model.path; thumb: model.thumb; width: 128; height: 128 }
import QtQuick
import Lilith.Core
import Lilith.UiKit

Item {
    id: root

    property string path
    property int tier: 0
    property int scalePct: Math.max(100, Math.min(400, Math.round(Screen.devicePixelRatio * 100)))
    property int largePx: 0
    // The state a model holds for it, or undefined (or null, a JSON role's missing field) to ask
    // Thumbs (above).
    property var thumb

    readonly property string thumbState: _thumb.state
    property alias image: image
    property alias icon: kindIcon

    // What it shows: `thumb`, or Thumbs' answer, {state, url, px, mediaKind, originalWidth,
    // originalHeight, late}.
    readonly property var _thumb: thumb != null ? thumb : _asked
    property var _asked: ({state: "pending", url: "", px: 0, mediaKind: "other", originalWidth: 0, originalHeight: 0, late: false})
    property bool _complete: false
    // The path whose cached PNG failed to load once: forgotten and asked for again (below).
    property string _healed
    // The file's name, as shown (P4a-R8): it is workspace text.
    readonly property string _name: Core.shownText(path.substring(path.lastIndexOf("/") + 1), 200)

    implicitWidth: largePx > 0 ? largePx * 100 / scalePct : tier
    implicitHeight: implicitWidth

    Accessible.role: Accessible.Graphic
    Accessible.name: thumbState === "icon" ? _name + ", " + kindIcon.Accessible.name
                   : thumbState === "pending" ? "Thumbnail of " + _name + ", loading"
                   : "Thumbnail of " + _name

    function _refresh() {
        if (!_complete || thumb != null)
            return
        _asked = path === "" ? {state: "pending", url: "", px: 0, mediaKind: "other", originalWidth: 0, originalHeight: 0, late: false}
               : largePx > 0 ? Thumbs.requestLarge(path, largePx)
               : Thumbs.request(path, tier, scalePct)
    }

    onPathChanged: _refresh()
    onTierChanged: _refresh()
    onScalePctChanged: _refresh()
    onLargePxChanged: _refresh()
    onThumbChanged: _refresh()
    Component.onCompleted: {
        _complete = true
        _refresh()
    }

    Connections {
        target: Thumbs
        enabled: root.thumb == null
        function onChanged(changedPath) {
            if (changedPath === root.path)
                root._refresh()
        }
    }

    // While the core makes it, and while its PNG loads.
    Rectangle {
        anchors.fill: parent
        visible: root.thumbState === "pending" || (root.thumbState === "ready" && image.status !== Image.Ready
                                                   && image.status !== Image.Error)
        radius: Theme.radius
        color: Theme.surfaceRaised
    }

    Image {
        id: image
        anchors.fill: parent
        visible: root.thumbState === "ready"
        source: root.thumbState === "ready" ? root._thumb.url : ""
        asynchronous: true
        sourceSize: Qt.size(root._thumb.px, root._thumb.px)
        fillMode: Image.PreserveAspectFit
        // A ready PNG that can't be read (the cache's clean-up removed it): Thumbs forgets the
        // path once, so it is asked for again (by this item, or by the model feeding it); a
        // second failure for the same path shows the icon. A PNG that loads clears that, so a later
        // loss is asked again once more.
        onStatusChanged: {
            if (status === Image.Ready)
                root._healed = ""
            if (status === Image.Error && root.thumbState === "ready" && root._healed !== root.path) {
                root._healed = root.path
                Thumbs.forget(root.path)
            }
        }
    }

    // No picture, or its PNG can't be read (the cache's clean-up removed it).
    KindIcon {
        id: kindIcon
        anchors.centerIn: parent
        visible: root.thumbState === "icon" || image.status === Image.Error
        kind: root._thumb.mediaKind
        size: Math.max(16, Math.min(root.width, root.height) / 2)
        // The thumbnail names the kind.
        Accessible.ignored: true
    }
}
