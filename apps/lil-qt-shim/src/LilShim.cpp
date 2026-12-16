#include "LilShim.h"

#include "NoteGrab.h"
#include "NoteSource.h"
#include "lilshim/Activation.h"
#include "lilshim/QmlTimerWatch.h"
#include "lilshim/StallWatchdog.h"

#include <QAccessible>
#include <QColor>
#include <QFont>
#include <QFontInfo>
#include <QRawFont>
#include <QGuiApplication>
#include <QPalette>
#include <QQuickItem>
#include <QWindow>

LilShim::LilShim(QObject *parent)
    : QObject(parent)
{
}

void LilShim::activate(QObject *window, bool takeFocus) const
{
    lilshim::activate(qobject_cast<QWindow *>(window), takeFocus);
}

void LilShim::qmlTimerBeat(QObject *window) const
{
    lilshim::qmlTimerBeat(qobject_cast<QWindow *>(window));
}

bool LilShim::isModuleLoaded(const QString &dll) const
{
    return lilshim::isModuleLoaded(dll);
}

bool LilShim::showInExplorer(const QString &path) const
{
    return lilshim::showInExplorer(path);
}

QString LilShim::explorerSelectArgument(const QString &path) const
{
    return lilshim::explorerSelectArgument(path);
}

QVariantMap LilShim::componentVersions() const
{
    return {{"qt", QString::fromLatin1(qVersion())},
            {"webEngine", QStringLiteral(LIL_WEBENGINE_VERSION)},
            {"kddockwidgets", QStringLiteral(LIL_KDDW_VERSION)}};
}

QVariantMap LilShim::accessibleOf(QObject *item) const
{
    QAccessibleInterface *iface = item ? QAccessible::queryAccessibleInterface(item) : nullptr;
    if (!iface)
        return {{"role", 0}, {"name", QString()}, {"focusable", false}, {"actions", QStringList()}};
    QAccessibleActionInterface *actions = iface->actionInterface();
    return {{"role", int(iface->role())},
            {"name", iface->text(QAccessible::Name)},
            {"focusable", bool(iface->state().focusable)},
            {"actions", actions ? actions->actionNames() : QStringList()}};
}

void LilShim::applyPalette(const QVariantMap &colors) const
{
    static const std::pair<const char *, QPalette::ColorRole> roles[] = {
        {"window", QPalette::Window},       {"windowText", QPalette::WindowText},
        {"base", QPalette::Base},           {"alternateBase", QPalette::AlternateBase},
        {"text", QPalette::Text},           {"button", QPalette::Button},
        {"buttonText", QPalette::ButtonText}, {"light", QPalette::Light},
        {"mid", QPalette::Mid},             {"dark", QPalette::Dark},
        {"highlight", QPalette::Highlight}, {"highlightedText", QPalette::HighlightedText},
        {"placeholderText", QPalette::PlaceholderText},
    };
    QPalette palette = QGuiApplication::palette();
    for (const auto &[key, role] : roles) {
        const QVariant v = colors.value(QString::fromLatin1(key));
        if (v.isValid())
            palette.setColor(role, v.value<QColor>());
    }
    QGuiApplication::setPalette(palette);
}

void LilShim::startStallWatchdog() const
{
    lilshim::startStallWatchdog();
}

QVariantMap LilShim::stallCounts() const
{
    const lilshim::StallCounts c = lilshim::stallCounts();
    return {{"stalls", c.stalls}, {"stacks", c.stacks}};
}

QVariantMap LilShim::resolvedFont(int weight) const
{
    QFont font = QGuiApplication::font();
    font.setWeight(QFont::Weight(weight));
    const QFontInfo info(font);
    // The face file the engine really uses: a weight synthesised from another face keeps that
    // face's style name.
    const QRawFont raw = QRawFont::fromFont(font);
    return {{"family", info.family()}, {"weight", info.weight()}, {"style", raw.styleName()}};
}

QVariantMap LilShim::describeItem(QObject *item) const
{
    return notesource::describeItem(qobject_cast<QQuickItem *>(item));
}

QVariantMap LilShim::grabWindow(int windowId, const QString &folder, int n, const QVariantList &crops) const
{
    return notegrab::grabWindow(windowId, folder, n, crops);
}

bool LilShim::maskPicture(const QString &folder, const QString &src, const QString &dst,
                          const QVariantList &rects) const
{
    return notegrab::maskPicture(folder, src, dst, rects);
}

NotePicker *LilShim::picker() const
{
    return NotePicker::instance();
}
