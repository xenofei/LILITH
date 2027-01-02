//! The sizes a profile's model draws (Appendix H "Model profiles", `size`; PFP-R14), and the size
//! of a finished picture (Appendix H "Finish").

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

/// The size of the finished picture of a `width` x `height` draft: `scale` times as long on each
/// side. What bounds it is its area: where it would have more points than a square of `max_side`,
/// both sides grow less, by the same factor. `min_side` and `max_side` themselves are for drafts.
pub fn finished_size(width: u32, height: u32, scale: f64, rules: &SizeRules) -> (u32, u32) {
    let (w, h) = (f64::from(width) * scale, f64::from(height) * scale);
    let most = f64::from(rules.max_side).powi(2);
    let less = (most / (w * h)).sqrt().min(1.0);
    let multiple = f64::from(rules.multiple.max(1));
    // Between two multiples the larger, as for a draft; never none.
    let side = |n: f64| (((n * less / multiple + 0.5).floor()).max(1.0) * multiple) as u32;
    (side(w), side(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(min_side: u32, max_side: u32) -> SizeRules {
        SizeRules {
            multiple: 16,
            min_side,
            max_side,
            presets: Vec::new(),
        }
    }

    fn side(n: u32, min_side: u32, max_side: u32) -> Option<u32> {
        nearest_side(n, &rules(min_side, max_side))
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

    /// The shipped sizes, then those whose area is bounded: the largest draft keeps its size.
    #[test] // spec: IMG-187, PFP-R13
    fn a_finished_picture_is_larger_as_far_as_its_area_may_be() {
        for (draft, finished) in [
            ((1024, 1024), (1536, 1536)),
            ((832, 1216), (1248, 1824)),
            ((1216, 832), (1824, 1248)),
            ((1344, 768), (2016, 1152)),
            ((512, 512), (768, 768)),
            ((1536, 1536), (1536, 1536)),
            ((1536, 1024), (1888, 1248)),
            ((512, 1536), (768, 2304)),
        ] {
            let size = finished_size(draft.0, draft.1, 1.5, &rules(512, 1536));
            assert_eq!(size, finished, "{draft:?}");
        }
        assert_eq!(
            finished_size(1024, 1024, 1.0, &rules(512, 1536)),
            (1024, 1024)
        );
        assert_eq!(
            finished_size(512, 512, 4.0, &rules(512, 1536)),
            (1536, 1536)
        );
    }

    #[test] // spec: IMG-187
    fn each_side_of_a_finished_picture_is_the_nearest_multiple() {
        // 1.01 x 1024 is 1034.24, nearer to 1040; 1.01 x 512 is 517.12, nearer to 512.
        assert_eq!(
            finished_size(1024, 512, 1.01, &rules(512, 1536)),
            (1040, 512)
        );
        assert_eq!(finished_size(16, 1536, 1.0, &rules(16, 64)), (16, 624));
    }
}
