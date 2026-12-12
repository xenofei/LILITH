// One zoomable picture (APP-038, APP-141, APP-143; P4c-R14, P4c-R27; Appendix J "Thumbnails in the
// panels"): the PNG the core's thumbnail service makes of `path`, through the Thumbs singleton. It
// decodes no workspace or inbox file itself. Review's Loupe and its quick look, the browser's quick
// look, and Compare and Survey (two and nine of them) show their pictures in it; note pins sit in its
// overlay.
//
// In:
//   path         workspace-relative; "" shows nothing
//   name         plain text, for the accessible name
//   mediaKind    the kind's icon while nothing is known
//   quality      true (Quality): the fixed large sizes 1024, 2048 and 4096; false (Speed): the 512
//                tier at the screen's scale, scaled, whatever the zoom
//   interactive  false: no wheel, pinch, drag, double click or key changes the view (a note being
//                drawn in the overlay)
//   follows      another ZoomView, or null (below)
// The view, readable and writable, clamped whoever sets it:
//   centreX, centreY   the picture point at the middle of the view, as fractions 0 to 1 of the
//                      picture's width and height, origin top left
//   zoom               1 is fit; the range is 1 to 8 × zoomAtFull
// Out (read-only):
//   pictureState  "none" (no path, or not visible), "pending", "ready", "icon"
//   largePx       the large size asked for now: 1024, 2048 or 4096; 0 under Speed
//   pictureRect   the picture's rectangle in the view's coordinates
//   zoomAtFull    the zoom at which one picture pixel is one screen pixel
//   atFit, atFull, percent (whole number: screen pixels per picture pixel × 100)
// Functions: showFit(), showFull(), zoomAbout(x, y, factor) (view coordinates), panBy(dx, dy) (view
// pixels), toPicture(x, y) (a view point as fractions of the picture), fromPicture(fx, fy) (a
// picture point in the view's coordinates), setView(cx, cy, zoom) (all three at once).
// `default property alias overlay`: children land in an item that always has pictureRect's place
// and size, above the picture, so a child at `x: 0.25 * parent.width` stays on the same picture
// point at any zoom and pan. It is hidden unless pictureState is "ready". Its children get hover
// and clicks before the view's own drag.
//
// Fit and full size: at zoom 1 the whole picture shows, as large as fits the view but never more
// than one picture pixel per screen pixel (a small picture sits at its own size, centred, and then
// zoomAtFull is 1). "Full" (100%) is one pixel of the largest render the rules allow per screen
// pixel: the 4096 render, or the original when it is smaller (P4c-R14); under Speed, one pixel of
// the 512-tier render. The answer doesn't carry the picture's size, so it is read from the loaded
// PNG (Image's implicit size, no sourceSize set): a render whose long side is smaller than the box
// asked is the original, nothing larger is asked for that path, and its long side is what full
// means; until the 4096 render is known, full is taken as 4096 on the long side; a view at full
// when a render shows otherwise stays at full.
//
// Sizes asked: under Quality, the smallest of 1024, 2048 and 4096 that covers the picture's long
// side on screen in device pixels (the view's long side while nothing is shown), never smaller than
// one already asked, capped at 4096; a larger one is asked only after the view has rested 150 ms.
// Under Speed, Thumbs.request(path, 512, scalePct) only. Changing `quality` or `path`, or the view
// turning visible, starts again from fit. A smaller render stays while a larger one loads, and while
// a changed file's new render loads: two images, the new one shown only when it is ready; the view
// (in fractions) doesn't move at the swap. A view with no path, or not visible, asks for nothing
// and holds no image.
//
// Nothing to show: pending with nothing yet, the placeholder ThumbImage shows; an icon answer, the
// client's time-out, or a PNG that fails to load, the kind's icon with "No preview for this kind of
// file" under it, and no zoom, pan or overlay.
//
// Pointer: the wheel zooms about the pointer (one notch × 1.25), a pinch about its centre, a drag
// pans, a double click switches between fit and full about the pointer; the picture point under
// the pointer stays under it, except where the pan limits forbid: on an axis where the picture is
// larger than the view its edge never comes inside the view's edge, on one where it is smaller it
// is centred. Keys, only while it has the keyboard and `interactive`: + and = zoom in, - out (about
// the middle, × 1.25), Shift with an arrow pans by a tenth of the view, Return or Enter switches
// between fit and full. Any other key goes on to what holds the view. A click gives it the keyboard
// when it is a tab stop (activeFocusOnTab, the default; quick look sets it off: it has no keys).
//
// `follows`: while set, this view shows the other's centreX, centreY and zoom (clamped to its own
// picture), and a gesture, key or function call on it moves the one it follows, so both move
// together (APP-141). Set back to null, this view stays where it is and then moves alone; set
// again, it takes the other's view. One level only: a view that is followed doesn't itself follow
// (a `follows` whose own `follows` is set is ignored, with a warning). `quality`, `path` and the
// sizes asked stay each view's own.
//
// Accessibility (APP-156): one tab stop with the focus ring, role Graphic, named "<name>, 50%"
// ("<name>, fit" at fit; "<name>: no preview for this kind of file" for the icon), its keys in the
// description; its increase and decrease actions zoom, its press action switches fit and full.
import QtQuick
import Lilith.Core
import Lilith.UiKit

