// LilShim.picker (plan 4e, Task 6): while it is active the picker takes every input of every app
// window, outlines the part under the cursor in that window and records the parts clicked or
// dragged around. Input comes from QtTest's mouse and key helpers. CMake runs this suite at
// QT_SCALE_FACTOR=1.5, so rects are checked in device pixels.
import QtQuick
import QtQuick.Controls.Basic as QQC
import QtTest
import com.kdab.dockwidgets 2.0 as KDDW
import Lilith.Shim

TestCase {
    id: tc
    name: "NotePicker"
    when: windowShown
    // TestCase is hidden by default; the parts below are picked in its window.
    visible: true
    width: 420
    height: 320

    readonly property var picker: LilShim.picker
    // The kit's Theme.accent, the outline's colour.
    readonly property color accent: "#7aa2f7"

    property int areaClicks: 0
    property int areaDoubleClicks: 0
    property int buttonClicks: 0
    property int taps: 0
    property int escReleases: 0

    Rectangle {
        id: outer
        objectName: "outer"
        x: 20; y: 20; width: 200; height: 150
        color: "#303030"
        Rectangle {
            id: middle
            objectName: "middle"
            x: 20; y: 20; width: 160; height: 110
            color: "#404040"
            Rectangle {
                id: inner
                objectName: "inner"
                x: 20; y: 20; width: 120; height: 70
                color: "#505050"
            }
        }
    }

    // At a fractional place: at a scale of 1.5 its left and top fall between device pixels.
    Rectangle {
        id: box
        objectName: "box"
        x: 251; y: 7; width: 101; height: 33
        color: "#204020"
    }

    // Sticks out past the window's right edge (the window is the test's 420 x 320).
    Rectangle {
        id: overhang
        objectName: "overhang"
        x: 380; y: 270; width: 100; height: 40
        color: "#204020"
    }

    MouseArea {
        id: hoverProbe
        objectName: "hoverProbe"
        x: 5; y: 280; width: 30; height: 30
        hoverEnabled: true
    }

    MouseArea {
        id: area
        objectName: "area"
        x: 240; y: 60; width: 60; height: 40
        hoverEnabled: true
        onClicked: tc.areaClicks += 1
        onDoubleClicked: tc.areaDoubleClicks += 1
    }

    QQC.Button {
        id: button
        objectName: "button"
        x: 310; y: 60; width: 80; height: 40
        text: "Press"
        onClicked: tc.buttonClicks += 1
    }

    Rectangle {
        id: tapTarget
        objectName: "tapTarget"
        x: 240; y: 110; width: 60; height: 40
        color: "#402020"
        TapHandler { onTapped: tc.taps += 1 }
    }

    QQC.TextField {
        id: field
        objectName: "field"
        x: 240; y: 160; width: 150; height: 40
        Keys.onReleased: (event) => { if (event.key === Qt.Key_Escape) tc.escReleases += 1 }
    }

    // A part with a transparent one over it (opacity 0, with a child of its own).
    Rectangle {
        id: under
        objectName: "under"
        x: 130; y: 180; width: 40; height: 30
        color: "#204060"
    }
    Rectangle {
        objectName: "ghost"
        x: 130; y: 180; width: 40; height: 30
        opacity: 0
        Rectangle { objectName: "ghostChild"; anchors.fill: parent }
    }

    // A list with a Basic ScrollBar, inactive: its handle is there at opacity 0.
    ListView {
        id: list
        objectName: "list"
        x: 40; y: 180; width: 80; height: 60
        clip: true
        model: 20
        delegate: Rectangle {
            objectName: "row" + index
            width: ListView.view.width
            height: 20
            color: index % 2 ? "#303030" : "#383838"
        }
        QQC.ScrollBar.vertical: QQC.ScrollBar { id: scrollBar; objectName: "scrollBar" }
    }

    // A part that goes away under the cursor, as a live list's delegate does.
    Loader {
        id: loader
        objectName: "loader"
        x: 180; y: 220; width: 40; height: 30
        sourceComponent: Rectangle { objectName: "loaded"; color: "#406040" }
    }

    // A ToolTip shown on hover, as the kit's note markers have.
    QQC.Button {
        id: tipButton
        objectName: "tipButton"
        x: 130; y: 220; width: 45; height: 30
        hoverEnabled: true
        QQC.ToolTip {
            id: tip
            visible: tipButton.hovered
            text: "Tip"
        }
    }

    // A non-modal popup: Qt Quick Controls put it in the window's full-size Overlay.
    QQC.Popup {
        id: popup
        x: 250; y: 215; width: 60; height: 40
        modal: false
        closePolicy: QQC.Popup.NoAutoClose
        Rectangle {
            objectName: "popupContent"
            anchors.fill: parent
            color: "#404020"
        }
    }

    SignalSpy { id: pickedSpy; target: LilShim.picker; signalName: "picked" }
    SignalSpy { id: finishedSpy; target: LilShim.picker; signalName: "finished" }
    SignalSpy { id: cancelledSpy; target: LilShim.picker; signalName: "cancelled" }

    // A window that is never shown, as KDDockWidgets' 1 x 1 drop indicators are.
    Component {
        id: hiddenWindowComponent
        Window {
            property alias target: hiddenTarget
            width: 100
            height: 60
            visible: false
            Rectangle {
                id: hiddenTarget
                objectName: "hiddenTarget"
                x: 10; y: 10; width: 50; height: 30
            }
        }
    }

    // A window with a KDDockWidgets main window, and a dock to float from it.
    Component {
        id: dockHostComponent
        Window {
            property alias area: dockingArea
            width: 300
            height: 200
            visible: true
            KDDW.DockingArea {
                id: dockingArea
                anchors.fill: parent
                uniqueName: "tst-note-picker-main"
            }
        }
    }

    Component {
        id: dockComponent
        KDDW.DockWidget {
            property alias target: floatingTarget
            uniqueName: "tst-note-picker-dock"
            title: "Dock"
            Rectangle {
                anchors.fill: parent
                color: "#202040"
                Rectangle {
                    id: floatingTarget
                    objectName: "floatingTarget"
                    x: 10; y: 10; width: 40; height: 20
                    color: "#204040"
                }
            }
        }
    }

    function init() {
        areaClicks = 0
        areaDoubleClicks = 0
        buttonClicks = 0
        taps = 0
        escReleases = 0
        field.text = ""
        pickedSpy.clear()
        finishedSpy.clear()
        cancelledSpy.clear()
    }

    function cleanup() {
        picker.stop()
        picker.clear()
        popup.close()
        loader.active = true
    }

    // The picker's overlay in `window`, or null.
    function overlayIn(window) {
        const kids = window.contentItem.children
        for (let i = 0; i < kids.length; ++i) {
            if (kids[i].objectName === "lilNotePickerOverlay")
                return kids[i]
        }
        return null
    }

    function isAccent(argb) {
        const c = Qt.color("#" + ("00000000" + (argb >>> 0).toString(16)).slice(-8))
        return Math.abs(c.r - accent.r) < 0.04 && Math.abs(c.g - accent.g) < 0.04
               && Math.abs(c.b - accent.b) < 0.04
    }

    // A rect as [x, y, width, height], to compare.
    function r(rect) {
        return [rect.x, rect.y, rect.width, rect.height]
    }

    function pixel(crop, x, y) {
        return crop.argb[y * crop.width + x]
    }

    function test_no_click_reaches_the_app_while_picking() { // spec: QA-091
        // No hover: a MouseArea no other test points at.
        picker.start()
        verify(picker.active)
        mouseMove(hoverProbe, 10, 10)
        wait(50)
        verify(!hoverProbe.containsMouse, "no hover reaches the MouseArea")
        compare(picker.hovered.objectName, "hoverProbe")

        // A MouseArea: no click, no double-click.
        mouseMove(area, 30, 20)
        compare(picker.hovered.objectName, "area")
        mouseDoubleClickSequence(area, 30, 20, Qt.LeftButton, Qt.ShiftModifier)
        compare(areaDoubleClicks, 0)
        compare(areaClicks, 0)
        mouseClick(area, 30, 20)
        compare(areaClicks, 0)
        verify(!picker.active, "a plain click finishes")

        // A Button.
        picker.start()
        mouseMove(button, 20, 20)
        mouseClick(button, 20, 20)
        compare(buttonClicks, 0)
        verify(!button.pressed)

        // A TapHandler.
        picker.start()
        mouseMove(tapTarget, 20, 20)
        mouseClick(tapTarget, 20, 20)
        compare(taps, 0)

        // A key with a TextField focused, and a wheel.
        field.forceActiveFocus()
        verify(field.activeFocus)
        picker.start()
        keyClick(Qt.Key_A)
        keyClick(Qt.Key_B)
        mouseWheel(field, 20, 20, 0, -120)
        compare(field.text, "")
        verify(picker.active, "keys don't finish")
        picker.stop()

        // The same input reaches the app when the picker is off.
        mouseMove(hoverProbe, 10, 10)
        tryVerify(() => hoverProbe.containsMouse, 1000, "hover reaches the MouseArea")
        mouseClick(area, 30, 20)
        compare(areaClicks, 1)
        mouseClick(button, 20, 20)
        compare(buttonClicks, 1)
        mouseClick(tapTarget, 20, 20)
        compare(taps, 1)
        field.forceActiveFocus()
        keyClick(Qt.Key_A)
        compare(field.text, "a")
    }

    function test_outward_and_inward_walk_the_parents() { // spec: QA-091
        const win = tc.Window.window
        picker.start()
        mouseMove(inner, 10, 10)
        compare(picker.hovered.objectName, "inner")
        const label = picker.hovered.labelPath.join(" › ")
        verify(label.endsWith("outer › middle › inner"), label)
        let overlay = overlayIn(win)
        verify(overlay !== null, "the overlay is in the window")
        compare(overlay.label, label)
        compare(overlay.width, inner.width)
        compare(overlay.height, inner.height)

        picker.outward()
        compare(picker.hovered.objectName, "middle")
        compare(overlay.width, middle.width, "the outline follows")
        picker.outward()
        compare(picker.hovered.objectName, "outer")
        picker.inward()
        compare(picker.hovered.objectName, "middle")
        picker.inward()
        compare(picker.hovered.objectName, "inner")
        picker.inward()
        compare(picker.hovered.objectName, "inner", "nothing further in")

        // The wheel: up moves out, down moves back in.
        mouseWheel(inner, 10, 10, 0, 120)
        compare(picker.hovered.objectName, "middle")
        mouseWheel(inner, 10, 10, 0, -120)
        compare(picker.hovered.objectName, "inner")

        // Alt+Up and Alt+Down.
        keyClick(Qt.Key_Up, Qt.AltModifier)
        compare(picker.hovered.objectName, "middle")
        keyClick(Qt.Key_Up, Qt.AltModifier)
        compare(picker.hovered.objectName, "outer")
        keyClick(Qt.Key_Down, Qt.AltModifier)
        compare(picker.hovered.objectName, "middle")
        compare(overlayIn(win).label, picker.hovered.labelPath.join(" › "))

        // A click picks the part moved out to, not the one under the cursor.
        mouseClick(inner, 10, 10)
        compare(pickedSpy.count, 1)
        compare(pickedSpy.signalArguments[0][0].objectName, "middle")
    }

    function test_shift_click_keeps_picking_plain_click_finishes() { // spec: QA-091
        const win = tc.Window.window
        picker.start()
        mouseMove(inner, 5, 5)
        mouseClick(inner, 5, 5, Qt.LeftButton, Qt.ShiftModifier)
        verify(picker.active, "Shift+click keeps picking")
        compare(pickedSpy.count, 1)
        compare(finishedSpy.count, 0)
        compare(picker.picks.length, 1)
        compare(picker.picks[0].objectName, "inner")
        compare(r(picker.picks[0].rect), r(LilShim.describeItem(inner).rect))

        // start() while active does nothing.
        picker.start()
        compare(picker.picks.length, 1)

        mouseMove(box, 5, 5)
        mouseClick(box, 5, 5)
        verify(!picker.active, "a plain click finishes")
        compare(pickedSpy.count, 2)
        compare(finishedSpy.count, 1)
        const picks = finishedSpy.signalArguments[0][0]
        compare(picks.length, 2)
        compare(picks[0].objectName, "inner")
        compare(picks[1].objectName, "box")
        compare(picker.picks.length, 2)
        compare(overlayIn(win), null, "the overlay is removed")
        compare(cancelledSpy.count, 0)

        // stop() ends without finished.
        picker.start()
        compare(picker.picks.length, 0, "a new start begins with no picks")
        mouseMove(box, 5, 5)
        mouseClick(box, 5, 5, Qt.LeftButton, Qt.ShiftModifier)
        picker.stop()
        verify(!picker.active)
        compare(finishedSpy.count, 1)
        compare(cancelledSpy.count, 0)
        compare(overlayIn(win), null, "stop removes the overlay")
    }

    function test_a_drag_makes_a_region_pick() { // spec: QA-091
        const win = tc.Window.window
        picker.start()
        // From bottom right to top left; 6 logical pixels or less is not yet a drag.
        mouseMove(tc, 120, 280)
        mousePress(tc, 120, 280)
        mouseMove(tc, 117, 277, -1, Qt.LeftButton)
        verify(!picker.rectMode, "4.2 px is not a drag")
        mouseMove(tc, 114, 280, -1, Qt.LeftButton)
        verify(!picker.rectMode, "6 px is not a drag")
        mouseMove(tc, 113, 280, -1, Qt.LeftButton)
        verify(picker.rectMode, "7 px is a drag")
        mouseMove(tc, 21, 201, -1, Qt.LeftButton)
        verify(picker.rectMode, "a drag")
        mouseRelease(tc, 21, 201)
        compare(pickedSpy.count, 1)
        const pick = pickedSpy.signalArguments[0][0]
        compare(pick.qmlType, "Region")
        // Logical (21, 201) to (120, 280), times 1.5, rounded outward.
        compare(r(pick.rect), [31, 301, 149, 119])
        compare(pick.labelPath, LilShim.describeItem(win.contentItem).labelPath)
        compare(pick.windowId, LilShim.describeItem(tc).windowId)
        verify(!picker.active, "a plain drag finishes")
        verify(!picker.rectMode)
        compare(finishedSpy.count, 1)

        // A move of 6 px or less is a click.
        picker.start()
        mouseMove(inner, 5, 5)
        mousePress(inner, 5, 5)
        mouseMove(inner, 8, 8, -1, Qt.LeftButton)
        mouseRelease(inner, 8, 8)
        compare(pickedSpy.count, 2)
        compare(pickedSpy.signalArguments[1][0].objectName, "inner")
    }

    function test_esc_cancels_and_removes_the_overlay() { // spec: QA-091
        const win = tc.Window.window
        const before = TestInput.appEventFilterCount()
        field.forceActiveFocus()
        picker.start()
        mouseMove(inner, 5, 5)
        verify(overlayIn(win) !== null)
        mouseClick(inner, 5, 5, Qt.LeftButton, Qt.ShiftModifier)
        compare(picker.picks.length, 1)
        keyClick(Qt.Key_Escape)
        compare(cancelledSpy.count, 1)
        compare(finishedSpy.count, 0)
        verify(!picker.active)
        compare(picker.picks.length, 0, "Esc clears the picks")
        compare(overlayIn(win), null)
        compare(Object.keys(picker.hovered).length, 0)
        // Esc's release doesn't reach the focused field either, and then the filter is gone.
        compare(escReleases, 0, "Esc's release stays with the picker")
        compare(TestInput.appEventFilterCount(), before)
        keyClick(Qt.Key_Escape)
        compare(escReleases, 1, "the next Esc reaches the field")
    }

    function test_a_press_from_before_picking_is_released() { // spec: QA-091
        // The app's own press, then picking starts before its release.
        // It ends canceled: the part lets go, with no click and no tap.
        mousePress(area, 30, 20)
        verify(area.pressed)
        picker.start()
        mouseRelease(area, 30, 20)
        verify(!area.pressed, "the MouseArea lets go of its own press")
        compare(areaClicks, 0, "no click")
        verify(picker.active, "it isn't a pick")
        compare(pickedSpy.count, 0)
        picker.stop()

        mousePress(tapTarget, 20, 20)
        picker.start()
        mouseRelease(tapTarget, 20, 20)
        compare(taps, 0, "no tap")
        verify(picker.active)
        compare(pickedSpy.count, 0)
        picker.stop()

        // The first click after picking works.
        mouseClick(area, 30, 20)
        compare(areaClicks, 1)
        mouseClick(tapTarget, 20, 20)
        compare(taps, 1)
    }

    function test_only_esc_waits_for_its_release() { // spec: QA-091
        // While the picker waits for Esc's release, other keys reach the app.
        field.forceActiveFocus()
        picker.start()
        keyPress(Qt.Key_Escape)
        compare(cancelledSpy.count, 1)
        verify(!picker.active)
        keyClick(Qt.Key_A)
        compare(field.text, "a", "another key reaches the field")
        keyRelease(Qt.Key_Escape)
        compare(escReleases, 0, "Esc's release stays with the picker")
    }

    function test_picks_in_a_floating_dock_window() { // spec: QA-091
        const host = createTemporaryObject(dockHostComponent, tc)
        verify(host)
        const dock = createTemporaryObject(dockComponent, tc)
        verify(dock)
        host.area.addDockWidget(dock, KDDW.KDDockWidgets.Location_OnLeft)
        tryVerify(() => dock.target.Window.window === host && dock.target.width > 0, 5000, "docked")
        dock.isFloating = true
        tryVerify(() => dock.isFloating && dock.target.Window.window && dock.target.Window.window !== host
                        && dock.target.Window.window.visible, 5000, "the dock floats in its own window")
        const floating = dock.target.Window.window
        const win = tc.Window.window
        verify(floating !== win)

        picker.start()
        mouseMove(inner, 5, 5)
        verify(overlayIn(win) !== null)
        // The hover moves to the floating window, and the overlay with it.
        mouseMove(dock.target, 10, 10)
        verify(dock.target.mapToItem(null, dock.target.width, dock.target.height).x <= floating.width)
        compare(picker.hovered.objectName, "floatingTarget")
        verify(overlayIn(floating) !== null, "the overlay is in the floating window")
        compare(overlayIn(win), null)
        compare(overlayIn(host), null)

        mouseClick(dock.target, 10, 10)
        compare(pickedSpy.count, 1)
        const pick = pickedSpy.signalArguments[0][0]
        compare(pick.objectName, "floatingTarget")
        compare(pick.windowId, LilShim.describeItem(floating.contentItem).windowId)
        verify(pick.windowId !== LilShim.describeItem(tc).windowId)
        // All of it is inside the floating window, so nothing is clipped.
        compare(r(pick.rect), r(LilShim.describeItem(dock.target).rect))
        compare(overlayIn(floating), null)
    }

    function test_crop_matches_the_outline_at_fractional_scale() { // spec: QA-091
        const win = tc.Window.window
        compare(box.Screen.devicePixelRatio, 1.5, "the suite runs at QT_SCALE_FACTOR=1.5")
        picker.start()
        mouseMove(box, 50, 16)
        // Shift keeps picking, so the outline stays on the box.
        mouseClick(box, 50, 16, Qt.LeftButton, Qt.ShiftModifier)
        const rect = picker.picks[0].rect
        // Logical (251, 7) 101 x 33, times 1.5, rounded outward.
        compare(r(rect), [376, 10, 152, 50])

        const crop = TestInput.grabCrop(win, rect)
        compare(crop.imageDpr, 1, "the grabbed picture says a ratio of 1")
        compare(crop.imageWidth, Math.round(win.width * 1.5))
        compare(crop.width, rect.width)
        compare(crop.height, rect.height)

        // The outline's pixels sit on the crop's edge, within one pixel, on every side.
        const w = crop.width
        const h = crop.height
        for (const f of [0.25, 0.5, 0.75]) {
            const x = Math.floor(w * f)
            const y = Math.floor(h * f)
            verify(isAccent(pixel(crop, 0, y)) || isAccent(pixel(crop, 1, y)), "left edge at " + y)
            verify(isAccent(pixel(crop, w - 1, y)) || isAccent(pixel(crop, w - 2, y)), "right edge at " + y)
            verify(isAccent(pixel(crop, x, 0)) || isAccent(pixel(crop, x, 1)), "top edge at " + x)
            verify(isAccent(pixel(crop, x, h - 1)) || isAccent(pixel(crop, x, h - 2)), "bottom edge at " + x)
        }
        verify(!isAccent(pixel(crop, Math.floor(w / 2), Math.floor(h / 2))), "inside is the box")

        // Two pixels further out there is no outline.
        const around = TestInput.grabCrop(win, {x: rect.x - 2, y: rect.y - 2,
                                                width: rect.width + 4, height: rect.height + 4})
        const aw = around.width
        const ah = around.height
        for (const f of [0.25, 0.5, 0.75]) {
            const x = Math.floor(aw * f)
            const y = Math.floor(ah * f)
            verify(!isAccent(pixel(around, 0, y)), "outside left at " + y)
            verify(!isAccent(pixel(around, aw - 1, y)), "outside right at " + y)
            verify(!isAccent(pixel(around, x, 0)), "outside top at " + x)
        }
    }

    function test_picks_are_clipped_to_the_window() { // spec: QA-091
        const win = tc.Window.window
        const right = Math.round(win.width * 1.5)
        const bottom = Math.round(win.height * 1.5)
        verify(overhang.x + overhang.width > win.width, "the item sticks out past the right edge")
        // describeItem's own rect reaches past the window; the pick's stops at its edge.
        const own = LilShim.describeItem(overhang).rect
        verify(own.x + own.width > right)
        picker.start()
        mouseMove(overhang, 10, 10)
        compare(r(picker.hovered.rect), [570, 405, right - 570, 60])
        mouseClick(overhang, 10, 10, Qt.LeftButton, Qt.ShiftModifier)
        const pick = picker.picks[0]
        compare(r(pick.rect), [570, 405, right - 570, 60])
        const crop = TestInput.grabCrop(win, pick.rect)
        compare(crop.width, pick.rect.width, "a crop at it is all inside the picture")
        compare(crop.height, pick.rect.height)

        // A drag that ends past the window's bottom right corner.
        mouseMove(tc, 300, 200)
        mousePress(tc, 300, 200)
        mouseMove(tc, win.width + 40, win.height + 30, -1, Qt.LeftButton)
        verify(picker.rectMode)
        mouseRelease(tc, win.width + 40, win.height + 30)
        const region = picker.picks[1]
        compare(region.qmlType, "Region")
        compare(r(region.rect), [450, 300, right - 450, bottom - 300])
    }

    function test_a_finishing_double_click_reaches_nothing() { // spec: QA-091
        const before = TestInput.appEventFilterCount()
        picker.start()
        mouseMove(area, 30, 20)
        // The first click finishes; the second click of the double-click comes after it.
        mouseDoubleClickSequence(area, 30, 20)
        verify(!picker.active)
        compare(finishedSpy.count, 1)
        compare(pickedSpy.count, 1, "the second click picks nothing")
        compare(areaClicks, 0)
        compare(areaDoubleClicks, 0, "the double-click doesn't reach the app")
        verify(!area.pressed)

        // The guard lasts the platform's double-click interval, then the filter goes and clicks
        // reach the app again.
        tryVerify(() => TestInput.appEventFilterCount() === before, Qt.styleHints.mouseDoubleClickInterval + 2000,
                  "the guard ends")
        mouseClick(area, 30, 20)
        compare(areaClicks, 1)

        // stop() ends the guard at once.
        picker.start()
        mouseMove(area, 30, 20)
        mouseClick(area, 30, 20)
        verify(TestInput.appEventFilterCount() > before, "guarding")
        picker.stop()
        compare(TestInput.appEventFilterCount(), before)
    }

    function test_an_open_popup_doesnt_hide_the_parts_below() { // spec: QA-091
        popup.open()
        tryVerify(() => popup.opened, 2000, "the popup is open")
        picker.start()
        // Outside the popup: the part below the (full-window) Overlay.
        mouseMove(inner, 5, 5)
        compare(picker.hovered.objectName, "inner")
        // Inside it: the popup's own part.
        mouseMove(popup.contentItem, 10, 10)
        compare(picker.hovered.objectName, "popupContent")
        mouseMove(inner, 5, 5)
        mouseClick(inner, 5, 5)
        compare(pickedSpy.count, 1)
        compare(pickedSpy.signalArguments[0][0].objectName, "inner")
        verify(popup.opened, "the popup stays open")
    }

    function test_a_hover_tooltip_closes_when_picking_starts() { // spec: QA-091
        mouseMove(tipButton, 10, 10)
        tryVerify(() => tip.visible, 2000, "the ToolTip shows on hover")
        picker.start()
        tryVerify(() => !tip.visible, 2000, "the ToolTip closes when picking starts")
        // With it closed, parts elsewhere are hovered, and it stays closed.
        mouseMove(inner, 5, 5)
        compare(picker.hovered.objectName, "inner")
        mouseMove(tipButton, 10, 10)
        verify(picker.hovered.labelPath.indexOf("tipButton") >= 0, "a part of the button")
        wait(50)
        verify(!tip.visible, "no hover reaches the button while picking")
    }

    function test_parts_at_opacity_0_are_not_picked() { // spec: QA-091
        picker.start()
        // An inactive ScrollBar's handle (opacity 0) isn't the part; the ScrollBar is.
        const handle = scrollBar.contentItem
        compare(handle.opacity, 0, "the ScrollBar is inactive")
        verify(handle.width > 0 && handle.height > 0)
        mouseMove(handle, handle.width / 2, handle.height / 2)
        compare(picker.hovered.objectName, "scrollBar")

        // A transparent part and its child over a visible one: the visible one.
        mouseMove(under, 20, 15)
        compare(picker.hovered.objectName, "under")
        mouseClick(under, 20, 15, Qt.LeftButton, Qt.ShiftModifier)
        compare(picker.picks[0].objectName, "under")
    }

    function test_a_part_that_goes_away_leaves_no_outline() { // spec: QA-091
        const win = tc.Window.window
        picker.start()
        mouseMove(loader, 10, 10)
        compare(picker.hovered.objectName, "loaded")
        verify(overlayIn(win) !== null)
        loader.active = false
        tryVerify(() => Object.keys(picker.hovered).length === 0, 2000, "hovered is cleared")
        compare(overlayIn(win), null, "the outline goes")

        // A click without a move hovers at the press first: the Loader is what is there now.
        mouseClick(loader, 10, 10)
        compare(pickedSpy.count, 1)
        compare(pickedSpy.signalArguments[0][0].objectName, "loader")
        compare(finishedSpy.signalArguments[0][0].length, 1)
    }

    function test_hidden_windows_are_never_picked() { // spec: QA-091
        const hidden = createTemporaryObject(hiddenWindowComponent, tc)
        verify(hidden && !hidden.visible)
        picker.start()
        mouseMove(inner, 5, 5)
        compare(picker.hovered.objectName, "inner")
        // QtTest delivers to a hidden window too; the picker leaves it alone.
        mouseMove(hidden.target, 5, 5)
        compare(picker.hovered.objectName, "inner", "the hover stays where it was")
        compare(overlayIn(hidden), null)
        mousePress(hidden.target, 5, 5)
        mouseRelease(hidden.target, 5, 5, Qt.LeftButton, Qt.ShiftModifier)
        compare(pickedSpy.count, 0, "nothing picked in it")
        verify(picker.active)
    }

    function test_no_event_filter_when_inactive() { // spec: QA-091
        const before = TestInput.appEventFilterCount()
        verify(!picker.active)
        picker.start()
        compare(TestInput.appEventFilterCount(), before + 1, "one filter while picking")
        picker.start()
        compare(TestInput.appEventFilterCount(), before + 1, "a second start adds none")
        picker.stop()
        compare(TestInput.appEventFilterCount(), before, "stop removes it")

        picker.start()
        keyClick(Qt.Key_Escape)
        compare(TestInput.appEventFilterCount(), before, "Esc removes it")

        picker.start()
        mouseMove(inner, 5, 5)
        mouseClick(inner, 5, 5)
        verify(!picker.active)
        // After the double-click interval (the guard of the next test).
        tryVerify(() => TestInput.appEventFilterCount() === before, 5000, "finishing removes it")
    }
}
