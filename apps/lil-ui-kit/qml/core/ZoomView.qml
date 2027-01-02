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
//   fills        true: fit fills the view, a small original scaled up too, and no ring is drawn for the
//                keyboard (the picture window, which has nothing around it); false (the
//                default): never more than one picture pixel per screen pixel (below)
//   lingerMs     how long the picture of the path before stays on screen, where it was, while the new
//                path's first one is pending, fading to a quarter at once; 0 (the default): not at
//                all. After it the placeholder shows.
//   waiting      the picture of `path` isn't wanted any more, and the next path isn't known yet: it fades
//                the same way, and goes on with it when the path comes
//   follows      another ZoomView, or null (below)
// The view, readable and writable, clamped whoever sets it:
//   centreX, centreY   the picture point at the middle of the view, as fractions 0 to 1 of the
//                      picture's width and height, origin top left
//   zoom               1 is fit; the range is 1 to 8 × zoomAtFull
// Out (read-only):
//   pictureState  "none" (no path, not visible, or no width or height), "pending", "ready", "icon"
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
// and their own presses, whatever handler takes them (a MouseArea, a TapHandler or a DragHandler):
// a press that lands on a direct child that is visible and enabled never taps the view (it takes
// no keyboard and counts toward no double click), and the view's drag takes no grab for it, so a
// pin's own DragHandler drags the pin and the view pans nothing. A child counts by its own shape
// (contains()), so a full-size layer would take every press: put pins in the overlay directly, and
// give a decorative child `enabled: false`. The wheel and a pinch over a child still zoom the view.
//
// Fit and full size: at zoom 1 the whole picture shows, as large as fits the view. The only cap is
// the original's own pixels, when the original is known (a render smaller than the box asked is
// the original) and smaller than the view: it sits at its own size, centred, never more than one
// picture pixel per screen pixel, and then zoomAtFull is 1. Under Quality, until the 4096 render is
// known, the picture is taken as 4096 on the long side, so fit never exceeds one of those pixels
// per screen pixel either. "Full" (100%) is one pixel of the largest render the rules allow per
// screen pixel: the 4096 render, or the original when it is smaller (P4c-R14); under Speed, one
// pixel of the 512-tier render, so a 512-tier render of a larger picture is scaled up to fit and
// full is never below fit (zoomAtFull is at least 1; at fit both atFit and atFull hold when the
// render is scaled up). Under Quality a large answer names the original's size (`originalWidth`,
// `originalHeight`): from the first answer, full is that size, scaled down to fit a 4096 box when
// it is larger, and no box above the smallest of 1024, 2048 and 4096 that holds its long side is
// asked. A named size is used only when both sides are 1 to 16384, its long side is at least the
// render's less a pixel (a render is never scaled up), and its shape agrees with the render's
// within one pixel on the render's short side. Without one, the size is read from the
// loaded PNG (Image's implicit size, no sourceSize set): a render whose long side is smaller than
// the box asked is the original, nothing larger is asked for that path, and its long side is what
// full means; else 4096 is assumed. A view at full when a render shows otherwise stays at full.
//
// Sizes asked: under Quality, the smallest of 1024, 2048 and 4096 that covers the picture's long
// side on screen in device pixels, never smaller than one already asked for the path, capped at
// 4096; a larger one is asked only after the view has rested 150 ms. Before a path's first render
// shows, the first ask covers the long side the last picture this view showed would have at fit
// (its shape), or the view's own long side while it has shown none; the step-up after the rest
// corrects it when the new picture needs more. Under Speed, Thumbs.request(path, 512, scalePct)
// only. A new `path` asks at once when the path before it was empty or was set at least the rest
// (150 ms) ago; one that comes sooner asks nothing at once and asks once the path has rested (the
// placeholder shows meanwhile), so a held key asks for where it starts and where it stops, also
// before the first picture has come (Speed alike). Such a path first looks up what the thumbnail
// client already holds of the size it would ask (Thumbs.held / heldLarge, which ask nothing) and
// shows it at once when it is a ready answer; the ask still follows the rest. While a path waits,
// a change of the view's size doesn't push the wait back, and the size asked when it ends is
// worked out then, by the step-up's rule (a held render shown meanwhile counts). A change of the
// screen's scale restarts the rest; during a path's wait it leaves the wait alone, and the size
// is worked out when the wait ends.
// Changing `quality` or `path` starts again from fit. Hidden and shown again with the same path,
// the view first asks the size it showed (more when it now needs more, but no box above the one
// that holds the original when it knew the original's size) and comes back where it was (centre
// and zoom) once the picture is ready. A smaller render stays while a larger one loads, and while
// a changed file's new render loads: two images, the new one shown only when it is ready; the view
// (in fractions) doesn't move at the swap. A view with no path, not visible, or with no width or
// height, asks for nothing and holds no image.
//
// Nothing to show: pending with nothing yet, the placeholder ThumbImage shows; an icon answer, the
// client's time-out, or a PNG that fails to load a second time (the first failure of a path forgets
// it in Thumbs once, so it is asked again, as ThumbImage does), the kind's icon with "No preview for
// this kind of file" under it, and no zoom, pan or overlay. Once a picture shows, an icon or
// timed-out answer for a larger size of the same file keeps it; an icon answer once the file
// changed (the size shown no longer answers the render shown) replaces it with the icon, and the
// size shown is the one asked from then, so the changed file's fresh render of it shows when it
// comes. A timed-out answer (`late`: the client's fallback icon, provisional) never replaces a
// picture shown: the view keeps it until a real answer comes.
//
// Pointer: the wheel zooms about the pointer (one notch × 1.25), a pinch about its centre, a drag
// pans, a double click switches between fit and full about the pointer; the picture point under
// the pointer stays under it, except where the pan limits forbid: on an axis where the picture is
// larger than the view its edge never comes inside the view's edge, on one where it is smaller it
// is centred. A double click is DoubleClick's; a drag between its clicks cancels the first. The pointer
// handlers sit in one child item, `zoomPointer`, below the picture and the overlay. Keys, only
// while it has the keyboard and `interactive`: + and = zoom in, - out (about the middle, × 1.25),
// Shift with an arrow pans by a tenth of the view, Return or Enter switches between fit and full
// (once, however long it is held).
// Where fit is full (a Speed render scaled up to fill), Return, the double click and the press
// action do nothing. Any other key goes on to what holds the view. A click gives it the keyboard
// when it is a tab stop (activeFocusOnTab, the default; quick look sets it off: it has no keys) and
// `interactive` (off, a click doesn't either).
//
// `follows`: while set, this view shows the other's centreX, centreY and zoom (clamped to its own
// picture), and a gesture, key or function call on it moves the one it follows, so both move
// together (APP-141). While the one it follows isn't ready (icon, pending, hidden, no path), this
// view moves alone and takes nothing from it; when that one's picture turns ready (first, after a
// hide, after a new path), this view takes its view again. Set back to null, this view stays where
// it is and then moves alone; set again, it takes the other's view. One level only: a view that is
// followed doesn't itself follow (a `follows` whose own `follows` is set is ignored, with a
// warning). `quality`, `path` and the sizes asked stay each view's own. The zoom is relative to
// each view's own fit (zoom 1 is fit in each), so two pictures of different full sizes show
// different percents at the same zoom. A new `path` starts from fit (a view that follows takes its
// ready leader's view when its picture shows): a caller that swaps paths and wants the spot kept
// keeps the view and restores it with setView once the picture is ready.
//
// Accessibility (APP-156): one tab stop with the focus ring, role Graphic, named "<name>, 50%"
// ("<name>, fit" at fit; "<name>, loading" while pending; "<name>: no preview for this kind of
// file" for the icon), its keys and pointer in the description (the pointer only while it is no
// tab stop, nothing while it isn't interactive); as a tab stop that is interactive, its
// increase and decrease actions zoom and its press action switches fit and full. Where fit is full
// the press action isn't listed and the description leaves the switch out. A view that is no tab
// stop (activeFocusOnTab false) or isn't interactive exposes no action; its role and name stay.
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
    property bool fills: false
    property int lingerMs: 0
    property bool waiting: false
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
    // It asks and holds only while it has a path, is visible and has a size.
    readonly property bool _active: path !== "" && visible && width > 0 && height > 0
    property bool _complete: false
    property string _state: "none"
    property int _largePx: 0
    // The picture's full size in its own pixels (above); 0 until a render shows.
    property real _fullW: 0
    property real _fullH: 0
    // The render shown is the original (smaller than the box asked): nothing larger is asked.
    property bool _original: false
    // Logical pixels per full picture pixel at zoom 1; 0 while nothing is shown. Capped at one
    // picture pixel per screen pixel under Quality and for a known original; a 512-tier render
    // under Speed that isn't the original is scaled up to fit, and so is every picture with `fills`.
    readonly property real _fit: _fullW > 0 && _fullH > 0 && width > 0 && height > 0
                                 ? Math.min(width / _fullW, height / _fullH, (quality || _original) && !fills ? 1 / _dpr : Infinity) : 0
    // The shape (width / height) of the last picture this view showed, 0 before the first: a new
    // path's first ask covers the long side that shape has at fit.
    property real _lastShape: 0
    // The view kept while the view was hidden, {path, cx, cy, z, px (the size shown), fw, fh (the
    // full size when it was known, else 0)}, restored when the same path's picture is ready again;
    // null otherwise.
    property var _hiddenView: null
    // When `path` was last set to a path (Date.now(); 0 after an empty one), and whether the first
    // ask waits for the rest.
    property real _pathMs: 0
    property bool _askAfterRest: false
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
    Accessible.description: !interactive ? ""
                            : !activeFocusOnTab ? (_switchOff ? "The wheel zooms, a drag pans."
                                                   : "The wheel zooms, a drag pans, a double click switches between fit and 100%.")
                            : _switchOff ? "Plus and minus zoom in and out, Shift with an arrow pans; the wheel zooms, a drag pans."
                            : "Plus and minus zoom in and out, Shift with an arrow pans, Return switches between fit and 100%; "
                              + "the wheel zooms, a drag pans, a double click switches between fit and 100%."
    Accessible.focusable: true

    // Fit is full (a Speed render scaled up to fill): there is nothing to switch to.
    readonly property bool _switchOff: atFit && atFull

    // The actions, only while it is a tab stop and interactive: an item the keyboard can't reach,
    // or that takes no input, offers none; the press action, only while there is a switch. An
    // action is listed while its signal has a handler, and a QML handler (Connections, on...)
    // stays counted once connected, so they are connected and disconnected from script.
    readonly property bool _zoomActionsOn: activeFocusOnTab && interactive
    readonly property bool _pressActionOn: _zoomActionsOn && !_switchOff
    property bool _zoomActionsHeld: false
    property bool _pressActionHeld: false
    on_ZoomActionsOnChanged: _offerActions()
    on_PressActionOnChanged: _offerActions()

    function _offerActions() {
        if (_zoomActionsOn !== _zoomActionsHeld) {
            if (_zoomActionsOn) {
                root.Accessible.increaseAction.connect(_increase)
                root.Accessible.decreaseAction.connect(_decrease)
            } else {
                root.Accessible.increaseAction.disconnect(_increase)
                root.Accessible.decreaseAction.disconnect(_decrease)
            }
            _zoomActionsHeld = _zoomActionsOn
        }
        if (_pressActionOn !== _pressActionHeld) {
            if (_pressActionOn)
                root.Accessible.pressAction.connect(_press)
            else
                root.Accessible.pressAction.disconnect(_press)
            _pressActionHeld = _pressActionOn
        }
    }

    function _increase() {
        if (_state === "ready")
            zoomAbout(width / 2, height / 2, 1.25)
    }

    function _decrease() {
        if (_state === "ready")
            zoomAbout(width / 2, height / 2, 1 / 1.25)
    }

    function _press() {
        _toggle(width / 2, height / 2)
    }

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

    // The one it follows while that one's picture is ready: until then this view moves alone and
    // takes nothing from it.
    function _readyLead() {
        const lead = _lead()
        return lead && lead.pictureState === "ready" ? lead : null
    }

    onFollowsChanged: {
        if (follows && (follows === root || follows.follows))
            console.warn("ZoomView: a view that follows another can't be followed; it moves alone.")
        _takeLeader()
    }

    function _takeLeader() {
        const lead = _readyLead()
        if (lead)
            _setOwn(lead.centreX, lead.centreY, lead.zoom)
    }

    Connections {
        target: root.follows
        function onCentreXChanged() { root._takeLeader() }
        function onCentreYChanged() { root._takeLeader() }
        function onZoomChanged() { root._takeLeader() }
        // Its picture turned ready (first, after a hide, after a new path): its view again.
        function onPictureStateChanged() { root._takeLeader() }
    }

    // All three at once; on the one it follows, while it follows one whose picture is ready.
    function setView(cx, cy, z) {
        const lead = _readyLead()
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

    // Fit and full, about view point (x, y); nothing where fit is full.
    function _toggle(x, y) {
        if (_state !== "ready" || _switchOff)
            return
        zoomAbout(x, y, (atFull ? 1 : zoomAtFull) / zoom)
    }

    // ---- what is asked --------------------------------------------------------------------------

    // The smallest fixed large size that covers `px` device pixels, capped at 4096.
    function _cover(px) {
        return px <= 1024 ? 1024 : px <= 2048 ? 2048 : 4096
    }

    // What must be covered now, in device pixels at the screen's scale (`_needAt` at another): the
    // picture's long side on screen; while nothing shows, the long side the last picture's shape
    // has at fit, or the view's before any.
    function _need() {
        return _needAt(_dpr)
    }

    function _needAt(dpr) {
        if (_front) {
            const r = pictureRect
            return Math.max(r.width, r.height) * dpr
        }
        if (_lastShape > 0) {
            const w = Math.min(width, height * _lastShape)
            return Math.max(w, w / _lastShape) * dpr
        }
        return Math.max(width, height) * dpr
    }

    // Another screen scale (the window moved to another screen): the size needed is worked out
    // again after the rest.
    on_DprChanged: _sized()

    // No image held, nothing waiting for the rest.
    function _drop() {
        rest.stop()
        imageA.source = ""
        imageB.source = ""
        _front = null
        _fullW = 0
        _fullH = 0
        _original = false
    }

    // From nothing: no image, at fit, and (active) the first answer asked for: at once, or with
    // `afterRest` once the view has rested (a path that came sooner than the rest after the one
    // before). Shown again with the same path, the first ask is at least the size it showed, and
    // no larger than the box that holds the original when its size was known.
    function _restart(afterRest) {
        if (!_complete)
            return
        _drop()
        _askAfterRest = false
        _state = _active ? "pending" : "none"
        _setOwn(0.5, 0.5, 1)
        const kept = _hiddenView && _hiddenView.path === path ? _hiddenView : null
        let want = _cover(_need())
        if (kept && kept.fw > 0)
            want = Math.min(want, _cover(Math.max(kept.fw, kept.fh)))
        _largePx = _active && quality ? Math.max(kept ? kept.px : 0, want) : 0
        if (afterRest && _active) {
            _askAfterRest = true
            rest.restart()
            _showHeld()
        } else {
            _ask()
        }
    }

    function _ask() {
        if (!_active)
            return
        _answered(quality ? Thumbs.requestLarge(path, _largePx) : Thumbs.request(path, 512, _scalePct))
    }

    // A quick path: what the client already holds of the size it would ask, taken at once when it
    // is a ready answer; a look-up asks nothing (the ask follows the rest). (A held `ready` is never
    // late today: a key is late only while unsettled, and then it says `icon`.)
    function _showHeld() {
        const a = quality ? Thumbs.heldLarge(path, _largePx) : Thumbs.held(path, 512, _scalePct)
        if (a && String(a.state) === "ready" && !a.late)
            _answered(a)
    }

    // Thumbs' answer for the size wanted now.
    function _answered(a) {
        const state = a ? String(a.state) : "pending"
        if (state === "ready") {
            const url = String(a.url)
            const box = Number(a.px)
            if (!(_front && String(_front.source) === url) && String(_back.source) !== url) {
                _back.box = box
                _back.originalW = Number(a.originalWidth) || 0
                _back.originalH = Number(a.originalHeight) || 0
                _back.source = url
            }
            return
        }
        // The client's fallback icon is provisional: a picture shown stays, waiting for a real
        // answer; with none, it shows as an icon does.
        if (state === "icon" && a.late) {
            if (!_front && String(_back.source) === "")
                _state = "icon"
            return
        }
        if (state === "icon" && _front && _fileChanged()) {
            // The size shown is the one asked from now (a step-up's icon says nothing of it), so a
            // fresh render of it shows when it comes (after a step-up's icon, _fileChanged asked it).
            if (quality)
                _largePx = _front.box
            _drop()
            _state = "icon"
            _setOwn(0.5, 0.5, 1)
            return
        }
        if (_front || String(_back.source) !== "")
            return
        _state = state === "icon" ? "icon" : "pending"
    }

    // Whether the file shown changed, for an icon answer while a render shows: an answer for the
    // size shown is about that file itself (a ready key turns into an icon only once it is
    // forgotten); for a larger size, the size shown must still answer the render shown.
    function _fileChanged() {
        if (!quality || _largePx === _front.box)
            return true
        const a = Thumbs.requestLarge(path, _front.box)
        return !(a && String(a.state) === "ready" && String(a.url) === String(_front.source))
    }

    // The box to ask now, under Quality: while a render shows and it is the original, its own box;
    // otherwise the cover of what is needed, never larger than the box that holds the full size
    // once that is known (a named original's long side), and never below the box of a render shown.
    function _boxNow() {
        if (_front && _original)
            return _front.box
        let want = _cover(_need())
        if (_fullW > 0)
            want = Math.min(want, _cover(Math.max(_fullW, _fullH)))
        return _front ? Math.max(want, _front.box) : want
    }

    // The view rested (or the view's size changed): a larger size when the picture needs it.
    function _stepUp() {
        if (!_active || !quality)
            return
        const want = _boxNow()
        if (want > _largePx) {
            _largePx = want
            _ask()
        }
    }

    // A path waiting for its rest keeps that wait's deadline.
    function _sized() {
        if (_active && quality && !_original && !_askAfterRest)
            rest.restart()
    }

    Timer {
        id: rest
        interval: 150
        onTriggered: {
            if (root._askAfterRest) {
                root._askAfterRest = false
                // The box needed now (the view may have changed size, or a held render shown
                // meanwhile been zoomed), by the step-up's rule.
                if (root.quality)
                    root._largePx = root._boxNow()
                root._ask()
            } else {
                root._stepUp()
            }
        }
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
        const named = quality && _agrees(image.originalW, image.originalH, rw, rh)
        const old = _front
        _original = original
        if (named) {
            // The original's size, scaled down to fit a 4096 box when it is larger.
            const s = Math.min(1, 4096 / Math.max(image.originalW, image.originalH))
            _fullW = image.originalW * s
            _fullH = image.originalH * s
        } else {
            const k = quality && !original ? 4096 / long : 1
            _fullW = rw * k
            _fullH = rh * k
        }
        _lastShape = rw / rh
        _healed = ""
        _front = image
        if (old)
            old.source = ""
        const first = _state !== "ready"
        _state = "ready"
        const kept = first && _hiddenView && _hiddenView.path === path ? _hiddenView : null
        if (first)
            _hiddenView = null
        if (first && _readyLead())
            _takeLeader()
        else if (kept)
            _setOwn(kept.cx, kept.cy, kept.z)
        else
            _setOwn(centreX, centreY, wasFull ? zoomAtFull : zoom)
        _sized()
    }

    // Whether a named original (ow x oh) may be used for a render of rw x rh: both sides 1 to
    // 16384, its long side at least the render's within a pixel (a render is never scaled up), and
    // its shape the render's within one pixel on the render's short side.
    function _agrees(ow, oh, rw, rh) {
        if (!(ow >= 1 && oh >= 1 && ow <= 16384 && oh <= 16384))
            return false
        if (Math.max(ow, oh) < Math.max(rw, rh) - 1)
            return false
        return rw >= rh ? Math.abs(rw * oh / ow - rh) <= 1 : Math.abs(rh * ow / oh - rw) <= 1
    }

    // The path whose ready PNG failed to load and was forgotten once (as ThumbImage's); cleared
    // when the path changes or a picture shows, so a later loss is asked again once more.
    property string _healed

    // A ready PNG that can't be read (the cache's clean-up removed it): the first failure of a path
    // forgets it in Thumbs once, so `onChanged` asks again; a second failure is the icon.
    function _failed(image) {
        if (image !== _back)
            return
        image.source = ""
        if (_healed !== path) {
            _healed = path
            Thumbs.forget(path)
            return
        }
        if (!_front)
            _state = "icon"
    }

    // A path that comes sooner than the rest after the path before asks only when the path has
    // rested: a held key asks for where it starts and where it stops, not each path between
    // (whether or not a picture has come yet: a slow first render is when each ask costs most).
    onPathChanged: {
        _hiddenView = null
        _healed = ""
        const now = Date.now()
        const quick = _pathMs > 0 && now - _pathMs < rest.interval
        _pathMs = path === "" ? 0 : now
        if (lingerMs > 0 && _front && path !== "")
            _linger()
        _restart(quick)
    }
    onQualityChanged: {
        _hiddenView = null
        _restart()
    }
    // The picture shown stays for `lingerMs`, where it is, in an image of its own (its render is in
    // Qt's cache, so it shows at once), while the next path has nothing to show.
    function _linger() {
        const r = pictureRect
        before.source = _front.source
        before.x = r.x
        before.y = r.y
        before.width = r.width
        before.height = r.height
        if (!waiting)
            fading.restart()
        lingering.restart()
    }

    // How much of the picture that isn't the current one any more still shows.
    property real _fade: 1
    onWaitingChanged: if (waiting) fading.restart()
    NumberAnimation on _fade {
        id: fading
        running: false
        from: 1
        to: 0.25
        duration: 150
    }

    Timer {
        id: lingering
        interval: root.lingerMs
        onTriggered: before.source = ""
    }

    on_StateChanged: {
        if (_state !== "pending")
            before.source = ""
    }

    // Hidden (or no size): the view is kept, with the size shown and the full size when it is known
    // (a named original, or a render that is the original), for the same path's next show.
    on_ActiveChanged: {
        if (!_active && _state === "ready") {
            const known = quality && _front && (_original || _agrees(_front.originalW, _front.originalH,
                                                                      _front.implicitWidth, _front.implicitHeight))
            _hiddenView = {path: path, cx: centreX, cy: centreY, z: zoom, px: quality && _front ? _front.box : 0,
                           fw: known ? _fullW : 0, fh: known ? _fullH : 0}
        }
        _restart()
    }
    Component.onCompleted: {
        _complete = true
        _offerActions()
        _restart()
    }

    Connections {
        target: Thumbs
        enabled: root._active
        function onChanged(changedPath) {
            if (changedPath === root.path && !root._askAfterRest)
                root._ask()
        }
    }

    // ---- the pointer and the keys ---------------------------------------------------------------

    // Whether view point (x, y) is on a visible, enabled direct child of the overlay (a note pin):
    // its press is the child's.
    function _onOverlayChild(x, y) {
        if (!overlayItem.visible)
            return false
        const kids = overlayItem.children
        for (let i = 0; i < kids.length; ++i) {
            const c = kids[i]
            if (c.visible && c.enabled && c.contains(c.mapFromItem(root, x, y)))
                return true
        }
        return false
    }

    // The press now began on an overlay child: the view's drag stays off until it is released.
    property bool _pressOnChild: false

    // A double click switches fit and full.
    DoubleClick { id: clicks }

    // The pointer handlers, in one item filling the view, below the picture and the overlay, so an
    // overlay child has a press first. (The accessibility walk knows them by this item's name.)
    Item {
        id: pointerItem
        objectName: "zoomPointer"
        anchors.fill: parent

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

        // Notes where each press begins (it only watches: a passive grab, kept to the release).
        PointHandler {
            target: null
            enabled: root.interactive
            onActiveChanged: root._pressOnChild = active && root._onOverlayChild(point.pressPosition.x, point.pressPosition.y)
        }

        // It takes no drag from an item that has the press (a pin's MouseArea), and none at all for
        // a press begun on an overlay child (it is off until the release), so a pin's own
        // DragHandler has it. A drag cancels a first click.
        DragHandler {
            id: drag
            target: null
            grabPermissions: PointerHandler.CanTakeOverFromHandlersOfDifferentType | PointerHandler.ApprovesTakeOverByAnything
            enabled: root.interactive && root._state === "ready" && !root._pressOnChild
            onActiveChanged: {
                if (active)
                    clicks.forget()
            }
            onTranslationChanged: delta => root.panBy(delta.x, delta.y)
        }

        TapHandler {
            enabled: root.interactive
            onTapped: point => {
                const at = point.position
                if (root._onOverlayChild(at.x, at.y)) {
                    clicks.forget()
                    return
                }
                if (root.activeFocusOnTab && !root.activeFocus)
                    root.forceActiveFocus(Qt.MouseFocusReason)
                if (clicks.tapped(at))
                    root._toggle(at.x, at.y)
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
            if (!event.isAutoRepeat)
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
        visible: root._state === "pending" && !before.visible
        radius: Theme.radius
        color: Theme.surfaceRaised
    }

    // The picture before, for a moment (`lingerMs`): fading from the start, so that nobody takes it
    // for the one that is on its way.
    Image {
        id: before
        objectName: "zoomBefore"
        visible: root._state === "pending" && status === Image.Ready
        fillMode: Image.Stretch
        smooth: true
        opacity: root._fade
    }

    Image {
        id: imageA
        // The box this render was asked at, and the original's size its answer named (0: none).
        property int box: 0
        property int originalW: 0
        property int originalH: 0
        x: root.pictureRect.x
        y: root.pictureRect.y
        width: root.pictureRect.width
        height: root.pictureRect.height
        visible: root._front === imageA
        opacity: root.waiting ? root._fade : 1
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
        property int originalW: 0
        property int originalH: 0
        x: root.pictureRect.x
        y: root.pictureRect.y
        width: root.pictureRect.width
        height: root.pictureRect.height
        visible: root._front === imageB
        opacity: root.waiting ? root._fade : 1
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
        visible: root.activeFocus && !root.fills
        border.color: Theme.focus
        border.width: Theme.focusWidth
    }
}