Item {
    id: root

    property string path
    property string name
    property string mediaKind: "other"
    property bool quality: true
    property bool interactive: true
    property ZoomView follows: null

    property real centreX: 0.5
    property real centreY: 0.5
    property real zoom: 1

    readonly property string pictureState: _state
    readonly property int largePx: _largePx
    readonly property rect pictureRect: {
        const s = _fit * zoom
        const w = _fullW * s
        const h = _fullH * s
        return s > 0 ? Qt.rect(width / 2 - centreX * w, height / 2 - centreY * h, w, h)
                     : Qt.rect(0, 0, width, height)
    }
    readonly property real zoomAtFull: _fit > 0 ? Math.max(1, 1 / (_dpr * _fit)) : 1
    readonly property bool atFit: Math.abs(zoom - 1) < 1e-6
    readonly property bool atFull: _state === "ready" && Math.abs(zoom - zoomAtFull) < 1e-6 * zoomAtFull
    readonly property int percent: _state === "ready" ? Math.round(_fit * zoom * _dpr * 100) : 0

    default property alias overlay: overlayItem.data

    // ---- inside ---------------------------------------------------------------------------------

    readonly property real _dpr: Screen.devicePixelRatio > 0 ? Screen.devicePixelRatio : 1
    readonly property int _scalePct: Math.max(100, Math.min(400, Math.round(Screen.devicePixelRatio * 100)))
    // It asks and holds only while it has a path and is visible.
    readonly property bool _active: path !== "" && visible
    property bool _complete: false
    property string _state: "none"
    property int _largePx: 0
    // The picture's full size in its own pixels (above); 0 until a render shows.
    property real _fullW: 0
    property real _fullH: 0
    // The render shown is the original (smaller than the box asked): nothing larger is asked.
    property bool _original: false
    // Logical pixels per full picture pixel at zoom 1; 0 while nothing is shown.
    readonly property real _fit: _fullW > 0 && _fullH > 0 && width > 0 && height > 0
                                 ? Math.min(width / _fullW, height / _fullH, 1 / _dpr) : 0
    // The image shown (imageA or imageB), or null; the other is the one loading.
    property Image _front: null
    readonly property Image _back: _front === imageA ? imageB : imageA
    // While the view's three properties are set together, their own clamps wait.
    property bool _setting: false

    implicitWidth: 400
    implicitHeight: 300
    clip: true
    activeFocusOnTab: true

    Accessible.role: Accessible.Graphic
    Accessible.name: _state === "icon" ? name + ": no preview for this kind of file"
                   : _state === "pending" ? name + ", loading"
                   : _state === "ready" ? name + ", " + (atFit ? "fit" : percent + "%")
                   : name
    Accessible.description: "Plus and minus zoom in and out, Shift with an arrow pans, Return switches between fit and 100%; "
                            + "the wheel zooms, a drag pans, a double click switches between fit and 100%."
    Accessible.focusable: true
    Accessible.onIncreaseAction: if (root._state === "ready") root.zoomAbout(root.width / 2, root.height / 2, 1.25)
    Accessible.onDecreaseAction: if (root._state === "ready") root.zoomAbout(root.width / 2, root.height / 2, 1 / 1.25)
    Accessible.onPressAction: root._toggle(root.width / 2, root.height / 2)

    // ---- the view -------------------------------------------------------------------------------

    // {cx, cy, z} clamped to this view's picture: nothing to move unless a picture shows.
    function _clamped(cx, cy, z) {
        if (_state !== "ready" || _fit <= 0)
            return {cx: 0.5, cy: 0.5, z: 1}
        z = Number(z)
        z = isNaN(z) ? 1 : Math.max(1, Math.min(8 * zoomAtFull, z))
        const s = _fit * z
        const axis = (c, full, room) => {
            const size = full * s
            if (size <= room + 1e-6)
                return 0.5
            const half = room / (2 * size)
            c = Number(c)
            return isNaN(c) ? 0.5 : Math.max(half, Math.min(1 - half, c))
        }
        return {cx: axis(cx, _fullW, width), cy: axis(cy, _fullH, height), z: z}
    }

    // Sets this view's own three properties, clamped.
    function _setOwn(cx, cy, z) {
        const v = _clamped(cx, cy, z)
        _setting = true
        zoom = v.z
        centreX = v.cx
        centreY = v.cy
        _setting = false
    }

    function _clampNow() {
        if (!_setting)
            _setOwn(centreX, centreY, zoom)
    }

    onZoomChanged: {
        _clampNow()
        if (_front)
            _sized()
    }
    onCentreXChanged: _clampNow()
    onCentreYChanged: _clampNow()
    onWidthChanged: {
        _clampNow()
        _sized()
    }
    onHeightChanged: {
        _clampNow()
        _sized()
    }

    // The one it follows, when that may be followed (one level only); read when used, so it is
    // never a step behind `follows`.
    function _lead() {
        return follows && follows !== root && !follows.follows ? follows : null
    }

    onFollowsChanged: {
        if (follows && (follows === root || follows.follows))
            console.warn("ZoomView: a view that follows another can't be followed; it moves alone.")
        _takeLeader()
    }

    function _takeLeader() {
        const lead = _lead()
        if (lead)
            _setOwn(lead.centreX, lead.centreY, lead.zoom)
    }

    Connections {
        target: root.follows
        function onCentreXChanged() { root._takeLeader() }
        function onCentreYChanged() { root._takeLeader() }
        function onZoomChanged() { root._takeLeader() }
    }

    // All three at once; on the one it follows, while it follows one.
    function setView(cx, cy, z) {
        const lead = _lead()
        if (lead)
            lead.setView(cx, cy, z)
        else
            _setOwn(cx, cy, z)
    }

    function showFit() {
        setView(0.5, 0.5, 1)
    }

    function showFull() {
        setView(centreX, centreY, zoomAtFull)
    }

    // Zooms by `factor` keeping the picture point at view point (x, y) where it is (as far as the
    // pan limits let it).
    function zoomAbout(x, y, factor) {
        if (_state !== "ready" || _fit <= 0)
            return
        const r = pictureRect
        const fx = (x - r.x) / r.width
        const fy = (y - r.y) / r.height
        const z = Math.max(1, Math.min(8 * zoomAtFull, zoom * factor))
        const w = _fullW * _fit * z
        const h = _fullH * _fit * z
        setView(fx + (width / 2 - x) / w, fy + (height / 2 - y) / h, z)
    }

    // Moves the picture by (dx, dy) view pixels.
    function panBy(dx, dy) {
        if (_state !== "ready" || _fit <= 0)
            return
        const r = pictureRect
        setView(centreX - dx / r.width, centreY - dy / r.height, zoom)
    }

    function toPicture(x, y) {
        const r = pictureRect
        return Qt.point(r.width > 0 ? (x - r.x) / r.width : 0, r.height > 0 ? (y - r.y) / r.height : 0)
    }

    function fromPicture(fx, fy) {
        const r = pictureRect
        return Qt.point(r.x + fx * r.width, r.y + fy * r.height)
    }

    // Fit and full, about view point (x, y).
    function _toggle(x, y) {
        if (_state !== "ready")
            return
        zoomAbout(x, y, (atFull ? 1 : zoomAtFull) / zoom)
    }

    // ---- what is asked --------------------------------------------------------------------------

    // The smallest fixed large size that covers `px` device pixels, capped at 4096.
    function _cover(px) {
        return px <= 1024 ? 1024 : px <= 2048 ? 2048 : 4096
    }

    // What must be covered now: the picture's long side on screen, or the view's while nothing
    // shows.
    function _need() {
        const r = pictureRect
        return (_front ? Math.max(r.width, r.height) : Math.max(width, height)) * _dpr
    }

    // From nothing: no image, at fit, and (active) the first answer asked for.
    function _restart() {
        if (!_complete)
            return
        rest.stop()
        imageA.source = ""
        imageB.source = ""
        _front = null
        _fullW = 0
        _fullH = 0
        _original = false
        _state = _active ? "pending" : "none"
        _setOwn(0.5, 0.5, 1)
        _largePx = _active && quality ? _cover(_need()) : 0
        _ask()
    }

    function _ask() {
        if (!_active)
            return
        _answered(quality ? Thumbs.requestLarge(path, _largePx) : Thumbs.request(path, 512, _scalePct))
    }

    // Thumbs' answer for the size wanted now.
    function _answered(a) {
        const state = a ? String(a.state) : "pending"
        if (state === "ready") {
            const url = String(a.url)
            const box = Number(a.px)
            if (!(_front && String(_front.source) === url) && String(_back.source) !== url) {
                _back.box = box
                _back.source = url
            }
            return
        }
        if (_front || String(_back.source) !== "")
            return
        _state = state === "icon" ? "icon" : "pending"
    }

    // The view rested (or the view's size changed): a larger size when the picture needs it.
    function _stepUp() {
        if (!_active || !quality || _original)
            return
        const want = _cover(_need())
        if (want > _largePx) {
            _largePx = want
            _ask()
        }
    }

    function _sized() {
        if (_active && quality && !_original)
            rest.restart()
    }

    Timer {
        id: rest
        interval: 150
        onTriggered: root._stepUp()
    }

    // The image that has loaded is shown; the other goes.
    function _swapIn(image) {
        if (image !== _back || image.status !== Image.Ready)
            return
        const rw = image.implicitWidth
        const rh = image.implicitHeight
        if (!(rw > 0 && rh > 0)) {
            _failed(image)
            return
        }
        const wasFull = atFull
        const long = Math.max(rw, rh)
        const original = long < image.box
        const k = quality && !original ? 4096 / long : 1
        const old = _front
        _original = original
        _fullW = rw * k
        _fullH = rh * k
        _front = image
        if (old)
            old.source = ""
        const first = _state !== "ready"
        _state = "ready"
        if (first && _lead())
            _takeLeader()
        else
            _setOwn(centreX, centreY, wasFull ? zoomAtFull : zoom)
        _sized()
    }

    function _failed(image) {
        if (image !== _back)
            return
        image.source = ""
        if (!_front)
            _state = "icon"
    }

    onPathChanged: _restart()
    onQualityChanged: _restart()
    on_ActiveChanged: _restart()
    Component.onCompleted: {
        _complete = true
        _restart()
    }

    Connections {
        target: Thumbs
        enabled: root._active
        function onChanged(changedPath) {
            if (changedPath === root.path)
                root._ask()
        }
    }

    // ---- the pointer and the keys ---------------------------------------------------------------

    WheelHandler {
        target: null
        enabled: root.interactive && root._state === "ready"
        onWheel: event => root.zoomAbout(event.x, event.y, Math.pow(1.25, event.angleDelta.y / 120))
    }

    PinchHandler {
        id: pinch
        target: null
        enabled: root.interactive && root._state === "ready"
        onScaleChanged: delta => root.zoomAbout(pinch.centroid.position.x, pinch.centroid.position.y, delta)
    }

    // It takes no drag from an item that has the press (a note pin's MouseArea in the overlay).
    DragHandler {
        target: null
        grabPermissions: PointerHandler.CanTakeOverFromHandlersOfDifferentType | PointerHandler.ApprovesTakeOverByAnything
        enabled: root.interactive && root._state === "ready"
        onTranslationChanged: delta => root.panBy(delta.x, delta.y)
    }

    // A second tap within the double-click interval, near the first, switches fit and full. Timed
    // by the clock rather than TapHandler's tapCount, which reads the events' own timestamps (a test's
    // events are spaced past the interval).
    property real _lastTapMs: 0
    property point _lastTapAt: Qt.point(0, 0)

    TapHandler {
        enabled: root.interactive
        onTapped: point => {
            if (root.activeFocusOnTab && !root.activeFocus)
                root.forceActiveFocus(Qt.MouseFocusReason)
            const now = Date.now()
            const at = point.position
            const near = Math.abs(at.x - root._lastTapAt.x) <= Qt.styleHints.startDragDistance
                         && Math.abs(at.y - root._lastTapAt.y) <= Qt.styleHints.startDragDistance
            if (now - root._lastTapMs <= Qt.styleHints.mouseDoubleClickInterval && near) {
                root._lastTapMs = 0
                root._toggle(at.x, at.y)
            } else {
                root._lastTapMs = now
                root._lastTapAt = at
            }
        }
    }

    Keys.onPressed: event => {
        if (!interactive || _state !== "ready")
            return
        if (event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))
            return
        const shift = (event.modifiers & Qt.ShiftModifier) !== 0
        const tenthX = width / 10
        const tenthY = height / 10
        switch (event.key) {
        case Qt.Key_Plus:
        case Qt.Key_Equal:
            zoomAbout(width / 2, height / 2, 1.25)
            break
        case Qt.Key_Minus:
            zoomAbout(width / 2, height / 2, 1 / 1.25)
            break
        case Qt.Key_Return:
        case Qt.Key_Enter:
            _toggle(width / 2, height / 2)
            break
        case Qt.Key_Left:
            if (!shift)
                return
            panBy(tenthX, 0)
            break
        case Qt.Key_Right:
            if (!shift)
                return
            panBy(-tenthX, 0)
            break
        case Qt.Key_Up:
            if (!shift)
                return
            panBy(0, tenthY)
            break
        case Qt.Key_Down:
            if (!shift)
                return
            panBy(0, -tenthY)
            break
        default:
            return
        }
        event.accepted = true
    }

    // ---- what is shown --------------------------------------------------------------------------

    // While the core makes it, and while its first PNG loads (as ThumbImage).
    Rectangle {
        anchors.fill: parent
        visible: root._state === "pending"
        radius: Theme.radius
        color: Theme.surfaceRaised
    }

    Image {
        id: imageA
        // The box this render was asked at.
        property int box: 0
        x: root.pictureRect.x
        y: root.pictureRect.y
        width: root.pictureRect.width
        height: root.pictureRect.height
        visible: root._front === imageA
        asynchronous: true
        fillMode: Image.Stretch
        smooth: true
        onStatusChanged: {
            if (status === Image.Ready)
                root._swapIn(imageA)
            else if (status === Image.Error)
                root._failed(imageA)
        }
    }

    Image {
        id: imageB
        property int box: 0
        x: root.pictureRect.x
        y: root.pictureRect.y
        width: root.pictureRect.width
        height: root.pictureRect.height
        visible: root._front === imageB
        asynchronous: true
        fillMode: Image.Stretch
        smooth: true
        onStatusChanged: {
            if (status === Image.Ready)
                root._swapIn(imageB)
            else if (status === Image.Error)
                root._failed(imageB)
        }
    }

    // No picture.
    Column {
        objectName: "zoomNoPreview"
        anchors.centerIn: parent
        width: Math.min(parent.width - 2 * Theme.spacing, 360)
        visible: root._state === "icon"
        spacing: Theme.spacing

        KindIcon {
            anchors.horizontalCenter: parent.horizontalCenter
            kind: root.mediaKind
            size: Math.max(16, Math.min(64, root.height / 3))
            Accessible.ignored: true
        }

        Text {
            objectName: "zoomNoPreviewText"
            width: parent.width
            text: "No preview for this kind of file"
            textFormat: Text.PlainText
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
            color: Theme.textMuted
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontSize
            Accessible.ignored: true
        }
    }

    // The overlay, in the picture's place.
    Item {
        id: overlayItem
        objectName: "zoomOverlay"
        x: root.pictureRect.x
        y: root.pictureRect.y
        width: root.pictureRect.width
        height: root.pictureRect.height
        visible: root._state === "ready"
    }

    Rectangle {
        objectName: "zoomFocusRing"
        anchors.fill: parent
        color: "transparent"
        visible: root.activeFocus
        border.color: Theme.focus
        border.width: Theme.focusWidth
    }
}
