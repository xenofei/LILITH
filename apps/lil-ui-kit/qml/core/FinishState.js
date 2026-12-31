// Whether a draft of a model can be finished (`image.finish`), for the buttons "Finish this one" of
// Review and the Generate panel: decided from `image.profiles`' rows alone.
.pragma library

// {shown, on, why, check} for a draft of the model `id`. `profiles` is null while they aren't read yet: the
// button is there and off, with nothing to say. A model that has no finish, or isn't there any more,
// has no button. `why` is the core's sentence, which names each missing file, its size and its folder.
// `check`: its files are checked before it finishes its first picture.
function of(profiles, id) {
    if (!profiles)
        return {shown: true, on: false, why: "", check: false}
    const profile = profiles.find(p => p.id === id)
    const finish = profile ? profile.finish : null
    if (!finish)
        return {shown: false, on: false, why: "", check: false}
    const on = finish.state === "installed" || finish.state === "unchecked"
    return {shown: true, on: on, why: on ? "" : String(finish.why || ""), check: finish.state === "unchecked"}
}
