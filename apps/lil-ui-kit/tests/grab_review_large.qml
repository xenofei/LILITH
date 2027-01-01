// grab_review_large: large pictures in Review (APP-112, APP-038; Appendix J "Large pictures") offscreen,
// for the reviewer, saved in <grab dir> (LIL_GRAB_DIR, else CMake's build/<preset>/grabs): the bar and the
// Grid at 256, 512 and 96 px (review-large-256.png, -512.png, -96.png) and in a panel 300 px wide
// (review-large-narrow.png), the Large view (review-large-view.png) and the picture window with a line
// that the panel says, laid over Review at 1600 x 1000 where it opens (review-picture-window.png;
// offscreen has no title bar, so a strip with the title stands in for it), and the same once its picture is gone
// (review-picture-window-gone.png). The pictures are the ones
// ReviewCase makes. Each grab must have its window's size and not be one flat colour.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

ReviewCase {
    id: tc
    name: "GrabReviewLarge"

    function save(item, name, w, h) {
        waitForRendering(item, 1000)
        const img = grabImage(item)
        compare([img.width, img.height], [w, h])
        const colours = {}
        for (let y = 0; y < img.height; y += 7)
            for (let x = 0; x < img.width; x += 7)
                colours[String(img.pixel(x, y))] = true
        verify(Object.keys(colours).length > 20, "not one flat colour")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/" + name + ".png")
        verify(TestFiles.list(dir).indexOf(name + ".png") >= 0)
    }

    function test_the_grid_data() {
        return [{tag: "256", px: 256}, {tag: "512", px: 512}, {tag: "96", px: 96},
                {tag: "narrow", px: 256, size: {width: 300, height: 700}}]
    }

    function test_the_grid(row) {
        const t = review("", row.size, twoRounds("img_dock", {1: "pick", 2: "reject"}))
        t.panel.tilePx = row.px
        settle(t)
        mouseMove(t.host.contentItem, t.host.width - 2, t.host.height - 2)
        settle(t)
        save(t.host.contentItem, "review-large-" + row.tag, t.host.width, t.host.height)
    }

    function test_the_large_view() {
        const t = review()
        mouseMove(t.host.contentItem, 900, 600)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_E)
        tryVerify(() => {
            answerThumbs(t.core)
            return !!t.panel.loupe && t.panel.loupe.zoomView.pictureState === "ready"
        }, 3000)
        settle(t)
        save(t.host.contentItem, "review-large-view", 1280, 800)
    }

    // Review behind, the picture window over it.
    Component {
        id: bothComponent
        Window {
            id: both
            required property string behind
            required property string front
            required property string caption
            required property rect at
            readonly property bool ready: a.status === Image.Ready && b.status === Image.Ready
            visible: true
            width: 1600
            height: 1000

            Image { id: a; source: both.behind }
            Rectangle {
                x: both.at.x - 1
                y: both.at.y - 31
                width: both.at.width + 2
                height: both.at.height + 32
                color: Theme.surfaceRaised
                Text { x: 10; y: 8; text: both.caption; color: Theme.text; font.pixelSize: 12 }
            }
            Image { id: b; x: both.at.x; y: both.at.y; source: both.front }
        }
    }

    function picked(item, name) {
        const file = TestFiles.newDir("grab") + "/" + name + ".png"
        grabImage(item).save(file)
        return String(TestFiles.fileUrl(file))
    }

    function test_the_picture_window() {
        const t = review("", {width: 1600, height: 1000})
        keyClick(Qt.Key_End)
        openWindow(t)
        ready(t)
        keyClick(Qt.Key_P)
        t.core.respond(open(t.core, "asset.mark")[0].id, Shapes.refusal("store.io", "The round is locked."))
        wait(50)
        saveBoth(t, "review-picture-window")
    }

    // X pressed in Narrow down: the picture is gone, and the others are larger behind the window.
    function test_the_picture_is_gone() {
        const t = review("", {width: 1600, height: 1000})
        show(t, "survey")
        openWindow(t)
        ready(t)
        keyClick(Qt.Key_X)
        t.core.respond(open(t.core, "asset.mark")[0].id, Shapes.markResult(0, null))
        t.panel.detail.reload()
        answerRead(t, twoRounds("img_dock", {1: "reject"}))
        says(t, gone, nextHint)
        settle(t)
        saveBoth(t, "review-picture-window-gone")
    }

    function saveBoth(t, name) {
        const w = win(t)
        const both = createTemporaryObject(bothComponent, tc, {
            behind: picked(t.host.contentItem, "review"), front: picked(w.contentItem, "picture"), caption: w.title,
            at: Qt.rect((1600 - w.width) / 2, (1000 - w.height) / 2, w.width, w.height)})
        tryVerify(() => both.ready, 3000)
        save(both.contentItem, name, 1600, 1000)
    }
}
