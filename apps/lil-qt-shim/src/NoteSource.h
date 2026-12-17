#pragma once
// NoteSource (plan 4e, Task 5; QA-091, QA-093): what Point and note records for a pointed part.
// LilShim.describeItem calls it. It is the one file of the shim that reads QtQml private headers
// (QQmlData and the QML type registry, Qt6::QmlPrivate; spike 14).
//
//   describeItem(item)  {labelPath: [string], qmlType, objectName, noteName,
//                        source: {url, line, column} | null, chain: [{url, line, column, qmlType}],
//                        rect: {x, y, width, height}, windowId, visibleText,
//                        props: {enabled, visible, checked?, currentIndex?, text?, selectedText?}};
//                       an empty map for no item.
//     source     the line and column the QML engine recorded for the item, with the file of its
//                compilation unit (never the context's URL, which names a type's own file at the
//                root of an instance); an item with none (made in C++) takes its nearest
//                ancestor's; null when no ancestor has one. URLs stay raw (P4e-R4: Rust maps
//                them).
//     chain      the item and each ancestor that has a source, from the item out to the window's
//                content item, with no two equal consecutive entries.
//     labelPath  steps from the window's content item down to the item, each the part's
//                noteName, else its objectName, else its QML type (no version, no _QMLTYPE_
//                suffix). A step with no name whose type is a plain Item is dropped, except the
//                item's own; shown joined with " › ".
//     rect       device pixels, relative to the window: the scene rectangle times the window's
//                device pixel ratio, rounded outward.
//     windowId   a number per QQuickWindow, the same for the window's lifetime (windowId below).
//     visibleText  the item's own text when it has a text property, else the text of the
//                visible Text items inside it, one per line.
//     visibleText, props.text and props.selectedText are each cut to 500 characters.
//     These strings are raw: the shim doesn't redact them. Task 8 applies ARCH-121's
//     %USERPROFILE% substitution in Rust when it writes the note.
//   windowId(window)    1, 2, 3… in the order windows are first described, kept on the window
//                       itself; 0 for no window.
//   windowById(id)      the open QQuickWindow windowId numbered `id`; null when it is gone
//                       (NoteGrab grabs it).
//   deviceRect(scene, dpr)  a scene rectangle in device pixels as `rect` gives it: times `dpr`,
//                       rounded outward (Task 6's Region picks use it too).

#include <QRectF>
#include <QVariantMap>

class QQuickItem;
class QQuickWindow;

namespace notesource {

QVariantMap describeItem(QQuickItem *item);
int windowId(QQuickWindow *window);
QQuickWindow *windowById(int id);
QVariantMap deviceRect(const QRectF &scene, qreal dpr);

} // namespace notesource
