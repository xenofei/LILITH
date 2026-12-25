// The event log (ARCH-121, APP-134, QA-106): the core's events from the diagnostics store, then
// every topic the app follows, but for what repeats state at a high rate (EventLogModel, the
// shell's when it has one), oldest first. It stays on the newest until you scroll or arrow back,
// and picks it up again when you return to the last row; at the top it reads the older rows
// (`fetchOlder`). One tab stop; the arrow keys move through it. Every field comes from outside:
// plain text, cut (P4a-R8). The rows are the raw event text, codes and ids as they were sent: a
// log viewer for a report, not words for reading, so they sit folded under "Raw events", which
// says so, and the card's own lines stay plain.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "DiagnosticsText.js" as Words

LCard {
    id: root

    required property var core
    // The EventLogModel.
    required property var model

    readonly property alias view: list
    // The folded section the raw rows are in.
    readonly property alias rawEvents: rawEvents
    property bool following: true

    function followNewest() {
        if (!following)
            return
        list.currentIndex = root.model.rowCount() - 1
        list.positionViewAtEnd()
    }

    function lastRowIsShown() {
        return list.indexAt(10, list.contentY + list.height - 2) >= list.count - 2
    }

    // A page cut short by large events can leave the view unfilled, so nothing scrolls to its top:
    // the older rows are read until it is full.
    function fillView() {
        if (!list.visible || !root.model.hasOlder)
            return
        list.forceLayout()
        if (list.contentHeight < list.height)
            root.model.fetchOlder()
    }

    title: "Event log"

    // Not `count`: at the cap a row goes as one comes, and the count stays.
    Connections {
        target: root.model
        function onRowsInserted() {
            Qt.callLater(root.followNewest)
            Qt.callLater(root.fillView)
        }
        function onModelReset() {
            Qt.callLater(root.followNewest)
            Qt.callLater(root.fillView)
        }
    }

    Column {
        width: parent.width
        spacing: Theme.spacing

        LineText {
            tone: "muted"
            text: list.count === 0 ? "No events yet."
                : MoneyText.count(String(list.count)) + (list.count === 1 ? " event" : " events")
                  + ", the newest at the end"
        }
        LineText {
            tone: "muted"
            text: "Telemetry samples, job progress, a job's repeated status and preview frames aren't kept "
                  + "here: the Telemetry card and the Jobs panel show them."
        }
        LineText {
            tone: "muted"
            text: "It starts with the events from before the app started; Diagnostics keeps them 90 days. "
                  + "Scroll up for older rows. Recent errors keep their own list."
        }
        // A core too old to take every topic (`coreTakesAllTopics`; the session never asks it)
        // has no history to read either: the log stays empty, and says why.
        LineText {
            visible: root.core.connection === "ready" && !root.core.coreTakesAllTopics
            text: "This core speaks protocol " + root.core.coreProtocol + ", older than the event log "
                  + "needs: it shows no events until a newer core runs."
        }

        LSection {
            id: rawEvents
            width: parent.width
            visible: list.count > 0
            title: "Raw events, as the suite records them (for a report)"
            expanded: false

            ListView {
                id: list

                width: parent.width
                height: 240
                visible: count > 0
                clip: true
                model: root.model
                activeFocusOnTab: true
                boundsBehavior: Flickable.StopAtBounds
                highlightMoveDuration: 0
                highlightResizeDuration: 0

                Accessible.role: Accessible.List
                Accessible.name: "Event log"

                function keyMoved() {
                    root.following = currentIndex === count - 1
                }

                onVisibleChanged: {
                    if (visible) {
                        Qt.callLater(root.followNewest)
                        Qt.callLater(root.fillView)
                    }
                }
                onMovementEnded: root.following = root.lastRowIsShown()
                // Older rows from the history at the top.
                onAtYBeginningChanged: {
                    if (atYBeginning && !root.following && root.model.hasOlder)
                        root.model.fetchOlder()
                }
                Keys.onUpPressed: event => {
                    root.following = false
                    event.accepted = false
                }
                Keys.onDownPressed: event => {
                    event.accepted = false
                    Qt.callLater(list.keyMoved)
                }

                highlight: Rectangle {
                    color: Theme.surfaceRaised
                    visible: list.activeFocus
                }

                delegate: Item {
                    id: row
                    required property string topic
                    required property string kind
                    required property string text
                    required property real receivedMs

                    readonly property string shownTopic: Words.shown(root.core, topic, 60)
                    readonly property string shownText: Words.shown(root.core, text, 300)

                    width: ListView.view.width
                    height: line.implicitHeight + 4

                    Accessible.role: Accessible.ListItem
                    Accessible.name: kind + " on " + shownTopic + ": " + Words.shown(root.core, text, 120)

                    Text {
                        id: line
                        x: 4
                        y: 2
                        width: parent.width - 8
                        text: Qt.formatTime(new Date(row.receivedMs), "HH:mm:ss") + "  " + row.shownTopic + " "
                              + Words.shown(root.core, row.kind, 40) + "  " + row.shownText
                        textFormat: Text.PlainText
                        color: Theme.text
                        font.pixelSize: Theme.fontSize - 1
                        elide: Text.ElideRight
                    }
                }
            }
        }
    }

    // The keyboard focus on the list.
    Rectangle {
        visible: list.activeFocus
        parent: list
        anchors.fill: parent
        color: "transparent"
        border.color: Theme.focus
        border.width: Theme.focusWidth
        z: 2
    }
}
