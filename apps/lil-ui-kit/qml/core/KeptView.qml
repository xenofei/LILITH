// Gives a ZoomView its path and keeps its view across pictures that belong together: with `key` the
// same (an asset, say), the next picture shows at the centre and zoom of the one before, to compare one
// spot across them; with another `key`, or none, it starts at fit. Review's Large view and the
// full-screen picture have one.
//
// The view kept lasts over moves made before a picture came: while none is ready, the one kept before
// stays. It is set again only when the next picture shows, and only if that picture's key is the one
// of the picture it was kept from.
import QtQuick
import Lilith.UiKit

Item {
    id: root

    required property ZoomView view
    property string path
    property string key

    // The view kept, {cx, cy, z, key}, until the next picture shows; null otherwise.
    property var _keep: null
    property string _shownPath
    // The key of the picture shown, read when it showed (both the path and the key are settled by
    // then, whichever of the two changed first).
    property string _readyKey

    visible: false

    function _follow() {
        if (path === _shownPath)
            return
        if (_shownPath === "")
            _keep = null
        else if (view.pictureState === "ready")
            _keep = {cx: view.centreX, cy: view.centreY, z: view.zoom, key: _readyKey}
        _shownPath = path
        view.path = path
    }

    onPathChanged: _follow()
    Component.onCompleted: _follow()

    Connections {
        target: root.view
        function onPictureStateChanged() {
            if (root.view.pictureState === "ready") {
                if (root._keep && root.key !== "" && root._keep.key === root.key)
                    root.view.setView(root._keep.cx, root._keep.cy, root._keep.z)
                root._keep = null
                root._readyKey = root.key
            } else if (root.view.pictureState !== "pending") {
                root._keep = null
            }
        }
    }
}
