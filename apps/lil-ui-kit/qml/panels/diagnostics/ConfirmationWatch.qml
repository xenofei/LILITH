// Watches the confirmations a Diagnostics button asked for (`ids`) and says when each ends
// (`ended(id, state)`: approved, denied, expired or cancelled), from the `confirmations` topic,
// as the cap prompt does. After a snapshot or a resync it lists the pending ones again: one
// that isn't there any more has ended, its state not known ("").
import QtQuick
import Lilith.Core

QtObject {
    id: root

    required property var core
    // The confirmation ids waited for.
    property var ids: []

    signal ended(string id, string state)

    function watch(id) {
        if (ids.indexOf(id) < 0)
            ids = ids.concat([id])
    }

    function _end(id, state) {
        if (ids.indexOf(id) < 0)
            return
        ids = ids.filter(i => i !== id)
        ended(id, state)
    }

    Component.onCompleted: {
        CoreCall.subscribe(core, "confirmations", root, (kind, seq, data) => {
            if (kind === "event" && data && data.confirmation && data.confirmation.state !== "pending") {
                root._end(String(data.confirmation.id), String(data.confirmation.state))
            } else if ((kind === "resync_required" || kind === "snapshot") && root.ids.length > 0) {
                CoreCall.appCall(core, "app/confirmations.list", {state: "pending", limit: 500}, {
                    owner: root,
                    ok: result => {
                        const pending = (result.confirmations || []).map(v => String(v.id))
                        for (const id of root.ids.slice()) {
                            if (pending.indexOf(id) < 0)
                                root._end(id, "")
                        }
                    }
                })
            }
        })
    }
}
