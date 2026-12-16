#include "NoteGrab.h"

#include "NoteSource.h"

#include <QDir>
#include <QGuiApplication>
#include <QImage>
#include <QPainter>
#include <QQuickItem>
#include <QQuickWindow>
#include <QRect>

namespace {

// PNG at zlib level 1 (Qt maps quality q to level (100 - q) * 9 / 91, so 80 gives 1): the
// pictures are screens, mostly flat colour, and a capture has 1 s (QA-093). PNG loses nothing:
// every pixel is kept as it is.
constexpr int kPngQuality = 80;

QRect rectOf(const QVariant &value)
{
    const QVariantMap m = value.toMap();
    return QRect(m.value(QStringLiteral("x")).toInt(), m.value(QStringLiteral("y")).toInt(),
                 m.value(QStringLiteral("width")).toInt(), m.value(QStringLiteral("height")).toInt());
}

QVariantMap mapOf(const QRect &r)
{
    return {{QStringLiteral("x"), r.x()},
            {QStringLiteral("y"), r.y()},
            {QStringLiteral("width"), r.width()},
            {QStringLiteral("height"), r.height()}};
}

QRect deviceRect(const QRectF &scene, qreal dpr)
{
    const QVariantMap m = notesource::deviceRect(scene, dpr);
    return rectOf(m);
}

// The scene rect of `item` as far as its clipping ancestors show it.
QRectF shownRect(const QQuickItem *item)
{
    QRectF shown = item->mapRectToScene(item->boundingRect());
    for (const QQuickItem *at = item->parentItem(); at; at = at->parentItem()) {
        if (at->clip())
            shown = shown.intersected(at->mapRectToScene(at->boundingRect()));
    }
    return shown;
}

void collectPictures(const QQuickItem *item, qreal dpr, const QRect &bounds, QVariantList *out)
{
    for (const QQuickItem *child : item->childItems()) {
        if (!child->isVisible() || child->opacity() <= 0)
            continue;
        // Image and AnimatedImage; their status 1 is Image.Ready.
        if (child->inherits("QQuickImage") && child->property("status").toInt() == 1) {
            const QRect r = deviceRect(shownRect(child), dpr).intersected(bounds);
            if (!r.isEmpty())
                out->append(mapOf(r));
        }
        collectPictures(child, dpr, bounds, out);
    }
}

} // namespace

namespace notegrab {

QVariantMap grabWindow(int windowId, const QString &folder, int n, const QVariantList &crops)
{
    auto error = [](const QString &why) { return QVariantMap{{QStringLiteral("error"), why}}; };
    QQuickWindow *window = notesource::windowById(windowId);
    if (!window)
        return error(QStringLiteral("The window is gone."));
    const QImage picture = window->grabWindow();
    if (picture.isNull())
        return error(QStringLiteral("The window's picture couldn't be taken."));
    const QDir dir(folder);
    const QString file = QStringLiteral("window-%1.png").arg(n);
    if (!picture.save(dir.filePath(file), "PNG", kPngQuality))
        return error(QStringLiteral("The window's picture couldn't be written."));

    QVariantList written;
    for (const QVariant &crop : crops) {
        const QVariantMap c = crop.toMap();
        const int k = c.value(QStringLiteral("n")).toInt();
        const QRect r = rectOf(c.value(QStringLiteral("rect"))).intersected(picture.rect());
        if (k <= 0 || r.isEmpty())
            continue;
        const QString name = QStringLiteral("pick-%1.png").arg(k);
        if (picture.copy(r).save(dir.filePath(name), "PNG", kPngQuality))
            written.append(QVariantMap{{QStringLiteral("n"), k}, {QStringLiteral("file"), name}});
    }

    QVariantList pictures;
    if (QQuickItem *content = window->contentItem())
        collectPictures(content, window->devicePixelRatio(), picture.rect(), &pictures);

    return {{QStringLiteral("file"), file},
            {QStringLiteral("crops"), written},
            {QStringLiteral("pictureRects"), pictures}};
}

bool maskPicture(const QString &folder, const QString &src, const QString &dst, const QVariantList &rects)
{
    const QDir dir(folder);
    QImage image(dir.filePath(src));
    if (image.isNull())
        return false;
    {
        QPainter painter(&image);
        for (const QVariant &rect : rects)
            painter.fillRect(rectOf(rect), Qt::black);
    }
    return image.save(dir.filePath(dst), "PNG", kPngQuality);
}

} // namespace notegrab
