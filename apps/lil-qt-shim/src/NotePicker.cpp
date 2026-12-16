#include "NotePicker.h"

#include "NoteSource.h"

#include <QFontMetricsF>
#include <QGuiApplication>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QPainter>
#include <QStyleHints>
#include <QQmlEngine>
#include <QQuickItem>
#include <QQuickPaintedItem>
#include <QQuickWindow>
#include <QSGNode>
#include <QSGRectangleNode>
#include <QWheelEvent>
#include <QtMath>

#include <algorithm>

// The pointing devices' grabs, to cancel a press held when picking starts (QPointingDevicePrivate;
// Lilith.Shim links Qt6::GuiPrivate already).
#include <QtGui/private/qpointingdevice_p.h>

namespace {

// The kit's Theme.accent and Theme.bg. Theme is a QML singleton of Lilith.UiKit, which the shim
// doesn't depend on, so the colours are constants here.
constexpr QRgb kAccent = 0xff7aa2f7;
constexpr QRgb kLabelText = 0xff16181d;
constexpr qreal kOutline = 2;     // logical pixels, inside the outlined rectangle
constexpr qreal kLabelPad = 3;
constexpr qreal kDragDistance = 6; // logical pixels; a longer drag makes a Region pick
constexpr int kWheelStep = 120;    // one notch
constexpr int kEscReleaseWaitMs = 1000; // the longest the filter waits for Esc's release

QString joinLabel(const QVariant &labelPath)
{
    return labelPath.toStringList().join(QStringLiteral(" ") + QChar(0x203A) + QStringLiteral(" "));
}

// Topmost first: the reverse of the paint order (z, then the order of the children).
QList<QQuickItem *> topmostFirst(const QQuickItem *item)
{
    QList<QQuickItem *> kids = item->childItems();
    std::stable_sort(kids.begin(), kids.end(),
                     [](const QQuickItem *a, const QQuickItem *b) { return a->z() < b->z(); });
    std::reverse(kids.begin(), kids.end());
    return kids;
}

// The deepest visible item at `scenePos` with a non-zero size, enabled or not. An item at opacity
// 0 counts as hidden, with what is in it, and so do `skip` and what is in it, and Point and note's
// own layers (an item with `notePickThrough: true`, such as the note markers' layer over a whole
// window) and what is in them, so the part under them is picked. Qt Quick Controls' popup layer
// (QQuickOverlay, full-window, on top while a popup is open) is only a container: a point on none
// of its popups goes on to the parts below.
QQuickItem *deepestAt(QQuickItem *item, const QPointF &scenePos, const QQuickItem *skip)
{
    if (!item->isVisible() || item->opacity() <= 0 || item == skip
        || item->property("notePickThrough").toBool())
        return nullptr;
    const QPointF p = item->mapFromScene(scenePos);
    const bool inside = item->width() > 0 && item->height() > 0 && p.x() >= 0 && p.y() >= 0
                        && p.x() < item->width() && p.y() < item->height();
    if (item->clip() && !inside)
        return nullptr;
    for (QQuickItem *child : topmostFirst(item)) {
        if (QQuickItem *hit = deepestAt(child, scenePos, skip))
            return hit;
    }
    if (item->inherits("QQuickOverlay"))
        return nullptr;
    return inside ? item : nullptr;
}

// A rect in device pixels ({x, y, width, height}) clipped to `window`'s device-pixel bounds, its
// grabbed picture's: a part partly off the window, and a drag past the window's edge, crop only
// the window's own pixels. Empty (width or height 0) when none of it is in the window. Only the
// window clips: a part half scrolled out of a clipping list inside the window keeps its full rect.
QVariantMap clippedToWindow(const QVariantMap &rect, const QQuickWindow *window)
{
    if (!window)
        return rect;
    const qreal dpr = window->devicePixelRatio();
    const int right = qRound(window->width() * dpr);
    const int bottom = qRound(window->height() * dpr);
    const int x = rect.value(QStringLiteral("x")).toInt();
    const int y = rect.value(QStringLiteral("y")).toInt();
    const int left = qBound(0, x, right);
    const int top = qBound(0, y, bottom);
    const int r = qBound(left, x + rect.value(QStringLiteral("width")).toInt(), right);
    const int b = qBound(top, y + rect.value(QStringLiteral("height")).toInt(), bottom);
    return {{QStringLiteral("x"), left},
            {QStringLiteral("y"), top},
            {QStringLiteral("width"), r - left},
            {QStringLiteral("height"), b - top}};
}

// describeItem, with its rect clipped to the item's window.
QVariantMap describeClipped(QQuickItem *item)
{
    QVariantMap d = notesource::describeItem(item);
    if (item && d.contains(QStringLiteral("rect")))
        d.insert(QStringLiteral("rect"), clippedToWindow(d.value(QStringLiteral("rect")).toMap(), item->window()));
    return d;
}

QVariantMap regionPick(QQuickWindow *window, const QRectF &sceneRect)
{
    const QVariantMap content = notesource::describeItem(window->contentItem());
    return {{QStringLiteral("labelPath"), content.value(QStringLiteral("labelPath"))},
            {QStringLiteral("qmlType"), QStringLiteral("Region")},
            {QStringLiteral("objectName"), QString()},
            {QStringLiteral("noteName"), QString()},
            {QStringLiteral("source"), QVariant::fromValue(nullptr)},
            {QStringLiteral("chain"), QVariantList()},
            {QStringLiteral("rect"),
             clippedToWindow(notesource::deviceRect(sceneRect, window->devicePixelRatio()), window)},
            {QStringLiteral("windowId"), notesource::windowId(window)},
            {QStringLiteral("visibleText"), QString()},
            {QStringLiteral("props"), QVariantMap()}};
}

// Cancels every grab of a press held now (a press from before picking): the grabbing items and
// pointer handlers (a MouseArea, a TapHandler) get a cancel, so the press ends with no click or
// tap. Qt Quick delivers a release to its handlers directly, past any event filter, so letting the
// release reach only the window isn't enough for a TapHandler.
void cancelHeldGrabs()
{
    for (const QInputDevice *device : QInputDevice::devices()) {
        const auto *pointing = qobject_cast<const QPointingDevice *>(device);
        if (!pointing)
            continue;
        auto *d = QPointingDevicePrivate::get(const_cast<QPointingDevice *>(pointing));
        QList<QPointer<QObject>> grabbers;
        for (const QPointingDevicePrivate::EventPointData &point : d->activePoints.values()) {
            grabbers.append(point.exclusiveGrabber);
            grabbers.append(point.passiveGrabbers);
        }
        for (const QPointer<QObject> &grabber : grabbers) {
            if (grabber)
                d->removeGrabber(grabber, true);
        }
    }
}

// Input the picker takes; every other event passes.
bool isInput(QEvent::Type type)
{
    switch (type) {
    case QEvent::MouseButtonPress:
    case QEvent::MouseButtonRelease:
    case QEvent::MouseButtonDblClick:
    case QEvent::MouseMove:
    case QEvent::Wheel:
    case QEvent::KeyPress:
    case QEvent::KeyRelease:
    case QEvent::ShortcutOverride:
    case QEvent::Shortcut:
    case QEvent::InputMethod:
    case QEvent::TouchBegin:
    case QEvent::TouchUpdate:
    case QEvent::TouchEnd:
    case QEvent::TouchCancel:
    case QEvent::TabletPress:
    case QEvent::TabletMove:
    case QEvent::TabletRelease:
    case QEvent::HoverEnter:
    case QEvent::HoverMove:
    case QEvent::HoverLeave:
    case QEvent::Enter:
    case QEvent::Leave:
    case QEvent::ContextMenu:
    case QEvent::NativeGesture:
        return true;
    default:
        return false;
    }
}

} // namespace

