#include "SheetOut.h"

#include "SheetPrint.h"
#include "lilshim/LogBridge.h"

#include <QSaveFile>
#include <QWindow>

namespace {

// The text with CRLF line ends, whatever it came with.
QString withCrlf(const QString &text)
{
    QString out = text;
    out.replace(QLatin1String("\r\n"), QLatin1String("\n"));
    out.replace(QLatin1Char('\r'), QLatin1Char('\n'));
    out.replace(QLatin1Char('\n'), QLatin1String("\r\n"));
    return out;
}

} // namespace

SheetOut::SheetOut(QObject *parent) : QObject(parent) {}

bool SheetOut::writeTo(const QUrl &url, const QString &text) const
{
    const QString path = url.isLocalFile() ? url.toLocalFile() : QString();
    bool ok = !path.isEmpty();
    if (ok) {
        // QSaveFile writes a temporary file beside the target and renames it over the target on
        // commit; a failed write or commit removes the temporary file.
        QSaveFile file(path);
        ok = file.open(QIODevice::WriteOnly);
        if (ok) {
            const QByteArray bytes = withCrlf(text).toUtf8();
            ok = file.write(bytes) == bytes.size();
            if (ok)
                ok = file.commit();
            else
                file.cancelWriting();
        }
    }
    if (!ok)
        lilshim::logEvent(QStringLiteral("sheet_save_failed"));
    return ok;
}

quintptr SheetOut::ownerOf(QWindow *window) const
{
    return window ? quintptr(window->winId()) : 0;
}

bool SheetOut::print(const QString &text, QWindow *window) const
{
    const quintptr owner = ownerOf(window);
    if (!owner)
        return false;
    const SheetPrintResult result = printSheet(withCrlf(text), owner);
    if (result == SheetPrintResult::Failed)
        lilshim::logEvent(QStringLiteral("sheet_print_failed"));
    return result == SheetPrintResult::Printed;
}
