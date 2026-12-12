.pragma library
// A ListModel of rounds (`{round, run_id}`) made like `list` in place: rows of runs no longer
// listed removed, new runs inserted, round numbers set. A row that stays keeps its delegate (and
// so its cells, its check box, its keyboard). Used by RoundGrid's rounds and SignoffBar's keep
// boxes.
function sync(model, list) {
    var ids = list.map(function (r) { return r.run_id })
    for (var i = 0; i < list.length; ++i) {
        while (i < model.count && ids.indexOf(model.get(i).run_id) < 0)
            model.remove(i)
        if (i < model.count && model.get(i).run_id === list[i].run_id) {
            if (model.get(i).round !== list[i].round)
                model.setProperty(i, "round", list[i].round)
            continue
        }
        for (var k = i + 1; k < model.count; ++k) {
            if (model.get(k).run_id === list[i].run_id) {
                model.remove(k)
                break
            }
        }
        model.insert(i, {round: list[i].round, run_id: list[i].run_id})
    }
    while (model.count > list.length)
        model.remove(list.length)
}
