// File URLs as paths: what a native file or folder dialog picks.
.pragma library

// `file:///D:/x` is `D:/x`, `file://server/share/x` is `//server/share/x`, each percent-decoded;
// no address is "", and any other text stays as it is.
function localPath(url) {
    const s = String(url || "")
    if (s.startsWith("file:///"))
        return decodeURIComponent(s.slice(8))
    if (s.startsWith("file://"))
        return "//" + decodeURIComponent(s.slice(7))
    return s
}
