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
constexpr UINT kTextFormat = DT_LEFT | DT_TOP | DT_WORDBREAK | DT_EDITCONTROL | DT_NOPREFIX | DT_EXPANDTABS;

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

// The page's font, selected into the device context for as long as it lives.
struct PageFont
{
    HDC dc;
    HFONT font = nullptr;
    HGDIOBJ previous = nullptr;

    explicit PageFont(HDC d) : dc(d)
    {
        LOGFONTW lf = {};
        lf.lfHeight = -MulDiv(kPointSize, GetDeviceCaps(dc, LOGPIXELSY), 72);
        lf.lfWeight = FW_NORMAL;
        lf.lfCharSet = DEFAULT_CHARSET;
        lf.lfPitchAndFamily = FIXED_PITCH | FF_MODERN;
        wcscpy_s(lf.lfFaceName, L"Consolas");
        font = CreateFontIndirectW(&lf);
        if (font)
            previous = SelectObject(dc, font);
    }
    ~PageFont()
    {
        if (font) {
            SelectObject(dc, previous);
            DeleteObject(font);
        }
    }
};

// The printable area less the inset; empty when the device reports none.
RECT pageArea(HDC dc)
{
    const int dpiX = GetDeviceCaps(dc, LOGPIXELSX);
    const int dpiY = GetDeviceCaps(dc, LOGPIXELSY);
    const int width = GetDeviceCaps(dc, HORZRES);
    const int height = GetDeviceCaps(dc, VERTRES);
    if (dpiX <= 0 || dpiY <= 0 || width <= 0 || height <= 0)
        return {};
    return {dpiX / kInsetDivisor, dpiY / kInsetDivisor, width - dpiX / kInsetDivisor, height - dpiY / kInsetDivisor};
}

LPCWSTR wide(const QString &text)
{
    return reinterpret_cast<LPCWSTR>(text.utf16());
}

// Whether the wrapped text fits the page's height (DT_CALCRECT measures without drawing).
bool fitsOnePage(HDC dc, const QString &text)
{
    const RECT area = pageArea(dc);
    if (area.right <= area.left || area.bottom <= area.top)
        return false;
    PageFont font(dc);
    if (!font.font)
        return false;
    RECT measured = area;
    if (DrawTextW(dc, wide(text), int(text.size()), &measured, kTextFormat | DT_CALCRECT) <= 0)
        return false;
    return measured.bottom <= area.bottom;
}

// Draws the page on `dc`; false when a GDI step fails.
bool drawPage(HDC dc, const QString &text)
{
    RECT area = pageArea(dc);
    PageFont font(dc);
    if (!font.font)
        return false;
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, RGB(0, 0, 0));
    return DrawTextW(dc, wide(text), int(text.size()), &area, kTextFormat) > 0;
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
    // A page too small for the wrapped sheet prints nothing: never a cut sheet reported as printed.
    if (!fitsOnePage(pd.hDC, text))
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
