//! The suite's one shortcut map (APP-011), scoped by the focused panel (APP-143).
//!
//! Plan 4a has only global keys: one per panel of the Default layout, Ctrl+Shift+P to pause or
//! resume GPU work, and F6 / Shift+F6 to move between panels. Plan 4c adds Ctrl+7 to Ctrl+0 for its
//! four panels and the browser and Review scope: APP-143's keys plus `A` and `Shift+A` for notes
//! (APP-165, Appendix J). Plan 4e adds the global Ctrl+Shift+N, which starts Point and note's
//! pointing (`notes.pick`, QA-091). Plan FP adds `F` to the browser and Review scope: the picture
//! over the whole screen (Appendix J "Large pictures"). The shell makes only the global keys application shortcuts; a
//! scope's keys are dispatched by the panel that has the focus (`ScopeKeys`, P4c-R16). The canvas
//! scope (plan 5) is declared empty. The conflict check covers each scope together with the global
//! keys: a scope may reuse another scope's key, never a global one.

use serde::Serialize;

/// Where a binding applies: everywhere, or while a panel of that kind has the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Global,
    BrowserReview,
    Canvas,
}

/// One key sequence (Qt's portable text, such as `Ctrl+Shift+P`) and the action it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Binding {
    pub keys: String,
    pub action: String,
    pub scope: Scope,
}

impl Binding {
    pub fn new(keys: &str, action: &str, scope: Scope) -> Binding {
        Binding {
            keys: keys.to_string(),
            action: action.to_string(),
            scope,
        }
    }
}

/// The map: every binding of every scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutMap {
    bindings: Vec<Binding>,
}

/// Plan 4a's global keys, in the order the shell lists them.
const PLAN_4A: [(&str, &str); 10] = [
    ("Ctrl+1", "panel.home"),
    ("Ctrl+2", "panel.jobs"),
    ("Ctrl+3", "panel.confirmations"),
    ("Ctrl+4", "panel.hardware"),
    ("Ctrl+5", "panel.usage"),
    ("Ctrl+6", "panel.diagnostics"),
    ("Ctrl+,", "panel.settings"),
    ("Ctrl+Shift+P", "gpu.toggle_pause"),
    ("F6", "panel.next"),
    ("Shift+F6", "panel.previous"),
];

/// Plan 4c's keys, after plan 4a's: the four panels' global keys (P4c-R30), then the browser and
/// Review scope (APP-143, with `A` and `Shift+A` of APP-165).
const PLAN_4C: [(&str, &str, Scope); 27] = [
    ("Ctrl+7", "panel.browser", Scope::Global),
    ("Ctrl+8", "panel.inspector", Scope::Global),
    ("Ctrl+9", "panel.review", Scope::Global),
    ("Ctrl+0", "panel.libraries", Scope::Global),
    ("G", "view.grid", Scope::BrowserReview),
    ("E", "view.loupe", Scope::BrowserReview),
    ("C", "view.compare", Scope::BrowserReview),
    ("N", "view.survey", Scope::BrowserReview),
    ("Space", "view.quick_look", Scope::BrowserReview),
    ("P", "flag.pick", Scope::BrowserReview),
    ("X", "flag.reject", Scope::BrowserReview),
    ("U", "flag.clear", Scope::BrowserReview),
    ("Shift+P", "flag.pick_next", Scope::BrowserReview),
    ("Shift+X", "flag.reject_next", Scope::BrowserReview),
    ("0", "rate.0", Scope::BrowserReview),
    ("1", "rate.1", Scope::BrowserReview),
    ("2", "rate.2", Scope::BrowserReview),
    ("3", "rate.3", Scope::BrowserReview),
    ("4", "rate.4", Scope::BrowserReview),
    ("5", "rate.5", Scope::BrowserReview),
    ("6", "label.red", Scope::BrowserReview),
    ("7", "label.yellow", Scope::BrowserReview),
    ("8", "label.green", Scope::BrowserReview),
    ("9", "label.blue", Scope::BrowserReview),
    ("B", "quick.toggle", Scope::BrowserReview),
    ("A", "note.add", Scope::BrowserReview),
    ("Shift+A", "notes.toggle_pins", Scope::BrowserReview),
];

/// Plan 4e's keys, after plan 4c's: Ctrl+Shift+N starts pointing (QA-091, APP-143).
const PLAN_4E: [(&str, &str, Scope); 1] = [("Ctrl+Shift+N", "notes.pick", Scope::Global)];

/// Plan FP's keys, after plan 4e's: `F` shows the picture over the whole screen (APP-143).
const PLAN_FP: [(&str, &str, Scope); 1] = [("F", "view.full_screen", Scope::BrowserReview)];

