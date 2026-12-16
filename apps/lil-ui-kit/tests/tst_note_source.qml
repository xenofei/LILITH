// LilShim.describeItem (plan 4e, Task 5): what Point and note records for a pointed part, its
// label path, its QML source line, its chain of sources, its rect in device pixels and its
// visible state. The Fixture*.qml windows beside this file hold the items; their lines are
// asserted. CMake runs this suite at QT_SCALE_FACTOR=1.5. It imports QtQuick.Layouts and
// QtQuick.Controls, as the app does: both register Qt's own types again, without names.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import QtTest
import Lilith.Shim

TestCase {
    id: tc
    name: "NoteSource"
    when: windowShown

    function openFixture(file) {
        const component = Qt.createComponent(file)
        verify(component.status === Component.Ready, file + ": " + component.errorString())
        const w = createTemporaryObject(component, tc)
        verify(w !== null, file)
        tryVerify(() => w.contentItem.children.length > 0)
        return w
    }

    // The first item below `root` (itself included) that `pred` accepts, in tree order.
    function findItem(root, pred) {
        if (pred(root))
            return root
        for (let i = 0; i < root.children.length; ++i) {
            const found = findItem(root.children[i], pred)
            if (found)
                return found
        }
        return null
    }

    function named(w, name) {
        return findItem(w.contentItem, item => item.objectName === name)
    }

    // A source's URL stays raw (P4e-R4); the test compares only the file name.
    function fileOf(url) {
        return String(url).split("/").pop()
    }

    function compareSource(source, file, line, what) {
        verify(source !== null, what + " has a source")
        compare(fileOf(source.url), file, what + ": file")
        compare(source.line, line, what + ": line")
    }

    function test_describes_a_plain_item_with_file_and_line() { // spec: QA-091, QA-093
        const w = openFixture("FixturePlain.qml")
        const panel = named(w, "panel")
        const d = LilShim.describeItem(panel)
        compareSource(d.source, "FixturePlain.qml", 9, "panel")
        compare(d.source.column, 5)
        compare(d.qmlType, "Rectangle")
        compare(d.objectName, "panel")
        compare(d.noteName, "")
        compare(d.labelPath, ["panel"])
        compare(d.props.enabled, true)
        compare(d.props.visible, true)
        verify(!("checked" in d.props), "a Rectangle has no checked")
        verify(!("text" in d.props), "a Rectangle has no text")

        // Its own text when it has one, else the visible Text items inside it, never a hidden one
        // nor a text field.
        compare(d.visibleText, "Hello")
        compare(LilShim.describeItem(named(w, "greeting")).visibleText, "Hello")

        // A text item with a selection gives its selected text.
        const field = named(w, "field")
        field.select(0, 6)
        const f = LilShim.describeItem(field)
        compare(f.qmlType, "TextInput")
        compare(f.visibleText, "Select me")
        compare(f.props.text, "Select me")
        compare(f.props.selectedText, "Select")
        field.deselect()
        verify(!("selectedText" in LilShim.describeItem(field).props), "no selection, no selectedText")

        // One window, one id, call after call; another window, another id.
        verify(d.windowId > 0)
        compare(LilShim.describeItem(named(w, "box")).windowId, d.windowId)
        compare(LilShim.describeItem(panel).windowId, d.windowId)
        const other = openFixture("FixturePlain.qml")
        verify(LilShim.describeItem(named(other, "panel")).windowId !== d.windowId)

        // Nothing to describe.
        compare(Object.keys(LilShim.describeItem(null)).length, 0)
    }

    function test_describes_loader_repeater_and_delegate_items() { // spec: QA-091, QA-093
        const w = openFixture("FixtureViews.qml")
        tryVerify(() => named(w, "row") !== null && named(w, "loadedRoot") !== null)
        compareSource(LilShim.describeItem(named(w, "inlineLoader")).source, "FixtureViews.qml", 13, "the inline Loader")
        compareSource(LilShim.describeItem(named(w, "inlineLoaded")).source, "FixtureViews.qml", 15, "its content")
        compareSource(LilShim.describeItem(named(w, "fileLoader")).source, "FixtureViews.qml", 17, "the file Loader")
        compareSource(LilShim.describeItem(named(w, "loadedRoot")).source, "FixtureLoaded.qml", 4, "its content")
        compareSource(LilShim.describeItem(named(w, "repeater")).source, "FixtureViews.qml", 18, "the Repeater")
        const repeated = []
        findItem(w.contentItem, item => { if (item.objectName === "repeated") repeated.push(item); return false })
        compare(repeated.length, 2)
        for (const r of repeated)
            compareSource(LilShim.describeItem(r).source, "FixtureViews.qml", 21, "a Repeater delegate")
        compareSource(LilShim.describeItem(named(w, "list")).source, "FixtureViews.qml", 23, "the ListView")
        const row = LilShim.describeItem(named(w, "row"))
        compareSource(row.source, "FixtureViews.qml", 28, "a ListView delegate")
        compare(row.qmlType, "Rectangle")
        compare(LilShim.describeItem(named(w, "list")).props.currentIndex, 0)
    }

    function test_a_cpp_item_takes_its_nearest_ancestors_line() { // spec: QA-091, QA-093
        const w = openFixture("FixtureViews.qml")
        // A ListView's and a Flickable's content items are made in C++ (the Flickable's has no
        // QQmlData at all): each takes the line of the view it sits in.
        const list = named(w, "list")
        const content = LilShim.describeItem(list.contentItem)
        compareSource(content.source, "FixtureViews.qml", 23, "the ListView's content item")
        compare(content.qmlType, "Item")
        compare(content.labelPath, ["column", "list", "Item"])
        compareSource(LilShim.describeItem(named(w, "flick").contentItem).source, "FixtureViews.qml", 30,
                      "the Flickable's content item")

        // The window's own content item has no ancestor with a line: no source, no chain.
        const root = LilShim.describeItem(w.contentItem)
        compare(root.source, null)
        compare(root.chain.length, 0)
        compare(root.labelPath, ["Item"])
    }

    function test_the_chain_walks_to_the_window() { // spec: QA-091, QA-093
        const views = openFixture("FixtureViews.qml")
        tryVerify(() => named(views, "row") !== null)
        // From the item out, each ancestor with a source; the C++ content item is left out.
        const row = LilShim.describeItem(named(views, "row"))
        compare(row.chain.map(e => fileOf(e.url) + ":" + e.line + " " + e.qmlType),
                ["FixtureViews.qml:28 Rectangle", "FixtureViews.qml:23 ListView", "FixtureViews.qml:10 Column"])

        // Across files: the Text in FixtureTile.qml, the tile where FixtureNames.qml uses it, and on
        // out to the window's outermost item.
        const names = openFixture("FixtureNames.qml")
        const tile = LilShim.describeItem(named(names, "tileText"))
        compare(tile.chain.map(e => fileOf(e.url) + ":" + e.line + " " + e.qmlType),
                ["FixtureTile.qml:8 Text", "FixtureNames.qml:29 FixtureTile", "FixtureNames.qml:16 Item",
                 "FixtureNames.qml:10 Rectangle"])
        for (const c of [row.chain, tile.chain]) {
            for (let i = 1; i < c.length; ++i)
                verify(c[i].url !== c[i - 1].url || c[i].line !== c[i - 1].line || c[i].column !== c[i - 1].column,
                       "no duplicate consecutive entries")
        }
        compare(tile.chain[0].column, 5)
    }

    function test_note_name_wins_over_object_name_wins_over_type() { // spec: QA-091, QA-093
        const w = openFixture("FixtureNames.qml")
        const preview = LilShim.describeItem(named(w, "previewRect"))
        compare(preview.noteName, "Preview")
        compare(preview.objectName, "previewRect")
        compare(preview.labelPath, ["Preview"])

        // An empty noteName gives way to the objectName.
        const inner = LilShim.describeItem(named(w, "inner"))
        compare(inner.noteName, "")
        compare(inner.labelPath, ["Preview", "inner"])

        // No name at all: the type. A plain Item with no name between them is dropped.
        const hello = LilShim.describeItem(findItem(w.contentItem, item => item.text === "Hello"))
        compare(hello.labelPath, ["Preview", "inner", "Text"])
        compare(hello.labelPath.join(" › "), "Preview › inner › Text")

        // A QML file type is named without its _QMLTYPE_ suffix.
        compare(LilShim.describeItem(named(w, "tileText")).labelPath, ["Preview", "FixtureTile", "tileText"])
        const tileItem = named(w, "tileText").parent
        compare(LilShim.describeItem(tileItem).qmlType, "FixtureTile")

        // The item itself keeps its step, even as a plain Item with no name.
        compare(LilShim.describeItem(tileItem.parent).labelPath, ["Preview", "Item"])
    }

    function test_a_password_field_gives_only_its_mask() { // spec: QA-091, QA-093
        const w = openFixture("FixturePlain.qml")
        const field = named(w, "password")
        field.selectAll()
        verify(field.displayText.length > 0)
        verify(field.displayText !== field.text)
        const d = LilShim.describeItem(field)
        compare(d.visibleText, field.displayText)
        compare(d.props.text, field.displayText)
        verify(!("selectedText" in d.props), "a password field gives no selectedText")
        verify(JSON.stringify(d).indexOf("s3cret-value") < 0, "the typed text is nowhere in the description")
    }

    function test_every_text_is_capped_at_500_characters() { // spec: QA-091, QA-093
        const w = openFixture("FixtureText.qml")
        const long = named(w, "long")
        compare(long.text.length, 600)
        long.selectAll()
        const d = LilShim.describeItem(long)
        compare(d.visibleText.length, 500)
        compare(d.props.text.length, 500)
        compare(d.props.selectedText.length, 500)

        // Never inside a surrogate pair: 499 characters and an emoji keep the 499.
        const emoji = named(w, "emoji")
        compare(emoji.text.length, 501)
        const e = LilShim.describeItem(emoji)
        compare(e.visibleText.length, 499)
        compare(e.props.text, "a".repeat(499))
    }

    function test_markup_gives_its_plain_text() { // spec: QA-091, QA-093
        const w = openFixture("FixtureText.qml")
        const cases = [["rich", "Open the guide"], ["auto", "Read the notes"], ["wrapper", "Styled"],
                       ["markdown", "Keep the take"]]
        for (const [name, plain] of cases) {
            const d = LilShim.describeItem(named(w, name))
            compare(d.visibleText, plain, name)
            const json = JSON.stringify(d)
            verify(json.indexOf("example.invalid") < 0 && json.indexOf("href") < 0 && json.indexOf("<") < 0,
                   name + ": no tags, no hidden link")
        }
        compare(LilShim.describeItem(named(w, "rich")).props.text, "Open the guide")
    }

    function test_an_inline_component_is_named_by_its_name() { // spec: QA-091, QA-093
        const w = openFixture("FixtureText.qml")
        const badge = LilShim.describeItem(named(w, "badgeHolder").children[0])
        compare(badge.qmlType, "Badge")
        compare(badge.labelPath, ["Column", "badgeHolder", "Badge"])
        // Properties of its own don't rename a type: an extended Badge is a Badge, an extended
        // Rectangle a Rectangle.
        compare(LilShim.describeItem(named(w, "badgeExtra")).qmlType, "Badge")
        compare(LilShim.describeItem(named(w, "rectExtra")).qmlType, "Rectangle")
    }

    function test_qt_types_keep_their_names_after_layouts_and_controls() { // spec: QA-091, QA-093
        const w = openFixture("FixtureTypes.qml")
        const cases = [["item", "Item"], ["text", "Text"], ["rect", "Rectangle"], ["input", "TextInput"],
                       ["image", "Image"], ["button", "Button"]]
        for (const [name, type] of cases)
            compare(LilShim.describeItem(named(w, name)).qmlType, type, name)
        // So a plain Item with no name still drops out of a label path, and the window's root and
        // C++ content items read Item.
        compare(LilShim.describeItem(named(w, "nested")).labelPath, ["types", "nested"])
        compare(LilShim.describeItem(w.contentItem).qmlType, "Item")
    }

    // Modules register their types as they load: a type that comes after the first describe still
    // gets its name (Task 5's review, L-5), and the map is rebuilt on every describe, so a change
    // that keeps the number of types the same can't leave it stale either (L-6).
    function test_a_type_loaded_after_the_first_describe_keeps_its_name() { // spec: QA-091, QA-093
        const w = openFixture("FixtureTypes.qml")
        compare(LilShim.describeItem(named(w, "rect")).qmlType, "Rectangle")
        const shape = Qt.createQmlObject("import QtQuick.Shapes; Shape { width: 10; height: 10 }",
                                         w.contentItem, "lateShape")
        compare(LilShim.describeItem(shape).qmlType, "Shape")
        const particles = Qt.createQmlObject("import QtQuick.Particles; ParticleSystem { }",
                                             w.contentItem, "lateParticles")
        compare(LilShim.describeItem(particles).qmlType, "ParticleSystem")
        compare(LilShim.describeItem(shape).qmlType, "Shape")
        compare(LilShim.describeItem(named(w, "rect")).qmlType, "Rectangle")
    }

    function test_rect_is_in_device_pixels() { // spec: QA-091, QA-093
        const w = openFixture("FixturePlain.qml")
        const box = named(w, "box")
        compare(box.Screen.devicePixelRatio, 1.5, "the suite runs at QT_SCALE_FACTOR=1.5")
        // Logical (11, 7) 101 x 33 in the window, times 1.5, rounded outward: x 16.5 -> 16,
        // y 10.5 -> 10, right 168, bottom 60.
        const r = LilShim.describeItem(box).rect
        compare(r.x, 16)
        compare(r.y, 10)
        compare(r.width, 152)
        compare(r.height, 50)
    }
}
