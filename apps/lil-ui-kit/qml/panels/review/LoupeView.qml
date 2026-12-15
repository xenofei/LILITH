// Review's Loupe view (APP-112, APP-143, APP-163; P4c-R8, P4c-R14, P4c-R27; Appendix J "Review",
// "Shortcut map"): one take large, in a ZoomView, with one line above it and the filmstrip of its
// round under it. ReviewPanel makes it only while Loupe is shown (a Loader), so a closed Loupe costs
// nothing, and reads the Speed / Quality setting each time it opens (`quality`).
//
// It has no current take of its own: it shows RoundGrid's (`grid.currentRunId`, `grid.currentTake`),
// read by the panel into `current`, and moves it with `grid.move` and `grid.choose`, which work while
// the grid is hidden; so Grid and Loupe always agree, and the panel's keys (P, X, U, Shift+P,
// Shift+X, 0 to 5, 6 to 9, B, G, E, C, N) work here as there. Left and Right move to the previous
// and next take (across a round's end; the first and last stay), Home and End to the first and last
// take of the shown round, with the keyboard on the picture, the buttons or the filmstrip.
//
// Moving to another take of the same asset keeps the view (centre and zoom, in fractions), to
// compare one spot across takes, also over moves made before a take's picture came; another asset,
// or opening Loupe again, starts at fit. The line:
// "Round 2, take 3 of 4 · picked · rated 4 of 5", then "Fit" and "100%" and the zoom ("Fit", or
// "150%"; under Speed, 100% is one pixel of the 512-tier render and never below fit, and the
// percent counts screen pixels per pixel of that render; "100%" is off where fit is full). A sealed version (`sealed`: no open round, an approved version) shows its display file
// with the line "Version 1.1.0" and no filmstrip.
//
// Note pins (APP-165): the notes on the picture shown (`notes`: `detail.notesFor` of the take,
// `{run_id, file}`, or of the sealed version, `{version, file: ""}`), read again at each
// `updated()` and whenever the picture changes, as NotePins in `zoomView`'s overlay; open and
// resolved notes alike. `notePinsShown` and `selectedNoteId` are the panel's; a click on a pin is
// `notePicked(id)`. While a note is placed (the view not `interactive`) the pins take no press.
import QtQuick
import QtQuick.Layouts
import Lilith.Core
import Lilith.UiKit