impl ShortcutMap {
    /// Plan 4a's map: the global keys alone.
    pub fn plan_4a() -> ShortcutMap {
        ShortcutMap {
            bindings: PLAN_4A
                .iter()
                .map(|(keys, action)| Binding::new(keys, action, Scope::Global))
                .collect(),
        }
    }

    /// Plan 4c's map: plan 4a's, then [`PLAN_4C`]'s keys.
    pub fn plan_4c() -> ShortcutMap {
        let mut map = ShortcutMap::plan_4a();
        for (keys, action, scope) in PLAN_4C {
            map.add(Binding::new(keys, action, scope));
        }
        map
    }

    /// Plan 4e's map: plan 4c's, then [`PLAN_4E`]'s keys.
    pub fn plan_4e() -> ShortcutMap {
        let mut map = ShortcutMap::plan_4c();
        for (keys, action, scope) in PLAN_4E {
            map.add(Binding::new(keys, action, scope));
        }
        map
    }

    /// Plan FP's map: plan 4e's, then [`PLAN_FP`]'s keys.
    pub fn plan_fp() -> ShortcutMap {
        let mut map = ShortcutMap::plan_4e();
        for (keys, action, scope) in PLAN_FP {
            map.add(Binding::new(keys, action, scope));
        }
        map
    }

    /// Every binding, in order.
    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    /// Adds a binding (a later plan's scope keys).
    pub fn add(&mut self, binding: Binding) {
        self.bindings.push(binding);
    }

    /// Each pair of bindings whose keys are the same sequence (modifiers in any order, any
    /// case) in the same scope, or with either of them global.
    pub fn conflicts(&self) -> Vec<(Binding, Binding)> {
        let keys: Vec<String> = self.bindings.iter().map(|b| normalized(&b.keys)).collect();
        let mut out = Vec::new();
        for (i, a) in self.bindings.iter().enumerate() {
            for (j, b) in self.bindings.iter().enumerate().skip(i + 1) {
                let shared =
                    a.scope == b.scope || a.scope == Scope::Global || b.scope == Scope::Global;
                if shared && keys[i] == keys[j] {
                    out.push((a.clone(), b.clone()));
                }
            }
        }
        out
    }
}

