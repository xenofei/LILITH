#pragma once
// The recovery sheet's printing (SheetOut.print): the system's print dialog (PrintDlgExW) owned by
// `owner` (an HWND), then GDI on the device context it returns. See SheetOut.h for the contract.

#include <QString>
#include <QtGlobal>

enum class SheetPrintResult { Printed, Cancelled, Failed };

// Prints `text` (CRLF line ends) on one page in Consolas, about 11 pt, inside the printable area,
// long lines wrapped at its width. Frees the device context and the DEVMODE and DEVNAMES handles on
// every path.
SheetPrintResult printSheet(const QString &text, quintptr owner);
