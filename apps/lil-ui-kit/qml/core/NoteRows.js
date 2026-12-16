// The notes a list shows, kept in a ListModel by note id (branch audit F-2): the Inspector's Notes
// rows and the note pins. A re-read makes the model like the notes in place: a note gone is removed,
// a new one inserted, one that moved is moved, and only a note whose values changed is set again.
// A row that stays keeps its delegate, so only the changed notes are drawn again.
// Each row is {noteId, json}: the note's id, and the note as JSON (a delegate parses it).
.pragma library

function sync(model, notes) {
    const want = notes.map(n => ({noteId: String(n.id), json: JSON.stringify(n)}))
    const wanted = Object.create(null)
    for (const w of want)
        wanted[w.noteId] = true
    for (let i = model.count - 1; i >= 0; --i) {
        if (wanted[model.get(i).noteId] !== true)
            model.remove(i)
    }
    for (let i = 0; i < want.length; ++i) {
        let at = -1
        for (let j = i; j < model.count && at < 0; ++j) {
            if (model.get(j).noteId === want[i].noteId)
                at = j
        }
        if (at < 0) {
            model.insert(i, want[i])
            continue
        }
        if (at !== i)
            model.move(at, i, 1)
        if (model.get(i).json !== want[i].json)
            model.setProperty(i, "json", want[i].json)
    }
    // Rows past the answer's (an id an earlier answer repeated, review L-2) go too.
    if (model.count > want.length)
        model.remove(want.length, model.count - want.length)
}