/// `keys` with its modifiers sorted and everything upper-cased: `shift+ctrl+p` and
/// `Ctrl+Shift+P` are one sequence. The last `+`-separated part is the key (`Ctrl++` is Ctrl
/// and `+`).
fn normalized(keys: &str) -> String {
    let keys = keys.trim().to_ascii_uppercase();
    let (mods, key) = match keys.strip_suffix("++") {
        Some(mods) => (mods, "+"),
        None => match keys.rsplit_once('+') {
            Some((mods, key)) => (mods, key),
            None => ("", keys.as_str()),
        },
    };
    let mut mods: Vec<&str> = mods.split('+').filter(|m| !m.is_empty()).collect();
    mods.sort_unstable();
    mods.dedup();
    mods.push(key);
    mods.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: APP-011, APP-143
    fn the_plan_4a_map_has_no_conflicts() {
        let map = ShortcutMap::plan_4a();
        assert_eq!(map.conflicts(), []);
        let keys: Vec<&str> = map.bindings().iter().map(|b| b.keys.as_str()).collect();
        assert_eq!(
            keys,
            [
                "Ctrl+1",
                "Ctrl+2",
                "Ctrl+3",
                "Ctrl+4",
                "Ctrl+5",
                "Ctrl+6",
                "Ctrl+,",
                "Ctrl+Shift+P",
                "F6",
                "Shift+F6"
            ]
        );
        assert!(map.bindings().iter().all(|b| b.scope == Scope::Global));
        let settings = map.bindings().iter().find(|b| b.keys == "Ctrl+,").unwrap();
        assert_eq!(settings.action, "panel.settings");
    }

    #[test] // spec: APP-143
    fn a_scope_key_equal_to_a_global_key_is_a_conflict() {
        let mut map = ShortcutMap::plan_4a();
        // Two panel scopes may share a key.
        map.add(Binding::new("P", "review.pick", Scope::BrowserReview));
        map.add(Binding::new("p", "canvas.pen", Scope::Canvas));
        assert_eq!(map.conflicts(), []);

        // A scope key that is a global key, spelt another way, is a conflict.
        let clash = Binding::new("shift+ctrl+p", "review.flag_pick", Scope::BrowserReview);
        map.add(clash.clone());
        let global = Binding::new("Ctrl+Shift+P", "gpu.toggle_pause", Scope::Global);
        assert_eq!(map.conflicts(), [(global, clash)]);

        // So is a key used twice in one scope.
        let mut map = ShortcutMap::plan_4a();
        let a = Binding::new("G", "review.grid", Scope::BrowserReview);
        let b = Binding::new("g", "review.loupe", Scope::BrowserReview);
        map.add(a.clone());
        map.add(b.clone());
        assert_eq!(map.conflicts(), [(a, b)]);
    }

    #[test] // spec: APP-011, APP-143
    fn plan_4c_has_no_conflicts() {
        assert_eq!(ShortcutMap::plan_4c().conflicts(), []);
    }

    #[test] // spec: APP-011
    fn plan_4c_starts_with_plan_4a_in_order() {
        let a = ShortcutMap::plan_4a();
        let c = ShortcutMap::plan_4c();
        assert!(c.bindings().len() > a.bindings().len());
        assert_eq!(&c.bindings()[..a.bindings().len()], a.bindings());
    }

    #[test] // spec: APP-143, APP-165
    fn the_browser_review_scope_has_app_143s_keys() {
        let map = ShortcutMap::plan_4c();
        let scope: Vec<(&str, &str)> = map
            .bindings()
            .iter()
            .filter(|b| b.scope == Scope::BrowserReview)
            .map(|b| (b.keys.as_str(), b.action.as_str()))
            .collect();
        assert_eq!(
            scope,
            [
                ("G", "view.grid"),
                ("E", "view.loupe"),
                ("C", "view.compare"),
                ("N", "view.survey"),
                ("Space", "view.quick_look"),
                ("P", "flag.pick"),
                ("X", "flag.reject"),
                ("U", "flag.clear"),
                ("Shift+P", "flag.pick_next"),
                ("Shift+X", "flag.reject_next"),
                ("0", "rate.0"),
                ("1", "rate.1"),
                ("2", "rate.2"),
                ("3", "rate.3"),
                ("4", "rate.4"),
                ("5", "rate.5"),
                ("6", "label.red"),
                ("7", "label.yellow"),
                ("8", "label.green"),
                ("9", "label.blue"),
                ("B", "quick.toggle"),
                ("A", "note.add"),
                ("Shift+A", "notes.toggle_pins"),
            ]
        );
        assert!(
            !map.bindings().iter().any(|b| b.scope == Scope::Canvas),
            "the canvas scope stays empty until plan 5"
        );
    }

    #[test] // spec: APP-011, APP-143
    fn ctrl_7_to_0_open_the_four_panels() {
        let map = ShortcutMap::plan_4c();
        let global: Vec<(&str, &str)> = map
            .bindings()
            .iter()
            .filter(|b| b.scope == Scope::Global)
            .map(|b| (b.keys.as_str(), b.action.as_str()))
            .collect();
        assert_eq!(
            global[ShortcutMap::plan_4a().bindings().len()..],
            [
                ("Ctrl+7", "panel.browser"),
                ("Ctrl+8", "panel.inspector"),
                ("Ctrl+9", "panel.review"),
                ("Ctrl+0", "panel.libraries"),
            ]
        );
    }

    #[test] // spec: QA-091
    fn plan_4e_has_no_conflicts() {
        let map = ShortcutMap::plan_4e();
        assert_eq!(map.conflicts(), []);
        let c = ShortcutMap::plan_4c();
        assert_eq!(&map.bindings()[..c.bindings().len()], c.bindings());
        assert_eq!(
            map.bindings()[c.bindings().len()..],
            [Binding::new("Ctrl+Shift+N", "notes.pick", Scope::Global)]
        );
    }

    #[test] // spec: APP-143
    fn plan_fp_has_no_conflicts() {
        let map = ShortcutMap::plan_fp();
        assert_eq!(map.conflicts(), []);
        let e = ShortcutMap::plan_4e();
        assert_eq!(&map.bindings()[..e.bindings().len()], e.bindings());
        assert_eq!(
            map.bindings()[e.bindings().len()..],
            [Binding::new("F", "view.full_screen", Scope::BrowserReview)]
        );
    }

    #[test] // spec: APP-011
    fn shortcut_keys_normalize_modifiers_and_case() {
        assert_eq!(normalized("Ctrl+,"), "CTRL+,");
        assert_eq!(normalized("shift+ctrl+P"), normalized("Ctrl+Shift+p"));
        assert_eq!(normalized("Ctrl++"), "CTRL++");
        assert_eq!(normalized("F6"), "F6");
        assert_ne!(normalized("Shift+F6"), normalized("F6"));
    }
}
