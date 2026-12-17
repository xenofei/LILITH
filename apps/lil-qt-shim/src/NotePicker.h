#pragma once
// NotePicker (plan 4e, Task 6; QA-091): Point and note's picker, LilShim.picker. One per process.
//
// While active it installs one event filter on the application, and only then. The filter takes
// every mouse, wheel, key, touch, tablet and hover event of every QQuickWindow and its items, so
// none reaches the app; window-system events (expose, resize, close) pass through.
//   - A mouse move in a visible window hovers the deepest visible item under the cursor with a
//     non-zero size, enabled or not, skipping the overlay and Point and note's own layers (an
//     item that declares `property bool notePickThrough: true`, and what is in it: the note
//     markers); hover is recomputed on moves only.
//   - Wheel up or Alt+Up moves `hovered` out to its parent (outward), wheel down or Alt+Down back
//     in (inward).
//   - A click picks the hovered item (describeItem); a drag of more than 6 logical pixels picks
//     the dragged rectangle, a `Region`. With Shift the picker stays active; without, it finishes.
//   - Esc cancels: `picks` is cleared.
// The overlay (an accent outline and a label with the label path) is an item in the hovered
// window's contentItem, on top of the others; it moves with the hover and is removed on stop,
// cancel and finish, and with its window.
//
//   active     whether picking.
//   hovered    describeItem of the hovered item; an empty map for none.
//   picks      describeItem of each picked item, or a Region pick: {labelPath (the window's),
//              qmlType: "Region", objectName: "", noteName: "", source: null, chain: [],
//              rect (the drag rectangle in device pixels, relative to the window, rounded
//              outward), windowId, visibleText: "", props: {}}.
//              In `hovered` and `picks` the rect is clipped to the window's device-pixel bounds
//              (the grabbed picture's), so a crop at it takes only what the window shows.
//   rectMode   true while a drag is past 6 logical pixels, until it is released.
//   start()    begins with no picks; does nothing while active.
//   stop()     ends without finished.
//   outward(), inward(), clear() (the picks).
//   picked(pick) for each pick; finished(picks) on a plain click or drag; cancelled() on Esc.
// After a finish the filter stays for the platform's double-click interval and swallows mouse
// presses (with their double-clicks and releases), so the second click of a double-click doesn't
// land on the app; then it goes. After Esc it stays until Esc's release (at most a second) and
// swallows only Esc. start() or stop() ends either guard at once.
// A press held when start() is called ends canceled: start() cancels its grabs (the item or
// pointer handler that took it gets a cancel, not a click or tap), and its release goes to the
// window only, not on to the window's items.

#include <QObject>
#include <QPointF>
#include <QPointer>
#include <QTimer>
#include <QVariantList>
#include <QVariantMap>
#include <QtQml/qqmlregistration.h>

class QQuickItem;
class QQuickWindow;
class PickerOverlay;

class NotePicker : public QObject
{
    Q_OBJECT
    QML_ANONYMOUS
    Q_PROPERTY(bool active READ active NOTIFY activeChanged)
    Q_PROPERTY(QVariantMap hovered READ hovered NOTIFY hoveredChanged)
    Q_PROPERTY(QVariantList picks READ picks NOTIFY picksChanged)
    Q_PROPERTY(bool rectMode READ rectMode NOTIFY rectModeChanged)

public:
    static NotePicker *instance();

    bool active() const { return m_active; }
    QVariantMap hovered() const { return m_hovered; }
    QVariantList picks() const { return m_picks; }
    bool rectMode() const { return m_rectMode; }

    Q_INVOKABLE void start();
    Q_INVOKABLE void stop();
    Q_INVOKABLE void outward();
    Q_INVOKABLE void inward();
    Q_INVOKABLE void clear();

signals:
    void activeChanged();
    void hoveredChanged();
    void picksChanged();
    void rectModeChanged();
    void picked(const QVariantMap &pick);
    void finished(const QVariantList &picks);
    void cancelled();

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    explicit NotePicker(QObject *parent);

    // What the filter still swallows after picking ends.
    enum Guard { NoGuard, DoubleClickGuard, EscReleaseGuard };
    // Ends picking; with a guard the filter stays for it.
    void end(Guard guard = NoGuard);
    bool guardFilter(QObject *watched, QEvent *event);
    void endGuard();
    void mouseMoved(QQuickWindow *window, QPointF pos);
    void mousePressed(QQuickWindow *window, QPointF pos);
    void mouseReleased(QPointF pos, bool shift);
    void keyPressed(int key, Qt::KeyboardModifiers modifiers);
    void setHoverItem(QQuickItem *item);
    void setRectMode(bool on);
    void addPick(const QVariantMap &pick, bool keepPicking);
    void showOverlay(QQuickWindow *window, const QRectF &sceneRect, const QString &label);
    void removeOverlay();

    bool m_active = false;
    bool m_rectMode = false;
    QVariantMap m_hovered;
    QVariantList m_picks;
    QPointer<QQuickItem> m_hoverItem;
    QMetaObject::Connection m_hoverGone;
    // The items outward() left, innermost first, for inward().
    QList<QPointer<QQuickItem>> m_inner;
    QPointer<QQuickWindow> m_pressWindow;
    QPointF m_pressPos;
    bool m_pressed = false;
    // Wheel turns not yet a whole notch (angleDelta's 120).
    int m_wheel = 0;
    QPointer<PickerOverlay> m_overlay;
    // The double-click guard after a finish.
    QTimer m_guardTimer;
    bool m_guarding = false;
    Guard m_guard = NoGuard;
    bool m_guardExpired = false;
    bool m_swallowRelease = false;
};
