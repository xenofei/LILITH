#include "ClipboardBridge.h"

#include "lilshim/ExportSink.h"
#include "lilshim/LogBridge.h"

#include <QBuffer>
#include <QClipboard>
#include <QCoreApplication>
#include <QDrag>
#include <QElapsedTimer>
#include <QGuiApplication>
#include <QImageReader>
#include <QMimeData>
#include <QPixmap>
#include <QThreadPool>
#include <QUrl>

namespace {

const QString kRefFormat = QStringLiteral("application/x-lilith-ref");
const QString kPngFormat = QStringLiteral("application/x-qt-windows-mime;value=\"PNG\"");
const QString kUriList = QStringLiteral("text/uri-list");
constexpr qsizetype kMaxClipboardBytes = 1024 * 1024;
constexpr int kDragImagePx = 128;
// What every drag allows, and offers first (APP-069: Explorer may never move the file).
constexpr Qt::DropActions kDragActions = Qt::CopyAction;
constexpr Qt::DropAction kDragDefault = Qt::CopyAction;

// A local path from a `file:` URL or a path; "" for anything else.
QString localFile(const QVariant &v)
{
    const QString s = v.toString();
    if (s.isEmpty())
        return {};
    const QUrl url(s);
    if (url.isLocalFile())
        return url.toLocalFile();
    return url.scheme().size() > 1 ? QString() : s;
}

// A PNG file decoded with the format forced (Qt's allocation limit left on); null when it doesn't.
QImage decodePng(const QString &path)
{
    if (path.isEmpty())
        return {};
    QImageReader reader(path, "png");
    reader.setDecideFormatFromContent(false);
    return reader.read();
}

bool readsAsPng(const QByteArray &bytes)
{
    QByteArray copy = bytes;
    QBuffer buffer(&copy);
    if (!buffer.open(QIODevice::ReadOnly))
        return false;
    QImageReader reader(&buffer, "png");
    reader.setDecideFormatFromContent(false);
    return reader.canRead();
}

// The MIME data: the file URL is declared but made only when asked (retrieveData), through the
// export sink, on the thread that asks (OLE's call on the GUI thread).
class ExportMime : public QMimeData
{
public:
    explicit ExportMime(const QString &token) : m_token(token) {}

    QStringList formats() const override
    {
        QStringList f = QMimeData::formats();
        if (offersUrl() && !f.contains(kUriList))
            f.append(kUriList);
        return f;
    }

    bool hasFormat(const QString &mimeType) const override
    {
        return (mimeType == kUriList && offersUrl()) || QMimeData::hasFormat(mimeType);
    }

protected:
    QVariant retrieveData(const QString &mimeType, QMetaType type) const override
    {
        if (mimeType != kUriList || !offersUrl())
            return QMimeData::retrieveData(mimeType, type);
        QElapsedTimer timer;
        timer.start();
        const QString path = lilshim::exportSink()(m_token);
        lilshim::logEvent(QStringLiteral("clip_ask"), {{QStringLiteral("ms"), double(timer.nsecsElapsed()) / 1e6}});
        if (path.isEmpty())
            return {};
        const QUrl url = QUrl::fromLocalFile(path);
        if (type.id() == QMetaType::QVariantList || type.id() == QMetaType::QUrl)
            return QVariantList{QVariant(url)};
        return QByteArray(url.toEncoded() + "\r\n");
    }

private:
    bool offersUrl() const { return !m_token.isEmpty() && lilshim::exportSink() != nullptr; }

    QString m_token;
};

// The MIME data of a payload, or null when its PNG bytes don't read as a PNG (refused whole).
QMimeData *build(const QVariantMap &payload, const QImage &bitmap)
{
    const QByteArray png = payload.value(QStringLiteral("png")).toByteArray();
    const bool hasPng = payload.contains(QStringLiteral("png"));
    if (hasPng && !readsAsPng(png))
        return nullptr;
    const QVariantMap offers = payload.value(QStringLiteral("offers")).toMap();
    const QString token = offers.value(QStringLiteral("url")).toBool()
                              ? payload.value(QStringLiteral("token")).toString() : QString();
    auto *mime = new ExportMime(token);
    mime->setData(kRefFormat, payload.value(QStringLiteral("refJson")).toByteArray());
    if (hasPng)
        mime->setData(kPngFormat, png);
    if (!bitmap.isNull())
        mime->setImageData(bitmap);
    return mime;
}

} // namespace

ClipboardBridge::ClipboardBridge(QObject *parent) : QObject(parent)
{
}

ClipboardBridge::~ClipboardBridge() = default;

void ClipboardBridge::setRunDrags(bool on)
{
    if (m_runDrags == on)
        return;
    m_runDrags = on;
    emit runDragsChanged();
}