// The label: the label path in the theme's background colour on the accent.
class PickerLabel : public QQuickPaintedItem
{
public:
    explicit PickerLabel(QQuickItem *parent)
        : QQuickPaintedItem(parent)
    {
    }

    void setText(const QString &text)
    {
        if (text == m_text)
            return;
        m_text = text;
        const QFontMetricsF fm(QGuiApplication::font());
        setSize(QSizeF(qCeil(fm.horizontalAdvance(m_text) + 2 * kLabelPad),
                       qCeil(fm.height() + 2 * kLabelPad)));
        update();
    }

    void paint(QPainter *painter) override
    {
        painter->fillRect(QRectF(0, 0, width(), height()), QColor::fromRgba(kAccent));
        painter->setPen(QColor::fromRgba(kLabelText));
        painter->setFont(QGuiApplication::font());
        painter->drawText(QRectF(kLabelPad, kLabelPad, width() - 2 * kLabelPad, height() - 2 * kLabelPad),
                          Qt::AlignLeft | Qt::AlignVCenter, m_text);
    }

private:
    QString m_text;
};

// The overlay: an accent outline just inside its own rectangle, which is the outlined part's,
// and the label above it (below when there is no room above, inside when there is none below).
class PickerOverlay : public QQuickItem
{
    Q_OBJECT
    Q_PROPERTY(QString label READ label NOTIFY labelChanged)

public:
    explicit PickerOverlay(QQuickItem *parent)
        : QQuickItem(parent)
        , m_label(new PickerLabel(this))
    {
        setObjectName(QStringLiteral("lilNotePickerOverlay"));
        setFlag(ItemHasContents);
    }

