// What the Generate panel sends and the values it may send, decided from values alone (plan FP;
// Appendix H "Picture tools"): the sizes a model takes, the seeds, and `image.generate`'s arguments.
.pragma library

// The largest seed the core takes: what a JavaScript number holds exactly, 2^53 - 1.
const MAX_SEED = Number.MAX_SAFE_INTEGER
const MAX_COUNT = 8

// The side nearest to `n` that `profile` (a row of `image.profiles`) takes.
function nearestSide(n, profile) {
    const m = Math.max(1, Number(profile.multiple) || 1)
    const least = Math.ceil(profile.min_side / m) * m
    const most = Math.floor(profile.max_side / m) * m
    return Math.max(least, Math.min(most, Math.round(n / m) * m))
}

// The one of `sizes` ([width, height] each) whose shape, width to height, is nearest to that of
// `width` x `height`; the first of several. Undefined when there are none.
function nearestShape(width, height, sizes) {
    // As logarithms, so that twice as wide is as far away as twice as high.
    const off = ([w, h]) => Math.abs(Math.log(w / h) - Math.log(width / height))
    return sizes.length > 0 ? sizes.reduce((best, size) => off(size) < off(best) ? size : best) : undefined
}

// "Portrait 832 × 1216".
function sizeName(width, height) {
    return (width === height ? "Square " : width < height ? "Portrait " : "Landscape ") + width + " × " + height
}

// The seed `text` spells, or null when it spells none the core takes.
function seedOf(text) {
    const digits = String(text).trim()
    if (!/^\d+$/.test(digits))
        return null
    const seed = Number(digits)
    return seed <= MAX_SEED ? seed : null
}

// `image.generate`'s arguments for the panel's `fields`: {prompt, negative, width, height, seedMode,
// seed, count}. `profile` is the model's row; `project` is "" for the core's default one; `into`, the
// asset {project, asset_id} the pictures are a new round of, or null for a new asset.
function request(fields, profile, project, into) {
    const args = {prompt: fields.prompt, width: fields.width, height: fields.height,
                  seed_mode: fields.seedMode, batch_count: fields.count, profile: profile.id}
    if (profile.uses_negative && fields.negative.trim() !== "")
        args.negative = fields.negative
    if (fields.seedMode === "fixed")
        args.seed = fields.seed
    if (into) {
        args.project = into.project
        args.asset_id = into.asset_id
    } else if (project !== "") {
        args.project = project
    }
    return args
}

// Which picture of a request the node `node` draws, from 1: the hundreds of its id. 0 for the parts
// that every picture shares, and for no node.
function pictureOf(node) {
    const id = parseInt(node, 10)
    return id >= 100 ? Math.floor(id / 100) : 0
}
