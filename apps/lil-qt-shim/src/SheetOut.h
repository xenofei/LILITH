#pragma once
// SheetOut, a QML singleton of module Lilith.Shim: the Backups panel's recovery sheet, saved or
// printed (OPS-050; Appendix L "The recovery sheet"). The panel's own FileDialog picks where to save;
// this writes the file. Printing uses the system's print dialog (PrintDlgExW, SheetPrint.cpp) and
// GDI, so the app needs neither Qt Widgets nor Qt PrintSupport and stays a QGuiApplication.
//
//   writeTo(url, text)   writes `text` (the sheet's words) as UTF-8 with CRLF line ends to the
//                        local file `url` names: to a temporary file in the same folder, renamed
//                        over the target once whole (QSaveFile). True when the file is in place;
//                        false otherwise, with no temporary file left behind.
//   print(text, window)  opens the print dialog owned by `window` (the panel's QQuickWindow) and,
//                        once you print, prints `text` on one page in a monospace font, long lines
//                        wrapped at the printable width. True when the page went to the printer;
//                        false when you cancel (no error), when the wrapped text is taller than
//                        the page (nothing is printed) or printing failed. False at once, with no
//                        dialog, for no window.
//   ownerOf(window)      the window handle print() gives the dialog as its owner, 0 for none: the
//                        tests' check of the window print() is handed, which stops before the
//                        dialog (offscreen has no system window to own one).
//
// Secrecy: the sheet holds the backup password. Neither call keeps `text` in any member after it
// returns, and neither logs it, the path or the file name: a failure logs one fixed event
// (sheet_save_failed, sheet_print_failed) and nothing else.

#include <QObject>
#include <QString>
#include <QUrl>
#include <QtQml/qqmlregistration.h>

class QWindow;

class SheetOut : public QObject
{
    Q_OBJECT
    QML_NAMED_ELEMENT(SheetOut)
    QML_SINGLETON

public:
    explicit SheetOut(QObject *parent = nullptr);

    Q_INVOKABLE bool writeTo(const QUrl &url, const QString &text) const;
    Q_INVOKABLE bool print(const QString &text, QWindow *window) const;
    Q_INVOKABLE quintptr ownerOf(QWindow *window) const;
};
