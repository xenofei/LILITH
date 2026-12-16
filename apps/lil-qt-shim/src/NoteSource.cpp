#include "NoteSource.h"

#include <QGuiApplication>
#include <QHash>
#include <QQuickItem>
#include <QQuickWindow>
#include <QRectF>
#include <QStringList>
#include <QTextDocument>
#include <QTextDocumentFragment>
#include <QtMath>

// The shim's only QtQml private headers (Qt6::QmlPrivate; spike 14, §7).
#include <QtQml/private/qqmldata_p.h>
#include <QtQml/private/qqmlmetatype_p.h>
#include <QtQml/private/qv4executablecompilationunit_p.h>

namespace {

constexpr qsizetype kMaxText = 500;
// Where a window keeps its id: a dynamic property, so the id lives exactly as long as the window.
constexpr const char *kWindowIdProperty = "_lilshim_note_window_id";

struct Source
{
    QString url;
    int line = 0;
    int column = 0;
};

// What the QML engine recorded for `o`: false for an item made in C++ (no QQmlData, or line 0
// and no compilation unit).
bool ownSource(const QObject *o, Source *out)
{
    const QQmlData *data = QQmlData::get(o);
    if (!data || data->lineNumber == 0 || !data->compilationUnit)
        return false;
    out->url = data->compilationUnit->fileName();
    out->line = data->lineNumber;
    out->column = data->columnNumber;
    return true;
}

// Each C++ class's name in QML: its first registration with a name. QQmlMetaType::qmlType(mo)
// gives the last one, and QtQuick.Layouts and QtQuick.Controls register QQuickItem, QQuickText and
// others again without a name, which would make every plain Item a QtObject. Modules register as
// they load, and types can go as the engine trims its caches, so describeItem rebuilds the map on
// every call (Task 5's review, L-6: a count can stay the same while the types change). It costs
// tens of microseconds, once per click. GUI thread only.
QHash<const QMetaObject *, QString> &registeredNames()
{
    static QHash<const QMetaObject *, QString> names;
    return names;
}

void refreshRegisteredNames()
{
    const QList<QQmlType> types = QQmlMetaType::qmlAllTypes();
    QHash<const QMetaObject *, QString> &names = registeredNames();
    names.clear();
    for (const QQmlType &type : types) {
        if (!type.isValid() || type.isComposite() || type.isInlineComponentType()
            || type.isSingleton() || type.isValueType() || type.isSequentialContainer())
            continue;
        const QString name = type.elementName();
        const QMetaObject *mo = type.baseMetaObject();
        if (!name.isEmpty() && mo && !names.contains(mo))
            names.insert(mo, name);
    }
}

// The QML type:
// - a QML file type's name without its _QMLTYPE_ suffix;
// - an inline component's name: a class the QML engine made (before the property cache's first
//   C++ class) with no suffix, such as Badge over QQuickRectangle, or Badge_QML_n over
//   QQuickRectangle;
// - else the name the nearest registered C++ class has in QML (a QQuickRectangle is a Rectangle;
//   an object with properties of its own, Base_QML_n over Base, is its base's type; an
//   unregistered class, such as a window's root item, is its nearest registered base's).
QString qmlTypeOf(const QObject *o)
{
    const QQmlData *data = QQmlData::get(o);
    const QMetaObject *firstCpp = data && data->propertyCache
        ? data->propertyCache->firstCppMetaObject()
        : nullptr;
    bool madeByQml = firstCpp != nullptr;
    for (const QMetaObject *mo = o->metaObject(); mo; mo = mo->superClass()) {
        if (mo == firstCpp)
            madeByQml = false;
        const QString cls = QString::fromLatin1(mo->className());
        const qsizetype composite = cls.indexOf(QLatin1String("_QMLTYPE_"));
        if (composite > 0)
            return cls.left(composite);
        const qsizetype own = cls.indexOf(QLatin1String("_QML_"));
        if (own > 0) {
            QString base = mo->superClass() ? QString::fromLatin1(mo->superClass()->className())
                                            : QString();
            if (const qsizetype suffix = base.indexOf(QLatin1String("_QML")); suffix > 0)
                base.truncate(suffix);
            if (cls.left(own) != base)
                return cls.left(own);
            continue;
        }
        if (madeByQml)
            return cls;
        const auto name = registeredNames().constFind(mo);
        if (name != registeredNames().constEnd())
            return *name;
    }
    return QString::fromLatin1(o->metaObject()->className());
}

bool hasProperty(const QObject *o, const char *name)
{
    return o->metaObject()->indexOfProperty(name) >= 0;
}

// A field that hides what is typed (a password's echo mode) shows its mask instead.
bool isMasked(const QObject *o)
{
    return hasProperty(o, "echoMode") && o->property("echoMode").toInt() != 0
        && hasProperty(o, "displayText");
}

// Every text the description carries (visibleText, props.text, props.selectedText) is cut to
// kMaxText characters, never inside a surrogate pair.
QString capped(QString text)
{
    if (text.size() > kMaxText) {
        qsizetype cut = kMaxText;
        if (text.at(cut - 1).isHighSurrogate())
            --cut;
        text.truncate(cut);
    }
    return text;
}

// What a text item shows, as plain text: rich, styled, Markdown and auto-detected markup lose their
// tags and hidden link targets.
QString plainTextOf(const QObject *o)
{
    const QString text = o->property("text").toString();
    if (!hasProperty(o, "textFormat"))
        return text;
    constexpr int kStyledText = 4; // Text.StyledText, an HTML subset
    switch (o->property("textFormat").toInt()) {
    case Qt::RichText:
    case kStyledText:
        return QTextDocumentFragment::fromHtml(text).toPlainText();
    case Qt::MarkdownText:
        return QTextDocumentFragment::fromMarkdown(text).toPlainText();
    case Qt::AutoText:
        return Qt::mightBeRichText(text) ? QTextDocumentFragment::fromHtml(text).toPlainText() : text;
    default:
        return text;
    }
}

QString ownText(const QObject *o)
{
    return isMasked(o) ? o->property("displayText").toString() : plainTextOf(o);
}

void collectVisibleText(const QQuickItem *item, QStringList *parts, qsizetype *length)
{
    for (const QQuickItem *child : item->childItems()) {
        if (*length > kMaxText)
            return;
        if (!child->isVisible())
            continue;
        if (child->inherits("QQuickText")) {
            const QString text = plainTextOf(child);
            if (!text.isEmpty()) {
                parts->append(text);
                *length += text.size() + 1;
            }
        }
        collectVisibleText(child, parts, length);
    }
}

QString visibleTextOf(const QQuickItem *item)
{
    QString text;
    if (hasProperty(item, "text")) {
        text = ownText(item);
    } else {
        QStringList parts;
        qsizetype length = 0;
        collectVisibleText(item, &parts, &length);
        text = parts.join(QLatin1Char('\n'));
    }
    return capped(text);
}

QVariantMap propsOf(const QQuickItem *item)
{
    QVariantMap props{{QStringLiteral("enabled"), item->isEnabled()},
                      {QStringLiteral("visible"), item->isVisible()}};
    if (hasProperty(item, "checked"))
        props.insert(QStringLiteral("checked"), item->property("checked").toBool());
    if (hasProperty(item, "currentIndex"))
        props.insert(QStringLiteral("currentIndex"), item->property("currentIndex").toInt());
    if (hasProperty(item, "text"))
        props.insert(QStringLiteral("text"), capped(ownText(item)));
    if (hasProperty(item, "selectedText") && !isMasked(item)) {
        const QString selected = item->property("selectedText").toString();
        if (!selected.isEmpty())
            props.insert(QStringLiteral("selectedText"), capped(selected));
    }
    return props;
}

QVariantMap rectOf(const QQuickItem *item)
{
    const QQuickWindow *window = item->window();
    const qreal dpr = window ? window->devicePixelRatio() : 1.0;
    return notesource::deviceRect(item->mapRectToScene(QRectF(0, 0, item->width(), item->height())), dpr);
}

QVariantMap sourceMap(const Source &s)
{
    return {{QStringLiteral("url"), s.url},
            {QStringLiteral("line"), s.line},
            {QStringLiteral("column"), s.column}};
}

} // namespace

