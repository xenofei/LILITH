//! The size a note box suggests (QA-092): `small` for one or two pointed parts on a note of kind
//! `change`, `big` otherwise, with the reason in words.

use crate::{Kind, Size};

/// The suggested size of a note with `picks` pointed parts and kind `kind`, and why.
pub fn suggest_size(picks: usize, kind: Kind) -> (Size, &'static str) {
    match (kind, picks) {
        (Kind::Change, 1 | 2) => (
            Size::Small,
            "One or two pointed parts on a change: it can run at once.",
        ),
        (Kind::Change, 0) => (
            Size::Big,
            "No pointed part: the orchestrator plans where the change goes.",
        ),
        (Kind::Change, _) => (
            Size::Big,
            "More than two pointed parts: the orchestrator plans the change.",
        ),
        (Kind::Broken | Kind::Idea, _) => (
            Size::Big,
            "Only a change runs at once; something broken or an idea goes to the orchestrator.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: QA-092
    fn small_is_one_or_two_picks_on_a_change() {
        for (picks, kind, size) in [
            (1, Kind::Change, Size::Small),
            (2, Kind::Change, Size::Small),
            (0, Kind::Change, Size::Big),
            (3, Kind::Change, Size::Big),
            (1, Kind::Broken, Size::Big),
            (1, Kind::Idea, Size::Big),
        ] {
            let (got, why) = suggest_size(picks, kind);
            assert_eq!(got, size, "{picks} {kind:?}");
            assert!(!why.is_empty());
        }
    }
}
