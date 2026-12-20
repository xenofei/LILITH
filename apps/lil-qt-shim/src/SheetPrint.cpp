#include "SheetPrint.h"

#ifndef NOMINMAX
#  define NOMINMAX
#endif
#include <windows.h>
#include <commdlg.h>

namespace {

// The page's inset inside the printable area: a quarter inch.
constexpr int kInsetDivisor = 4;
constexpr int kPointSize = 11;

// The dialog's handles, freed on every path.
struct DialogHandles
{
    PRINTDLGEXW &pd;
    ~DialogHandles()
    {
        if (pd.hDC)
            DeleteDC(pd.hDC);
        if (pd.hDevMode)
            GlobalFree(pd.hDevMode);
        if (pd.hDevNames)
            GlobalFree(pd.hDevNames);
    }
};

// Draws the page on `dc`; false when a GDI step fails.
bool drawPage(HDC dc, const QString &text)
{
    const int dpiX = GetDeviceCaps(dc, LOGPIXELSX);
    const int dpiY = GetDeviceCaps(dc, LOGPIXELSY);
    const int width = GetDeviceCaps(dc, HORZRES);
    const int height = GetDeviceCaps(dc, VERTRES);
    if (dpiX <= 0 || dpiY <= 0 || width <= 0 || height <= 0)
        return false;

    LOGFONTW lf = {};
    lf.lfHeight = -MulDiv(kPointSize, dpiY, 72);
    lf.lfWeight = FW_NORMAL;
    lf.lfCharSet = DEFAULT_CHARSET;
    lf.lfPitchAndFamily = FIXED_PITCH | FF_MODERN;
    wcscpy_s(lf.lfFaceName, L"Consolas");
    HFONT font = CreateFontIndirectW(&lf);
    if (!font)
        return false;
    HGDIOBJ previous = SelectObject(dc, font);

    // The printable area, from the device's own origin, less the inset on each side.
    RECT area = {dpiX / kInsetDivisor, dpiY / kInsetDivisor, width - dpiX / kInsetDivisor,
                 height - dpiY / kInsetDivisor};
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, RGB(0, 0, 0));
    const int drawn = DrawTextW(dc, reinterpret_cast<LPCWSTR>(text.utf16()), int(text.size()), &area,
                                DT_LEFT | DT_TOP | DT_WORDBREAK | DT_EDITCONTROL | DT_NOPREFIX | DT_EXPANDTABS);

    SelectObject(dc, previous);
    DeleteObject(font);
    return drawn > 0;
}

} // namespace

SheetPrintResult printSheet(const QString &text, quintptr owner)
{
    PRINTDLGEXW pd = {};
    pd.lStructSize = sizeof(pd);
    pd.hwndOwner = reinterpret_cast<HWND>(owner);
    pd.Flags = PD_RETURNDC | PD_NOPAGENUMS | PD_NOSELECTION | PD_NOCURRENTPAGE;
    pd.nCopies = 1;
    pd.nStartPage = START_PAGE_GENERAL;
    DialogHandles handles{pd};

    if (!pd.hwndOwner)
        return SheetPrintResult::Failed;
    if (FAILED(PrintDlgExW(&pd)))
        return SheetPrintResult::Failed;
    if (pd.dwResultAction != PD_RESULT_PRINT)
        return SheetPrintResult::Cancelled;
    if (!pd.hDC)
        return SheetPrintResult::Failed;

    DOCINFOW doc = {};
    doc.cbSize = sizeof(doc);
    doc.lpszDocName = L"LILITH recovery sheet";
    if (StartDocW(pd.hDC, &doc) <= 0)
        return SheetPrintResult::Failed;
    if (StartPage(pd.hDC) <= 0) {
        AbortDoc(pd.hDC);
        return SheetPrintResult::Failed;
    }
    const bool drawn = drawPage(pd.hDC, text);
    if (EndPage(pd.hDC) <= 0 || !drawn) {
        AbortDoc(pd.hDC);
        return SheetPrintResult::Failed;
    }
    return EndDoc(pd.hDC) > 0 ? SheetPrintResult::Printed : SheetPrintResult::Failed;
}