    QString label() const { return m_text; }

    void place(const QRectF &rect, const QString &text)
    {
        setPosition(rect.topLeft());
        setSize(rect.size());
        if (text != m_text) {
            m_text = text;
            m_label->setText(text);
            emit labelChanged();
        }
        const qreal room = parentItem() ? parentItem()->height() : 0;
        const qreal h = m_label->height();
        if (rect.top() - h >= 0)
            m_label->setPosition(QPointF(0, -h));
        else if (rect.bottom() + h <= room)
            m_label->setPosition(QPointF(0, rect.height()));
        else
            m_label->setPosition(QPointF(0, 0));
        update();
    }

signals:
    void labelChanged();

protected:
    QSGNode *updatePaintNode(QSGNode *old, UpdatePaintNodeData *) override
    {
        QSGNode *root = old;
        if (!root) {
            root = new QSGNode;
            for (int i = 0; i < 4; ++i) {
                QSGRectangleNode *edge = window()->createRectangleNode();
                edge->setColor(QColor::fromRgba(kAccent));
                root->appendChildNode(edge);
            }
        }
        const qreal w = width();
        const qreal h = height();
        const qreal t = qMin(kOutline, qMin(w, h) / 2);
        const QRectF edges[4] = {QRectF(0, 0, w, t), QRectF(0, h - t, w, t),
                                 QRectF(0, t, t, h - 2 * t), QRectF(w - t, t, t, h - 2 * t)};
        int i = 0;
        for (QSGNode *n = root->firstChild(); n; n = n->nextSibling())
            static_cast<QSGRectangleNode *>(n)->setRect(edges[i++]);
        return root;
    }

private:
    PickerLabel *m_label;
    QString m_text;
};

NotePicker::NotePicker(QObject *parent)
    : QObject(parent)
{
    m_guardTimer.setSingleShot(true);
    connect(&m_guardTimer, &QTimer::timeout, this, [this] {
        m_guardExpired = true;
        // A press held past the interval keeps the guard until its release.
        if (!m_swallowRelease)
            endGuard();
    });
}

NotePicker *NotePicker::instance()
{
    static QPointer<NotePicker> picker;
    if (!picker) {
        picker = new NotePicker(QCoreApplication::instance());
        QQmlEngine::setObjectOwnership(picker, QQmlEngine::CppOwnership);
    }
    return picker;
}

void NotePicker::start()
{
    if (m_active)
        return;
    if (m_guarding)
        endGuard();
    clear();
    m_active = true;
    cancelHeldGrabs();
    // One hover-leave for each window before the filter takes over, so what the cursor hovers
    // now (a ToolTip shown on hover, a highlight) lets go instead of staying for the session.
    for (QWindow *window : QGuiApplication::topLevelWindows()) {
        if (qobject_cast<QQuickWindow *>(window) && window->isVisible()) {
            QEvent leave(QEvent::Leave);
            QCoreApplication::sendEvent(window, &leave);
        }
    }
    QCoreApplication::instance()->installEventFilter(this);
    emit activeChanged();
}

void NotePicker::stop()
{
    if (m_active)
        end();
    else if (m_guarding)
        endGuard();
}

void NotePicker::clear()
{
    if (m_picks.isEmpty())
        return;
    m_picks.clear();
    emit picksChanged();
}

void NotePicker::endGuard()
{
    m_guardTimer.stop();
    m_guarding = false;
    m_guard = NoGuard;
    m_swallowRelease = false;
    QCoreApplication::instance()->removeEventFilter(this);
}

void NotePicker::end(Guard guard)
{
    if (guard != NoGuard) {
        m_guarding = true;
        m_guard = guard;
        m_guardExpired = false;
        m_swallowRelease = false;
        m_guardTimer.start(guard == DoubleClickGuard
                               ? QGuiApplication::styleHints()->mouseDoubleClickInterval()
                               : kEscReleaseWaitMs);
    } else {
        QCoreApplication::instance()->removeEventFilter(this);
    }
    removeOverlay();
    m_pressed = false;
    m_pressWindow = nullptr;
    m_inner.clear();
    m_wheel = 0;
    setRectMode(false);
    setHoverItem(nullptr);
    m_active = false;
    emit activeChanged();
}

