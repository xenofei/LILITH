// Which workspace and which asset a ref is of (ARCH-030): a call names `{project, asset_id}`, never a
// workspace, and goes to the workspace `Core.workspace` shows, so a panel writes for a ref only
// when the ref is of that workspace. A ref is `lil://<workspace>/<project>/<asset_id>`, with or
// without `@<version>` and `#…`, or the legacy `ww://` spelling; anything else (an Inbox row's
// import id) names no workspace.
.pragma library

// The workspace id `ref` names, or "" when it names none.
function workspaceOf(ref) {
    const m = /^(?:lil|ww):\/\/([^\/@#]+)\//.exec(String(ref || ""))
    return m ? m[1] : ""
}

// {project, asset_id} of the asset `ref` names, or null when it names none.
function assetOf(ref) {
    const m = /^(?:lil|ww):\/\/[^\/@#]+\/([^\/@#]+)\/([^\/@#]+)/.exec(String(ref || ""))
    return m ? {project: m[1], asset_id: m[2]} : null
}

// Whether `ref` may be written in the workspace `id` (the id shown, "" for none): true when it
// names no workspace or names `id`; false when it names another, and when it names one while none
// is shown.
function ofWorkspace(ref, id) {
    const named = workspaceOf(ref)
    return named === "" || named === String(id || "")
}
