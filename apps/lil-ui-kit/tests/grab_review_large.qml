// grab_review_large: large pictures in Review (APP-112, APP-038; Appendix J "Large pictures") offscreen,
// for the reviewer, saved in <grab dir> (LIL_GRAB_DIR, else CMake's build/<preset>/grabs): the bar and the
// Grid at 256, 512 and 96 px (review-large-256.png, -512.png, -96.png) and in a panel 300 px wide
// (review-large-narrow.png), the Large view (review-large-view.png) and the picture window with a line
// that the panel says (review-picture-window.png). The pictures are the ones ReviewCase makes. Each grab
// must have its window's size and not be one flat colour.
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
        keyClick(Qt.Key_Return)
        tryVerify(() => {
            answerThumbs(t.core)
            return !!t.panel.loupe && t.panel.loupe.zoomView.pictureState === "ready"
        }, 3000)
        settle(t)
        save(t.host.contentItem, "review-large-view", 1280, 800)
    }

    function test_the_picture_window() {
        const t = review()
        keyClick(Qt.Key_End)
        openWindow(t)
        ready(t)
        keyClick(Qt.Key_P)
        t.core.respond(open(t.core, "asset.mark")[0].id, Shapes.refusal("store.io", "The round is locked."))
        wait(50)
        save(win(t).contentItem, "review-picture-window", Screen.width, Screen.height)
    }
}