void NotePicker::outward()
{
    if (!m_active || !m_hoverItem)
        return;
    QQuickItem *parent = m_hoverItem->parentItem();
    while (parent && (parent->width() <= 0 || parent->height() <= 0))
        parent = parent->parentItem();
    if (!parent)
        return;
    QList<QPointer<QQuickItem>> inner = m_inner;
    inner.append(m_hoverItem);
    setHoverItem(parent);
    m_inner = inner;
}

void NotePicker::inward()
{
    if (!m_active)
        return;
    while (!m_inner.isEmpty()) {
        QPointer<QQuickItem> item = m_inner.takeLast();
        if (item) {
            QList<QPointer<QQuickItem>> inner = m_inner;
            setHoverItem(item);
            m_inner = inner;
            return;
        }
    }
}

void NotePicker::setHoverItem(QQuickItem *item)
{
    m_inner.clear();
    m_wheel = 0;
    if (item == m_hoverItem && (item || m_hovered.isEmpty()))
        return;
    disconnect(m_hoverGone);
    m_hoverItem = item;
    m_hovered = describeClipped(item);
    // A hovered part that is destroyed (a live list's delegate, a Loader's item) takes its
    // outline and `hovered` with it.
    if (item)
        m_hoverGone = connect(item, &QObject::destroyed, this, [this] { setHoverItem(nullptr); });
    if (item && !m_rectMode)
        showOverlay(item->window(), item->mapRectToScene(QRectF(0, 0, item->width(), item->height())),
                    joinLabel(m_hovered.value(QStringLiteral("labelPath"))));
    else if (!item)
        removeOverlay();
    emit hoveredChanged();
}

void NotePicker::setRectMode(bool on)
{
    if (on == m_rectMode)
        return;
    m_rectMode = on;
    emit rectModeChanged();
}

void NotePicker::showOverlay(QQuickWindow *window, const QRectF &sceneRect, const QString &label)
{
    if (!window)
        return;
    QQuickItem *content = window->contentItem();
    if (m_overlay && m_overlay->parentItem() != content)
        removeOverlay();
    if (!m_overlay)
        m_overlay = new PickerOverlay(content);
    // On top of the window's other items.
    qreal top = 0;
    for (const QQuickItem *child : content->childItems()) {
        if (child != m_overlay)
            top = qMax(top, child->z());
    }
    m_overlay->setZ(top + 1);
    m_overlay->place(content->mapRectFromScene(sceneRect), label);
}

void NotePicker::removeOverlay()
{
    if (!m_overlay)
        return;
    m_overlay->setParentItem(nullptr);
    m_overlay->deleteLater();
    m_overlay = nullptr;
}

void NotePicker::addPick(const QVariantMap &pick, bool keepPicking)
{
    m_picks.append(pick);
    emit picksChanged();
    emit picked(pick);
    if (!keepPicking && m_active) {
        end(DoubleClickGuard);
        emit finished(m_picks);
    }
}

void NotePicker::mouseMoved(QQuickWindow *window, QPointF pos)
{
    if (m_pressed) {
        if (window != m_pressWindow)
            return;
        const QPointF d = pos - m_pressPos;
        if (!m_rectMode && qSqrt(d.x() * d.x() + d.y() * d.y()) <= kDragDistance)
            return;
        setRectMode(true);
        const QVariantMap content = notesource::describeItem(window->contentItem());
        showOverlay(window, QRectF(m_pressPos, pos).normalized(),
                    joinLabel(content.value(QStringLiteral("labelPath"))));
        return;
    }
    // Hidden windows (KDDockWidgets' 1 x 1 drop indicators) are never picked.
    if (!window->isVisible())
        return;
    setHoverItem(deepestAt(window->contentItem(), pos, m_overlay));
}

void NotePicker::mousePressed(QQuickWindow *window, QPointF pos)
{
    if (!window->isVisible())
        return;
    // Nothing hovered (the part went away, and a real mouse that hasn't moved sends no move):
    // hover at the press first.
    if (!m_hoverItem)
        setHoverItem(deepestAt(window->contentItem(), pos, m_overlay));
    m_pressed = true;
    m_pressWindow = window;
    m_pressPos = pos;
}

