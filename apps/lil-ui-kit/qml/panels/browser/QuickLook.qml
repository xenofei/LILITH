// Quick look (APP-143): while Space is held in the browser, the active item fills the panel; it
// closes when Space is let go (ScopeKeys' `released`, which also comes when the keyboard leaves the
// panel). BrowserPanel opens and closes it.
//
// The picture comes from the thumbnail service (P4c-R14, Appendix J "Thumbnails in the panels"):
// at Quality (the default; `loupe` is the Settings entry browser.json will keep), the smallest of
// the fixed large sizes, 1024, 2048 and 4096, that covers the panel at the screen's scale; at Speed,
// the 512 tier scaled. The asset is read through the panel's one AssetDetail (APP-147), which
// follows it only while quick look shows; until that read is in, and whenever the detail follows
// another asset (`detail.assetRef`, by asset), the list's row says what it shows.
// An Inbox item shows from its row alone (it is no asset). A failed read says so, with "Try again"
// (AssetDetail.reload()). Names are plain text, through Core.shownText.
import QtQuick
import Lilith.Core
import Lilith.UiKit

Rectangle {
    id: root

    // The panel's AssetDetail, following the item shown (null for an Inbox item).
    property var detail: null
    // The list's row of the item shown (AssetListModel.get), or null when closed.
    property var row: null
    // "quality" or "speed" (APP-038, P4c-R27).
    property string loupe: "quality"

    readonly property bool open: !!row
    // The detail follows the item shown (whatever version its ref names).
    readonly property bool detailIsMine: !!detail && !!row && String(detail.assetRef).replace(/@.*$/, "") === String(row.ref).replace(/@.*$/, "")
    readonly property var summary: detailIsMine && detail.loaded && !detail.gone && detail.summary ? detail.summary : null
    readonly property string path: summary && summary.display ? String(summary.display.path || "")
                                  : row ? row.display_path : ""
    readonly property string shownName: !row ? "" : Core.shownText(row.name !== "" ? row.name : row.asset_id, 200)
    readonly property string status: Core.shownText(summary ? String(summary.status || "") : row ? row.status : "", 60)
    readonly property string version: Core.shownText(summary ? String(summary.approved_version || "") : row ? row.approved_version : "", 40)
    // The large size asked for at Quality: the smallest that covers the panel.
    readonly property int largePx: {
        const need = Math.max(width, height) * Screen.devicePixelRatio
        return need <= 1024 ? 1024 : need <= 2048 ? 2048 : 4096
    }
    readonly property bool failed: detailIsMine && !!detail.error && !detail.loaded

    visible: open
    color: Theme.bg
    z: 50

    Accessible.role: Accessible.Pane
    Accessible.name: open ? "Quick look of " + shownName : "Quick look"

    ThumbImage {
        id: picture
        objectName: "quickLookPicture"
        anchors.fill: parent
        anchors.margins: Theme.spacing
        anchors.bottomMargin: caption.height + 2 * Theme.spacing
        path: root.open ? root.path : ""
        largePx: root.loupe === "quality" ? root.largePx : 0
        tier: root.loupe === "quality" ? 0 : 512
    }

    Column {
        id: caption
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Theme.spacing
        spacing: Theme.spacing / 2

        Text {
            objectName: "quickLookName"
            width: parent.width
            text: root.shownName + (root.row && root.row.untrusted ? " (untrusted Inbox item)"
                                    : (root.status !== "" ? " · " + root.status.replace(/_/g, " ") : "")
                                      + (root.version !== "" ? " · version " + root.version : ""))
            textFormat: Text.PlainText
            elide: Text.ElideRight
            maximumLineCount: 1
            color: Theme.text
            font.pixelSize: Theme.fontSize + 1
        }

        Row {
            spacing: Theme.spacing
            visible: root.failed

            Text {
                objectName: "quickLookError"
                anchors.verticalCenter: parent.verticalCenter
                text: root.failed ? "The asset couldn't be read: "
                                    + Core.shownText(String(root.detail.error.message || root.detail.error.code || ""), 200) : ""
                textFormat: Text.PlainText
                elide: Text.ElideRight
                width: Math.min(implicitWidth, caption.width - retry.width - Theme.spacing)
                color: Theme.danger
                font.pixelSize: Theme.fontSize
            }

            LButton {
                id: retry
                objectName: "quickLookTryAgain"
                text: "Try again"
                onClicked: root.detail.reload()
            }
        }
    }
}
