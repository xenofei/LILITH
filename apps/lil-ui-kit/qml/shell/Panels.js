// The panels of the image app (ARCH-010, APP-008), in F6 order. Each entry:
//   id      the dock's unique name in the layout file (never renamed: a saved layout names it)
//   title   the title bar's and tab's text, and the panel's accessible name
//   source  the panel's QML file, relative to this file. Plan 4c's four are placeholders at their
//           final paths, which Tasks 14, 18, 21 and 26 replace with the panels
//   area    where the Default layout docks it: "centre", "right" or "bottom" (tabbed with the
//           others there, the first one in front unless another is `front`), or "" for a panel the
//           Default layout leaves closed. A panel a restored layout doesn't know (P4c-R17) is
//           docked there too
//   action  its shortcut's action in the shortcut map (lil_qt::shortcuts), or "" for none
//   front   (optional) true: its area's front tab in the Default layout, and when a restore docks
//           it there
//   wantsStateDir  (optional) true: the panel takes the shell's `stateDir`, if it declares it
//   sharedState    (optional) true: its state is a shared panel's (`browser.json`, `jobs.json`, `generate.json`),
//                  kept for every app in the shell's `sharedStateDir`, `<local dir>\shell`
//                  (Appendix J "Shared panels keep one state"); the `stateDir` it takes is that one
//   wantsShown     (optional) true: the panel takes its dock's `shown` (true from the first time
//                  the panel is on the screen (visible in front of its tabs, in a shown window),
//                  then for good, P4c-R18), if it declares it. Plan 4a's panels don't ask:
//                  Diagnostics and Settings keep a `shown` of their own
// Entries are appended, never reordered, renamed or dropped: a saved layout names them.
.pragma library

const all = [
    {id: "home", title: "Home", source: "../panels/home/HomePanel.qml", area: "centre", action: "panel.home",
     wantsStateDir: true},
    {id: "jobs", title: "Jobs", source: "../panels/jobs/JobsPanel.qml", area: "right",
     action: "panel.jobs", wantsStateDir: true, sharedState: true},
    {id: "confirmations", title: "Confirmations", source: "../panels/confirmations/ConfirmationsPanel.qml", area: "right",
     action: "panel.confirmations"},
    {id: "hardware", title: "Hardware", source: "../panels/hardware/HardwarePanel.qml", area: "bottom",
     action: "panel.hardware"},
    {id: "usage", title: "Usage & spend", source: "../panels/usage/UsagePanel.qml", area: "bottom",
     action: "panel.usage"},
    {id: "diagnostics", title: "Diagnostics", source: "../panels/diagnostics/DiagnosticsPanel.qml", area: "bottom",
     action: "panel.diagnostics"},
    {id: "settings", title: "Settings", source: "../panels/settings/SettingsPanel.qml", area: "bottom",
     action: "panel.settings", wantsStateDir: true, sharedState: true},
    // Opened from Diagnostics' backup status line (APP-008, APP-133): the Default layout leaves it
    // closed, and it has no shortcut.
    {id: "backups", title: "Backups", source: "../panels/backups/BackupsPanel.qml", area: "", action: ""},
    // Plan 4c (P4c-R30): the Asset browser and Review as tabs beside Home, the Inspector as the right
    // area's front tab, Libraries closed.
    {id: "browser", title: "Asset browser", source: "../panels/browser/BrowserPanel.qml", area: "centre",
     action: "panel.browser", wantsStateDir: true, sharedState: true, wantsShown: true},
    {id: "inspector", title: "Inspector", source: "../panels/inspector/InspectorPanel.qml", area: "right",
     action: "panel.inspector", front: true, wantsShown: true},
    {id: "review", title: "Review", source: "../panels/review/ReviewPanel.qml", area: "centre",
     action: "panel.review", wantsStateDir: true, sharedState: true, wantsShown: true},
    {id: "libraries", title: "Libraries", source: "../panels/libraries/LibrariesPanel.qml", area: "",
     action: "panel.libraries", wantsShown: true},
    // Plan 4e (Appendix K, "In the app"): the Point and note panel, a tab of the right area. It
    // isn't the Inspector's Notes tab or Review's notes, which are region notes.
    {id: "notes", title: "Point and note", source: "../notes/NotesPanel.qml", area: "right", action: ""},
    // Plan FP: the Generate panel, a tab of the right area. Its action has no key (PFP-R19).
    {id: "generate", title: "Generate", source: "../panels/generate/GeneratePanel.qml", area: "right",
     action: "panel.generate", wantsStateDir: true, sharedState: true, wantsShown: true},
]

function byId(id) {
    return all.find(p => p.id === id) || null
}

function byAction(action) {
    return all.find(p => p.action !== "" && p.action === action) || null
}

function url(panel) {
    return Qt.resolvedUrl(panel.source)
}
