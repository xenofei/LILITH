// Review's picture in the picture window (Appendix J "Large pictures"): what PictureWindow shows of the
// ReviewPanel, and what its keys do there. It holds no picture and no take of its own.
//
// It shows the picture the panel's view has as its one: the current take in the Grid and the Large view,
// the signed-off version the Large view shows with no open round, the active side in Compare (of two
// versions too) and the active cell in Survey. There is none where the view has none.
//
// The arrow keys, Home and End move through what the panel's view moves through: the Grid's takes, the
// Large view's (Home and End in the round), Survey's cells; in Compare, which shows two pictures, from
// the one side to the other. The other keys go to the panel as they are; a view's key and A (a note)
// bring the panel to the front first, and that view or the note has the keyboard.
//
// It closes when what it shows goes: the take (RoundGrid's `currentGone`, which Compare's active side
// shares), Survey's active cell (also by X here), or the signed-off version, when a newer one or an open
// round takes its place.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "ReviewRules.js" as Rules

PictureSource {
    id: root

    // The ReviewPanel.
    required property var review

    panel: review
    panelId: "review"
    picture: {
        if (!review.readable)
            return null
        if (review.shownView === "compare") {
            const c = review.compare
            const side = c ? (c.activeSide === "b" ? c.infoB : c.infoA) : null
            return side && side.path !== "" ? side : null
        }
        if (!review.hasOpenRound) {
            const s = review.shownView === "loupe" ? review._sealed : null
            return s ? {path: s.path, name: Core.shownText(s.path.substring(s.path.lastIndexOf("/") + 1), 200),
                        kind: s.media_kind, line: "Version " + Core.shownText(s.version, 40)} : null
        }
        const t = review.shownView === "survey" && !(review.survey && review.survey.activeTake) ? null : review._current
        return t ? {path: t.path, name: Core.shownText(t.file, 200), kind: t.media_kind, line: Rules.takeLine(t)} : null
    }

    keepKey: review.detail.assetRef
    message: review.message.text
    bindings: review.bindings
    stateDir: review.stateDir

    // The signed-off version the panel shows, "" with an open round.
    readonly property string _version: !review.hasOpenRound && review._sealed ? review._sealed.version : ""
    property string _versionBefore
    on_VersionChanged: {
        if (_versionBefore !== "")
            close()
        _versionBefore = _version
    }

    Connections {
        target: root.review.grid
        function onCurrentGone() { root.close() }
    }

    Connections {
        target: root.review.survey
        function onActiveGone() { root.close() }
    }

    // Shows the current take, or what else the view has as its one. The bar's button pressed by mouse
    // while the keyboard was in another panel: the view has it first, so that it comes back there.
    function open() {
        if (!review.activeFocus)
            review._takeKeyboard()
        // A take chosen a moment ago (the panel reads it in the next turn).
        review._readCurrent()
        quality = review._readQuality()
        show()
    }

    // The keyboard goes back to where it was; to the view itself when it was there (Compare's active
    // side may be the other one by now).
    onLeaving: from => {
        const view = review[review.shownView]
        let inView = false
        for (let item = from; item && !inView; item = item.parent)
            inView = item === view
        if (from && from.visible && from.enabled && !inView)
            from.forceActiveFocus(Qt.OtherFocusReason)
        else if (review.visible)
            review._takeKeyboard()
    }

    onMoveAsked: key => {
        const back = key === Qt.Key_Left || key === Qt.Key_Home
        const end = key === Qt.Key_Home || key === Qt.Key_End
        switch (review.shownView) {
        case "loupe":
            review.loupe.move(key)
            break
        case "compare":
            if ((back ? review.compare.infoA : review.compare.infoB).path !== "")
                review.compare.activate(back ? "a" : "b")
            break
        case "survey":
            if (end)
                review.survey.activate(back ? 0 : review.survey.list.count - 1)
            else
                review.survey.step(back ? -1 : 1)
            break
        default:
            if (end)
                review.grid.toFlat(back ? 0 : review.grid.takeCount - 1)
            else
                review.grid.move(back ? -1 : 1)
        }
    }

    onActionAsked: name => {
        const view = name.startsWith("view.")
        if (view || name === "note.add")
            toFront()
        review._key(name)
        if (view)
            review._takeKeyboard()
    }
}