namespace notesource {

QVariantMap deviceRect(const QRectF &scene, qreal dpr)
{
    // Outward, with a hair of tolerance so 168.00000000000003 stays 168.
    constexpr qreal eps = 1e-6;
    const int left = qFloor(scene.left() * dpr + eps);
    const int top = qFloor(scene.top() * dpr + eps);
    const int right = qCeil(scene.right() * dpr - eps);
    const int bottom = qCeil(scene.bottom() * dpr - eps);
    return {{QStringLiteral("x"), left},
            {QStringLiteral("y"), top},
            {QStringLiteral("width"), right - left},
            {QStringLiteral("height"), bottom - top}};
}

int windowId(QQuickWindow *window)
{
    if (!window)
        return 0;
    static int lastId = 0;
    const QVariant id = window->property(kWindowIdProperty);
    if (id.isValid())
        return id.toInt();
    window->setProperty(kWindowIdProperty, ++lastId);
    return lastId;
}

QQuickWindow *windowById(int id)
{
    if (id <= 0)
        return nullptr;
    for (QWindow *window : QGuiApplication::allWindows()) {
        auto *quick = qobject_cast<QQuickWindow *>(window);
        if (quick && quick->property(kWindowIdProperty).toInt() == id)
            return quick;
    }
    return nullptr;
}

QVariantMap describeItem(QQuickItem *item)
{
    if (!item)
        return {};
    refreshRegisteredNames();

    // The item, then its ancestors out to the window's content item.
    QList<QQuickItem *> path;
    for (QQuickItem *at = item; at; at = at->parentItem())
        path.append(at);

    QVariant source; // null until an item on the path has one
    QVariantList chain;
    Source last;
    for (QQuickItem *at : path) {
        Source s;
        if (!ownSource(at, &s))
            continue;
        if (source.isNull())
            source = sourceMap(s);
        if (!chain.isEmpty() && s.url == last.url && s.line == last.line && s.column == last.column)
            continue;
        QVariantMap entry = sourceMap(s);
        entry.insert(QStringLiteral("qmlType"), qmlTypeOf(at));
        chain.append(entry);
        last = s;
    }
    if (source.isNull())
        source = QVariant::fromValue(nullptr);

    QVariantList labelPath;
    for (qsizetype i = path.size() - 1; i >= 0; --i) {
        const QQuickItem *at = path.at(i);
        const QString noteName = at->property("noteName").toString();
        QString step = !noteName.isEmpty() ? noteName : at->objectName();
        if (step.isEmpty()) {
            step = qmlTypeOf(at);
            if (step == QLatin1String("Item") && at != item)
                continue;
        }
        labelPath.append(step);
    }

    return {{QStringLiteral("labelPath"), labelPath},
            {QStringLiteral("qmlType"), qmlTypeOf(item)},
            {QStringLiteral("objectName"), item->objectName()},
            {QStringLiteral("noteName"), item->property("noteName").toString()},
            {QStringLiteral("source"), source},
            {QStringLiteral("chain"), chain},
            {QStringLiteral("rect"), rectOf(item)},
            {QStringLiteral("windowId"), windowId(item->window())},
            {QStringLiteral("visibleText"), visibleTextOf(item)},
            {QStringLiteral("props"), propsOf(item)}};
}

} // namespace notesource