FocusScope {
    id: root

    // The panel's AssetDetail and RoundGrid.
    property var detail: null
    property var grid: null
    // The panel's reading of the current take: {run_id, round, take, count, path, file, media_kind,
    // flag, rating}, or null.
    property var current: null
    // A sealed version shown instead: {path, media_kind, version}, or null.
    property var sealed: null
    // The asset shown (without version): another one starts at fit.
    property string assetKey
    // Quality (the default) or Speed.
    property bool quality: true
    // The panel's note pins: shown or hidden (Shift+A), and the selected note's id.
    property bool notePinsShown: true
    property string selectedNoteId

    signal notePicked(string id)

    // The picture's notes (above), and what they are read for: a take's {run_id, file}, the
    // sealed version's {version, file: ""}, or null.
    readonly property var noteTarget: current ? {run_id: String(current.run_id), file: String(current.file)}
                                    : sealed ? {version: String(sealed.version), file: ""} : null
    property var notes: []

    readonly property alias zoomView: zoom
    readonly property alias filmstrip: strip
    readonly property bool sealedShown: !current && !!sealed
    // The path shown, and its name as plain text.
    readonly property string path: current ? current.path : sealed ? sealed.path : ""
    readonly property string fileName: Core.shownText(current ? current.file : path.substring(path.lastIndexOf("/") + 1), 200)
    readonly property string line: current
        ? "Round " + current.round + ", take " + current.take + " of " + current.count + " · "
          + (current.flag === "pick" ? "picked" : current.flag === "reject" ? "rejected" : "not flagged") + " · "
          + (current.rating > 0 ? "rated " + current.rating + " of 5" : "not rated")
        : sealed ? "Version " + Core.shownText(sealed.version, 40) : ""

    // The view kept from the take before, {cx, cy, z, asset}, until the next take's picture shows:
    // it is restored only when that picture's asset is the one the kept view showed.
    property var _keep: null
    property string _shownPath
    // The asset of the picture shown, read when it showed (both the path and the asset are settled
    // by then, whichever of the two changed first).
    property string _readyAsset

    objectName: "loupeView"

    // The picture takes the keyboard (ReviewPanel._takeKeyboard).
    function takeKeyboard() {
        zoom.forceActiveFocus(Qt.OtherFocusReason)
    }

    function _move(key) {
        if (!grid || !current)
            return
        switch (key) {
        case Qt.Key_Left: grid.move(-1); break
        case Qt.Key_Right: grid.move(1); break
        case Qt.Key_Home:
        case Qt.Key_End: {
            const r = grid.rounds.find(x => x.run_id === current.run_id)
            if (!r || r.count === 0)
                return
            const take = grid.takeAt(r.first + (key === Qt.Key_Home ? 0 : r.count - 1))
            grid.choose(current.run_id, take, false)
            break
        }
        }
    }

    Keys.onPressed: event => {
        if ((event.modifiers & (Qt.ShiftModifier | Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)) !== 0)
            return
        if ([Qt.Key_Left, Qt.Key_Right, Qt.Key_Home, Qt.Key_End].indexOf(event.key) < 0)
            return
        event.accepted = true
        _move(event.key)
    }

    // The picture follows the path; a take of the same asset keeps the view.
    function _follow() {
        if (path === _shownPath)
            return
        // While the picture isn't ready (a move before it came), the view kept before stays.
        if (_shownPath === "")
            _keep = null
        else if (zoom.pictureState === "ready")
            _keep = {cx: zoom.centreX, cy: zoom.centreY, z: zoom.zoom, asset: _readyAsset}
        _shownPath = path
        zoom.path = path
    }

    onPathChanged: _follow()
    Component.onCompleted: {
        _follow()
        _readNotes()
    }

    function _readNotes() {
        notes = detail && noteTarget ? Array.from(detail.notesFor(JSON.stringify(noteTarget))) : []
    }

    onNoteTargetChanged: _readNotes()

    Connections {
        target: root.detail
        function onUpdated() { root._readNotes() }
    }

    Connections {
        target: zoom
        function onPictureStateChanged() {
            if (zoom.pictureState === "ready") {
                if (root._keep && root._keep.asset === root.assetKey)
                    zoom.setView(root._keep.cx, root._keep.cy, root._keep.z)
                root._keep = null
                root._readyAsset = root.assetKey
            } else if (zoom.pictureState !== "pending") {
                root._keep = null
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.spacing / 2

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spacing

            Text {
                objectName: "loupeLine"
                Layout.fillWidth: true
                text: root.line
                textFormat: Text.PlainText
                elide: Text.ElideRight
                maximumLineCount: 1
                color: Theme.text
                font.pixelSize: Theme.fontSize
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            LButton {
                objectName: "loupeFit"
                text: "Fit"
                enabled: zoom.pictureState === "ready"
                onClicked: zoom.showFit()
            }

            LButton {
                objectName: "loupeFull"
                text: "100%"
                // Off where fit is full (a Speed render scaled up to fill): nothing to switch to.
                enabled: zoom.pictureState === "ready" && !(zoom.atFit && zoom.atFull)
                onClicked: zoom.showFull()
                // Turned off by its own press (from past fit back to fit at Speed): the picture
                // takes the keyboard.
                onActiveFocusChanged: if (!activeFocus && !enabled) root.takeKeyboard()
            }

            Text {
                objectName: "loupePercent"
                Layout.preferredWidth: Theme.fontSize * 4
                text: zoom.pictureState !== "ready" ? "" : zoom.atFit ? "Fit" : zoom.percent + "%"
                textFormat: Text.PlainText
                horizontalAlignment: Text.AlignRight
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
        }

        ZoomView {
            id: zoom
            objectName: "loupePicture"
            Layout.fillWidth: true
            Layout.fillHeight: true
            focus: true
            name: root.fileName
            mediaKind: root.current ? root.current.media_kind : root.sealed ? root.sealed.media_kind : "other"
            quality: root.quality

            NotePins {
                notes: root.notes
                selectedId: root.selectedNoteId
                shown: root.notePinsShown
                interactive: zoom.interactive
                onPicked: id => root.notePicked(id)
            }
        }

        Filmstrip {
            id: strip
            Layout.fillWidth: true
            Layout.preferredHeight: implicitHeight
            visible: !!root.current
            detail: root.detail
            grid: root.grid
            onMoved: key => root._move(key)
        }
    }
}
