#include "lil_qt/src/qt/notes_link.h"
#include "lil_qt/src/qt/core_link.h"
#include "lil_qt/src/qt/notes_bridge.cxxqt.h"

#include <QtCore/QAbstractItemModel>
#include <QtCore/QJsonArray>
#include <QtCore/QJsonDocument>
#include <QtCore/QJsonObject>
#include <QtCore/QMetaMethod>
#include <QtCore/QTimer>
#include <QtQml/QJSValue>

namespace lil_qt {

namespace {

QObject *objectOf(const QVariant &value)
{
    return value.metaType().flags().testFlag(QMetaType::PointerToQObject) ? value.value<QObject *>()
                                                                          : nullptr;
}

// A QML function's value comes as a QJSValue: its plain variant.
QVariant plain(const QVariant &value)
{
    if (value.metaType() == QMetaType::fromType<QJSValue>())
        return value.value<QJSValue>().toVariant();
    return value;
}

// Calls `name` on `object` with `args`, each converted to its parameter's type (a QML function
// takes QVariants); its value, invalid when there is no such method or an argument doesn't
// convert.
QVariant invoke(QObject *object, const char *name, const QVariantList &args)
{
    if (!object)
        return {};
    const QMetaObject *meta = object->metaObject();
    QMetaMethod method;
    for (int i = meta->methodCount() - 1; i >= 0 && !method.isValid(); --i) {
        const QMetaMethod m = meta->method(i);
        if (m.name() == name && m.parameterCount() == args.size()
            && (m.methodType() == QMetaMethod::Method || m.methodType() == QMetaMethod::Slot))
            method = m;
    }
    if (!method.isValid())
        return {};
    QVariantList converted;
    converted.reserve(args.size());
    QList<void *> argv{nullptr};
    for (int i = 0; i < args.size(); ++i) {
        const QMetaType type = method.parameterMetaType(i);
        QVariant arg = args.at(i);
        if (type != QMetaType::fromType<QVariant>() && !arg.convert(type))
            return {};
        converted.append(arg);
    }
    for (int i = 0; i < args.size(); ++i) {
        QVariant &arg = converted[i];
        argv.append(method.parameterMetaType(i) == QMetaType::fromType<QVariant>() ? static_cast<void *>(&arg)
                                                                                    : arg.data());
    }
    const QMetaType returnType = method.returnMetaType();
    QVariant result;
    if (returnType == QMetaType::fromType<QVariant>())
        argv[0] = &result;
    else if (returnType.isValid() && returnType.id() != QMetaType::Void) {
        result = QVariant(returnType);
        argv[0] = result.data();
    }
    QMetaObject::metacall(object, QMetaObject::InvokeMetaMethod, method.methodIndex(), argv.data());
    return plain(result);
}

QVariantList listOf(const QString &json)
{
    return QJsonDocument::fromJson(json.toUtf8()).array().toVariantList();
}

} // namespace

bool bindNotesBridge(const CoreLink &link, const NotesBridge &bridge, const QVariant &core)
{
    return link.bind(&bridge, core);
}

QString notesProperty(const QVariant &object, const QString &name)
{
    QObject *o = objectOf(object);
    if (!o)
        return {};
    const QVariant value = o->property(name.toUtf8().constData());
    if (value.metaType() == QMetaType::fromType<bool>())
        return value.toBool() ? QStringLiteral("true") : QStringLiteral("false");
    return value.toString();
}

QString notesGrab(const QVariant &shim, std::int64_t windowId, const QString &folder, std::int32_t n,
                  const QString &cropsJson)
{
    const QVariant answer = invoke(objectOf(shim), "grabWindow",
                                   {QVariant(int(windowId)), QVariant(folder), QVariant(int(n)),
                                    QVariant(listOf(cropsJson))});
    if (!answer.isValid())
        return QStringLiteral(R"({"error":"There is no shim to take the pictures."})");
    return QString::fromUtf8(QJsonDocument(QJsonObject::fromVariantMap(answer.toMap())).toJson(QJsonDocument::Compact));
}

bool notesMask(const QVariant &shim, const QString &folder, const QString &src, const QString &dst,
               const QString &rectsJson)
{
    return invoke(objectOf(shim), "maskPicture",
                  {QVariant(folder), QVariant(src), QVariant(dst), QVariant(listOf(rectsJson))})
        .toBool();
}

QString notesModelRows(const QVariant &model, std::int32_t count)
{
    auto *list = qobject_cast<QAbstractItemModel *>(objectOf(model));
    if (!list || count <= 0)
        return QStringLiteral("[]");
    const int rows = list->rowCount();
    QVariantList out;
    for (int row = qMax(0, rows - count); row < rows; ++row) {
        const QVariant value = invoke(list, "get", {QVariant(row)});
        if (value.isValid())
            out.append(value);
    }
    return QString::fromUtf8(QJsonDocument::fromVariant(out).toJson(QJsonDocument::Compact));
}

void notesPollLater(const NotesBridge &bridge, std::uint32_t ms, std::uint64_t generation)
{
    auto *target = const_cast<NotesBridge *>(&bridge);
    // The bridge is the timer's context: once it is gone, the timer never fires.
    QTimer::singleShot(int(ms), target, [target, generation] { target->pollDue(generation); });
}

bool notesStart(const QVariant &starter, const QString &exe, const QString &channel)
{
    return invoke(objectOf(starter), "start", {QVariant(exe), QVariant(channel)}).toBool();
}

} // namespace lil_qt
