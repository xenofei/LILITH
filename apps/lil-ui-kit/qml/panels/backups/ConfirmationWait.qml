// The confirmation a call of the Backups panel waits for (`awaited`, its id, "" for none): from the
// call's `pending` (`start`) until the `confirmations` topic says it was answered, expired or
// cancelled, or the call settles (`end`). A `snapshot` or `resync_required` on that topic (events
// may have been missed) reads the confirmation again (`app/confirmation.get`): the wait ends only
// when it answers a state other than `pending`; any error, `confirm.unknown` included, keeps it (as
// the app's Core keeps waiting on an unknown one).
import QtQuick
import Lilith.UiKit

QtObject {
    id: root

    required property var core
    property string awaited: ""
    property var _subscription: null

    // Waits for confirmation `id`.
    function start(id) {
        awaited = id
        if (!_subscription)
            _subscription = CoreCall.subscribe(core, "confirmations", root, (kind, seq, data) => {
                if (kind === "snapshot" || kind === "resync_required") {
                    root._read()
                    return
                }
                const c = kind === "event" && data ? data.confirmation : null
                if (c && c.id === root.awaited && data.kind !== "pending")
                    root.end()
            })
    }

    // Whether the confirmation waited for is still pending, read again.
    function _read() {
        const id = awaited
        if (id === "")
            return
        CoreCall.appCall(core, "app/confirmation.get", {confirmation_id: id}, {
            owner: root,
            ok: r => {
                const state = r && r.confirmation ? r.confirmation.state : undefined
                if (id === root.awaited && typeof state === "string" && state !== "pending")
                    root.end()
            }
        })
    }

    function end() {
        awaited = ""
        if (_subscription) {
            _subscription.unsubscribe()
            _subscription = null
        }
    }
}
