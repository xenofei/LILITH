// The suite's theme (singleton): dark, built from design tokens (APP-012). A light theme comes
// later. tst_theme checks the contrast: `text` and `textMuted` at least 4.5:1 on `bg`, `surface`
// and `surfaceRaised`, `focus` at least 3:1, and the five label colours at least 3:1 on `surface`
// (WCAG 2.2).
pragma Singleton
import QtQuick

QtObject {
    // The window behind everything.
    readonly property color bg: "#16181d"
    // Panels and cards.
    readonly property color surface: "#1f2229"
    // What sits on a surface: buttons, fields, title bars, banners.
    readonly property color surfaceRaised: "#2a2e37"
    readonly property color text: "#e3e5ea"
    readonly property color textMuted: "#a3a9b4"
    readonly property color accent: "#7aa2f7"
    readonly property color danger: "#f7768e"
    readonly property color warning: "#e0af68"
    readonly property color ok: "#9ece6a"
    // The keyboard focus ring.
    readonly property color focus: "#7dcfff"
    // The five colour labels (APP-143), as LLabelDots draws them: at least 3:1 on `surface`.
    readonly property color labelRed: "#e8615a"
    readonly property color labelYellow: "#e5c04b"
    readonly property color labelGreen: "#6cc070"
    readonly property color labelBlue: "#5b9cf0"
    readonly property color labelPurple: "#b083f0"

    // Deprecated aliases of `bg` and `surface`, kept until the tasks that still use them have
    // merged.
    readonly property color window: bg
    readonly property color panel: surface

    // The UI face (the owner's choice), bundled with the shim (Inter 4.1, OFL-1.1) and set once
    // as the application font by lil-image's main.cpp and the QML test runner, which read it
    // from here (lilshim::applyThemeFont). Text items follow the application font; a Templates
    // control takes its font from the platform theme instead, so each base control sets
    // `font.family` to this itself.
    readonly property string fontFamily: "Inter"
    readonly property int spacing: 8
    readonly property int radius: 4
    readonly property int fontSize: 13
    readonly property int focusWidth: 2
    // The thumbnail tiers in pixels, before the display scale (APP-038), and the gap between
    // tiles in a grid.
    readonly property var tileSizes: [96, 160, 256, 384, 512]
    readonly property int tileGap: 8
    // The width of a panel's side column (the Asset browser's sources and facets).
    readonly property int sideColumnWidth: 240

    // The application palette built from the tokens (LilShim.applyPalette): what Qt and
    // KDDockWidgets colour from the system palette follows the theme.
    readonly property var palette: ({
        window: bg, windowText: text, base: surface, alternateBase: surfaceRaised, text: text,
        button: surfaceRaised, buttonText: text, light: surfaceRaised, mid: surfaceRaised,
        dark: bg, highlight: accent, highlightedText: bg, placeholderText: textMuted
    })
}
