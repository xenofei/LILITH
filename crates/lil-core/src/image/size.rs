//! The sizes a profile's model draws (Appendix H "Model profiles", `size`; PFP-R14).

use lil_schema::model_profile::SizeRules;

/// The side nearest to `n` that `rules` take; between two, the larger. The app's panel has the
/// same rule. `None` when no multiple lies between the smallest and the largest side.
pub fn nearest_side(n: u32, rules: &SizeRules) -> Option<u32> {
    let (n, multiple) = (u64::from(n), u64::from(rules.multiple.max(1)));
    // A picture without a side is none, whatever the smallest side is.
    let least = u64::from(rules.min_side.max(1)).next_multiple_of(multiple);
    let most = u64::from(rules.max_side) / multiple * multiple;
    let nearest = (2 * n + multiple) / (2 * multiple) * multiple;
    (least <= most)
        .then(|| nearest.clamp(least, most))
        .and_then(|side| u32::try_from(side).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn side(n: u32, min_side: u32, max_side: u32) -> Option<u32> {
        let rules = SizeRules {
            multiple: 16,
            min_side,
            max_side,
            presets: Vec::new(),
        };
        nearest_side(n, &rules)
    }

    /// The pairs of the panel's own test (`tst_generate.qml`), so both give the same answer.
    #[test] // spec: IMG-142, PFP-R14
    fn the_nearest_side_is_the_one_the_panel_offers() {
        for (n, nearest) in [(832, 832), (839, 832), (840, 848), (3, 512), (99_999, 2048)] {
            assert_eq!(side(n, 512, 2048), Some(nearest), "{n}");
        }
        assert_eq!(side(100, 500, 2048), Some(512));
        assert_eq!(side(9000, 512, 2047), Some(2032));
    }

    #[test]
    fn a_side_is_never_nothing_and_never_outside_the_rules() {
        assert_eq!(side(0, 0, 2048), Some(16));
        assert_eq!(side(600, 513, 520), None);
        assert_eq!(side(u32::MAX, 512, u32::MAX), Some(u32::MAX / 16 * 16));
    }
}
