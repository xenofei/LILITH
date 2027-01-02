// What Review decides from values alone, with nothing of the panel (ReviewPanel, CompareView): what
// an asset's ref is, a take's line, the place a mark writes, and when a hold ends.
.pragma library

// `lil://<workspace>/<project>/<asset_id>`, with or without `@<version>` and `#…`.
function isAssetRef(ref) {
    return /^lil:\/\/[^\/@#]+\/[^\/@#]+\/[^\/@#]+(@[^\/#]*)?(#.*)?$/.test(ref)
}

// `ref` without its version and what follows a `#`: which asset it names.
function assetKey(ref) {
    return String(ref || "").replace(/[@#].*$/, "")
}

// A take's line, in the Loupe's words ("Round 2, take 3 of 4 · picked · rated 4 of 5").
function takeLine(t) {
    return t ? "Round " + t.round + ", take " + t.take + " of " + t.count + " · "
               + (t.flag === "pick" ? "picked" : t.flag === "reject" ? "rejected" : "not flagged") + " · "
               + (t.rating > 0 ? "rated " + t.rating + " of 5" : "not rated")
             : ""
}

// The place a mark writes: "label", or "<run_id>#<take>#flag" / "#rating".
function placeOf(m) {
    return "label" in m ? "label" : m.run_id + "#" + m.take + ("flag" in m ? "#flag" : "#rating")
}

// A good `updated()` for a hold (ReviewPanel's header): "end" when it ends, "again" when the
// panel asked and asks once more, "" when it waits on.
// The second ask relies on the detail: an `updated()` after the first ask comes from a read's
// answer (the bridge clears its read before telling, so the `reload()` here starts a new one)
// or from a snapshot, and the detail delivers no snapshot of an older read once a newer read
// was asked (a snapshot comes only after a subscribe, which a new read or a reconnect brings).
// If the bridge ever changes that, an older read still out could take the second step and the
// hold end one read early.
function holdStep(shows, ask) {
    if (shows || ask === 2)
        return "end"
    return ask === 1 ? "again" : ""
}