void NotePicker::mouseReleased(QPointF pos, bool shift)
{
    if (!m_pressed)
        return;
    m_pressed = false;
    QQuickWindow *pressWindow = m_pressWindow;
    m_pressWindow = nullptr;
    if (m_rectMode) {
        setRectMode(false);
        if (!pressWindow)
            return;
        const QVariantMap region = regionPick(pressWindow, QRectF(m_pressPos, pos).normalized());
        // Back to the hovered part's outline.
        if (m_hoverItem)
            showOverlay(m_hoverItem->window(),
                        m_hoverItem->mapRectToScene(QRectF(0, 0, m_hoverItem->width(), m_hoverItem->height())),
                        joinLabel(m_hovered.value(QStringLiteral("labelPath"))));
        else
            removeOverlay();
        addPick(region, shift);
        return;
    }
    if (m_hoverItem) {
        addPick(describeClipped(m_hoverItem), shift);
    } else if (!shift) {
        // A plain click on nothing still finishes.
        end(DoubleClickGuard);
        emit finished(m_picks);
    }
}

void NotePicker::keyPressed(int key, Qt::KeyboardModifiers modifiers)
{
    if (key == Qt::Key_Escape) {
        end(EscReleaseGuard);
        clear();
        emit cancelled();
    } else if (key == Qt::Key_Up && (modifiers & Qt::AltModifier)) {
        outward();
    } else if (key == Qt::Key_Down && (modifiers & Qt::AltModifier)) {
        inward();
    }
}

bool NotePicker::guardFilter(QObject *watched, QEvent *event)
{
    if (!qobject_cast<QQuickWindow *>(watched) && !qobject_cast<QQuickItem *>(watched))
        return false;
    if (m_guard == EscReleaseGuard) {
        const QEvent::Type type = event->type();
        if ((type != QEvent::KeyPress && type != QEvent::KeyRelease && type != QEvent::ShortcutOverride)
            || static_cast<QKeyEvent *>(event)->key() != Qt::Key_Escape)
            return false;
        if (type == QEvent::ShortcutOverride)
            event->accept();
        else if (type == QEvent::KeyRelease && !static_cast<QKeyEvent *>(event)->isAutoRepeat())
            endGuard();
        return true;
    }
    switch (event->type()) {
    case QEvent::MouseButtonPress:
    case QEvent::MouseButtonDblClick:
        m_swallowRelease = true;
        return true;
    case QEvent::MouseButtonRelease:
        if (!m_swallowRelease)
            return false;
        m_swallowRelease = false;
        if (m_guardExpired)
            endGuard();
        return true;
    default:
        return false;
    }
}

bool NotePicker::eventFilter(QObject *watched, QEvent *event)
{
    if (!m_active)
        return m_guarding && guardFilter(watched, event);
    if (!isInput(event->type()))
        return false;
    auto *window = qobject_cast<QQuickWindow *>(watched);
    if (!window && !qobject_cast<QQuickItem *>(watched))
        return false;
    if (window) {
        // The release of a press the picker didn't see (made before start()) goes to the window,
        // which ends its grab; its delivery to the item is swallowed below, so the item's press
        // ends canceled, not as a click.
        if (event->type() == QEvent::MouseButtonRelease && !m_pressed
            && static_cast<QMouseEvent *>(event)->button() == Qt::LeftButton)
            return false;
        switch (event->type()) {
        case QEvent::MouseMove:
            mouseMoved(window, static_cast<QMouseEvent *>(event)->scenePosition());
            break;
        case QEvent::MouseButtonPress: {
            auto *me = static_cast<QMouseEvent *>(event);
            if (me->button() == Qt::LeftButton)
                mousePressed(window, me->scenePosition());
            break;
        }
        case QEvent::MouseButtonRelease: {
            auto *me = static_cast<QMouseEvent *>(event);
            if (me->button() == Qt::LeftButton)
                mouseReleased(me->scenePosition(), me->modifiers() & Qt::ShiftModifier);
            break;
        }
        case QEvent::Wheel: {
            // Up moves out, down back in, a notch a step.
            m_wheel += static_cast<QWheelEvent *>(event)->angleDelta().y();
            const int steps = m_wheel / kWheelStep;
            const int left = m_wheel - steps * kWheelStep;
            for (int i = 0; i < steps; ++i)
                outward();
            for (int i = 0; i > steps; --i)
                inward();
            m_wheel = left;
            break;
        }
        case QEvent::KeyPress: {
            auto *ke = static_cast<QKeyEvent *>(event);
            keyPressed(ke->key(), ke->modifiers());
            break;
        }
        default:
            break;
        }
    }
    // A shortcut override the picker accepts: the key is the focus object's, so no shortcut of
    // the app fires, and the key press that follows comes here too.
    if (event->type() == QEvent::ShortcutOverride)
        event->accept();
    return true;
}

#include "NotePicker.moc"