void ClipboardBridge::setTestButtonDown(bool down)
{
    if (m_testButtonDown == down)
        return;
    m_testButtonDown = down;
    emit testButtonDownChanged();
}

void ClipboardBridge::copy(const QVariantMap &payload)
{
    start(false, payload);
}

void ClipboardBridge::drag(const QVariantMap &payload)
{
    m_lastActions = 0;
    m_lastDefault = 0;
    start(true, payload);
}

void ClipboardBridge::start(bool isDrag, const QVariantMap &payload)
{
    const quint64 serial = ++m_serial;
    emit serialChanged();
    m_isDrag = isDrag;
    m_payload = payload;
    const QString bitmapFile = localFile(payload.value(QStringLiteral("bitmapFile")));
    const QString dragImageFile = isDrag ? localFile(payload.value(QStringLiteral("dragImageFile"))) : QString();
    // The decode answers this bridge, and only while it lives: the guard is read on the GUI
    // thread only (after a quit, or with the engine that made it gone, it is null).
    const QPointer<ClipboardBridge> self(this);
    QThreadPool::globalInstance()->start([self, serial, bitmapFile, dragImageFile] {
        const QImage bitmap = decodePng(bitmapFile);
        QImage dragImage = decodePng(dragImageFile);
        if (!dragImage.isNull() && (dragImage.width() > kDragImagePx || dragImage.height() > kDragImagePx))
            dragImage = dragImage.scaled(kDragImagePx, kDragImagePx, Qt::KeepAspectRatio, Qt::SmoothTransformation);
        QMetaObject::invokeMethod(QCoreApplication::instance(), [self, serial, bitmap, dragImage] {
            if (ClipboardBridge *bridge = self.data())
                bridge->decoded(serial, bitmap, dragImage);
        }, Qt::QueuedConnection);
    });
}

void ClipboardBridge::decoded(quint64 serial, const QImage &bitmap, const QImage &dragImage)
{
    if (serial != m_serial)
        return;
    const bool isDrag = m_isDrag;
    const QVariantMap payload = m_payload;
    m_payload.clear();
    QMimeData *mime = build(payload, bitmap);
    if (!mime) {
        lilshim::logEvent(QStringLiteral("clip_refused"), {{QStringLiteral("why"), QStringLiteral("png")}});
        if (isDrag)
            emit dragEnded(-1);
        else
            emit copied(false);
        return;
    }
    m_formats = mime->formats();
    if (!isDrag) {
        QClipboard *clipboard = QGuiApplication::clipboard();
        clipboard->setMimeData(mime); // takes it
        // A clipboard that didn't take it (another program holds it open) no longer owns it.
        const bool took = clipboard->mimeData() == mime;
        if (!took)
            lilshim::logEvent(QStringLiteral("clip_refused"), {{QStringLiteral("why"), QStringLiteral("clipboard")}});
        emit copied(took);
        return;
    }
    const bool down = m_runDrags ? (QGuiApplication::mouseButtons() & Qt::LeftButton) != 0 : m_testButtonDown;
    if (!down) {
        delete mime;
        emit dragEnded(0);
        return;
    }
    // This object's, never the pressed item's (which may go during exec), and guarded, so it is
    // deleted once.
    const QPointer<QDrag> drag = new QDrag(this);
    drag->setMimeData(mime); // the drag takes it
    if (!dragImage.isNull())
        drag->setPixmap(QPixmap::fromImage(dragImage));
    m_lastActions = int(kDragActions);
    m_lastDefault = int(kDragDefault);
    if (!m_runDrags) {
        delete drag.data();
        emit dragEnded(0);
        return;
    }
    const Qt::DropAction action = drag->exec(kDragActions, kDragDefault);
    delete drag.data(); // null when something deleted it during exec
    emit dragEnded(int(action));
}

void ClipboardBridge::cancel()
{
    ++m_serial;
    m_payload.clear();
    emit serialChanged();
}

void ClipboardBridge::copyText(const QString &text)
{
    cancel();
    auto *mime = new QMimeData;
    mime->setText(text);
    m_formats = mime->formats();
    QGuiApplication::clipboard()->setMimeData(mime);
}

QStringList ClipboardBridge::formats() const
{
    return m_formats;
}

int ClipboardBridge::lastDragActions() const
{
    return m_lastActions;
}

int ClipboardBridge::lastDragDefaultAction() const
{
    return m_lastDefault;
}

QByteArray ClipboardBridge::clipboardBytes(const QString &format) const
{
    const QMimeData *mime = QGuiApplication::clipboard()->mimeData();
    if (!mime || !mime->hasFormat(format))
        return {};
    const QByteArray bytes = mime->data(format);
    return bytes.size() > kMaxClipboardBytes ? QByteArray() : bytes;
}
