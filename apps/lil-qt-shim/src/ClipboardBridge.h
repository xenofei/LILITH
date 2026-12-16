#pragma once
// Clipboard, a QML singleton of module Lilith.Shim: Copy and drag-out of a sealed version's
// primary file (APP-068, APP-069, APP-070; P4c-R19, P4c-R35). It places the bytes it is handed and
// parses nothing (APP-032): every payload is built in Rust (lil_qt's Exports).
//
// The MIME data (one QMimeData subclass, the roadmap's recipe):
//   application/x-lilith-ref                   the payload's `refJson` bytes;
//   application/x-qt-windows-mime;value="PNG"  the payload's `png` bytes, unchanged, only when it
//                                              has them; bytes that don't read as a PNG refuse
//                                              the whole payload;
//   a bitmap (setImageData)                    `bitmapFile` decoded, when there is one;
//   text/uri-list                              never set: declared, and answered when asked by
//                                              the export sink (lilshim::exportSink) with the
//                                              payload's `token`, so the exported copy is made
//                                              only when a program asks for it. With no sink,
//                                              no token or `offers.url` false, not declared.
// No text, ever. Qt's own extra Windows formats (UniformResourceLocator(W), image/*) are
// tolerated.
//
//   copy(payload)        builds it and sets the clipboard; `copied(ok)`, true only when the
//                        clipboard took it (false: refused, or the clipboard didn't take it).
//   drag(payload)        builds it, then runs QDrag::exec(Copy, Copy), only if the left button is
//                        still down when it is ready (else no drag runs: OLE would take a drag
//                        begun with the button up as a drop); `dragEnded(action)`, 0 when it
//                        didn't start, -1 when its data was refused. The drag image is
//                        `dragImageFile`, at most 128 px on its long side. The QDrag belongs to
//                        this object (never to the item pressed, which may go during exec) and is
//                        held through a guarded pointer, so it is deleted once.
//   copyText(text)       text alone (Copy reference).
//   formats()            the formats the last MIME data built declares.
//   lastDragActions(), lastDragDefaultAction()
//                        the supported and the default action last handed to exec (0 when the
//                        last drag didn't get that far).
//   clipboardBytes(f)    one format's raw bytes now on the clipboard, at most 1 MiB (more: none).
//   serial               rises with each copy, drag, copyText and cancel: a copy's or a drag's
//                        signal is for the request that made it the latest (the browser's and
//                        the Inspector's CopyOut share this one object; one whose request is no
//                        longer the latest knows it is replaced, and that no signal will come).
//   cancel()             drops a copy or a drag still decoding: it places nothing, signals nothing.
//                        For core/CopyOut.qml (each start takes the serial with it) and the tests
//                        only: no panel calls it (crates/lil-qt/tests/clipboard_seams.rs).
//   runDrags             true; false in the offscreen tests, where exec would wait: the drag is
//                        built and its actions recorded, `dragEnded(0)` follows and nothing runs.
//                        For the tests only: nothing under apps/lil-ui-kit/qml/ writes it (the
//                        same test).
//   testButtonDown       the "left button down" answer used instead of the real one, only while
//                        runDrags is false (the tests' seam; true).
// The files are decoded off the GUI thread (QImageReader, the format forced to PNG, Qt's
// allocation limit on), so copy and drag answer through their signals, never at once. A newer
// copy or drag drops an older one still decoding.

#include <QByteArray>
#include <QImage>
#include <QObject>
#include <QPointer>
#include <QStringList>
#include <QVariantMap>
#include <QtQml/qqmlregistration.h>

class ClipboardBridge : public QObject
{
    Q_OBJECT
    QML_NAMED_ELEMENT(Clipboard)
    QML_SINGLETON
    Q_PROPERTY(int serial READ serial NOTIFY serialChanged)
    Q_PROPERTY(bool runDrags READ runDrags WRITE setRunDrags NOTIFY runDragsChanged)
    Q_PROPERTY(bool testButtonDown READ testButtonDown WRITE setTestButtonDown NOTIFY testButtonDownChanged)

public:
    explicit ClipboardBridge(QObject *parent = nullptr);
    ~ClipboardBridge() override;

    Q_INVOKABLE void copy(const QVariantMap &payload);
    Q_INVOKABLE void drag(const QVariantMap &payload);
    Q_INVOKABLE void copyText(const QString &text);
    Q_INVOKABLE void cancel();
    Q_INVOKABLE QStringList formats() const;
    Q_INVOKABLE int lastDragActions() const;
    Q_INVOKABLE int lastDragDefaultAction() const;
    Q_INVOKABLE QByteArray clipboardBytes(const QString &format) const;

    int serial() const { return int(m_serial); }
    bool runDrags() const { return m_runDrags; }
    void setRunDrags(bool on);
    bool testButtonDown() const { return m_testButtonDown; }
    void setTestButtonDown(bool down);

    // Called on the GUI thread when a request's files are decoded.
    void decoded(quint64 serial, const QImage &bitmap, const QImage &dragImage);

signals:
    void copied(bool ok);
    void dragEnded(int action);
    void serialChanged();
    void runDragsChanged();
    void testButtonDownChanged();

private:
    void start(bool isDrag, const QVariantMap &payload);

    bool m_runDrags = true;
    bool m_testButtonDown = true;
    quint64 m_serial = 0;
    // The request decoding now (the latest).
    bool m_isDrag = false;
    QVariantMap m_payload;
    QStringList m_formats;
    int m_lastActions = 0;
    int m_lastDefault = 0;
};
