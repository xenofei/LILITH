#pragma once
// NoteGrab (plan 4e, Task 8; QA-093): Point and note's pictures. LilShim.grabWindow and
// LilShim.maskPicture call it; lil_qt's NotesBridge calls those through the `shim` it is given.
// GUI thread only.
//
//   grabWindow(windowId, folder, n, crops)
//       grabs the window describeItem numbered `windowId` (NoteSource's windowId) and writes, in
//       `folder` (the note's draft folder, which the note store made):
//       - `window-<n>.png`, the window as it is, in device pixels;
//       - `pick-<k>.png` for each crop {n: k, rect: {x, y, width, height}} (device pixels,
//         relative to the window), cut to the window's picture.
//       It gives {file, crops: [{n, file}], pictureRects: [{x, y, width, height}]}: pictureRects
//       are the device-pixel rects of the visible Image items the window shows (the workspace's
//       pictures), each cut to its clipping ancestors and the window, for the masked resend
//       only. A crop that falls outside the picture, or can't be written, is left out of
//       `crops`. {error} in words when the window is gone or its picture can't be taken or
//       written. Nothing looks at what a picture shows: every picture is kept as it is (OD-3).
//   maskPicture(folder, src, dst, rects)
//       writes `dst` in `folder`: `src` with each rect (device pixels) filled black; false when
//       `src` can't be read or `dst` written.
//   Each picture is written as `<name>.tmp`, then renamed over `<name>`: a reader sees all of
//   it or none.

#include <QString>
#include <QVariantList>
#include <QVariantMap>

namespace notegrab {

QVariantMap grabWindow(int windowId, const QString &folder, int n, const QVariantList &crops);
bool maskPicture(const QString &folder, const QString &src, const QString &dst, const QVariantList &rects);

} // namespace notegrab
