//! Sharing the whole device pixels of one bar among its parts.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Segment {
    /// Distance from the baseline.
    pub base: u32,
    pub height: u32,
}

/// Places `parts`, listed from the baseline up, in a plot `plot` pixels high
/// whose top stands for `peak`. A visible part and a gap are at least `hair`
/// pixels, but the bar keeps its height unless all of it is shorter than that:
/// the largest part gives up the pixels. When they do not fit, the gaps go
/// first and then the smallest parts.
pub(super) fn stack(parts: [u64; 3], peak: u64, plot: u32, hair: u32) -> [Option<Segment>; 3] {
    let mut placed = [None; 3];
    let total: u128 = parts.iter().map(|&part| u128::from(part)).sum();
    if total == 0 || plot == 0 {
        return placed;
    }
    let scale = |value: u128, pixels: u32, whole: u128| {
        ((value * u128::from(pixels) * 2 + whole) / (whole * 2)) as u32
    };
    let bar = scale(total, plot, u128::from(peak).max(total))
        .max(hair)
        .min(plot);

    let mut kept: Vec<usize> = (0..3).filter(|&i| parts[i] > 0).collect();
    let count = kept.len() as u32;
    let gap = if bar >= (2 * count - 1) * hair {
        hair
    } else {
        0
    };
    kept.sort_by_key(|&i| std::cmp::Reverse(parts[i]));
    kept.truncate((bar / hair).max(1) as usize);
    kept.sort_unstable();

    // Round the shared edges rather than each height, so that they add up.
    let space = bar - gap * (kept.len() as u32 - 1);
    let whole: u128 = kept.iter().map(|&i| u128::from(parts[i])).sum();
    let (mut sum, mut edge) = (0, 0);
    let mut heights: Vec<u32> = kept
        .iter()
        .map(|&i| {
            sum += u128::from(parts[i]);
            let next = scale(sum, space, whole);
            next - std::mem::replace(&mut edge, next)
        })
        .collect();
    if kept.len() > 1 {
        while let Some(short) = heights.iter().position(|&height| height < hair) {
            let largest = (0..kept.len())
                .max_by_key(|&i| (heights[i], parts[kept[i]]))
                .unwrap_or(short);
            heights[largest] -= 1;
            heights[short] += 1;
        }
    }

    let mut base = 0;
    for (i, height) in kept.into_iter().zip(heights) {
        placed[i] = Some(Segment { base, height });
        base += height + gap;
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The (base, height) of each visible part, in a plot with 1px hairlines.
    fn drawn(parts: [u64; 3], peak: u64, plot: u32) -> [Option<(u32, u32)>; 3] {
        stack(parts, peak, plot, 1).map(|part| part.map(|s| (s.base, s.height)))
    }

    #[test]
    fn a_bar_is_as_tall_as_its_total_and_splits_by_share() {
        // 102px less two 1px gaps leaves 100px to share.
        assert_eq!(
            drawn([600, 300, 100], 1_000, 102),
            [Some((0, 60)), Some((61, 30)), Some((92, 10))]
        );
        assert_eq!(
            drawn([600, 300, 100], 2_000, 204),
            [Some((0, 60)), Some((61, 30)), Some((92, 10))]
        );
    }

    #[test]
    fn a_missing_part_takes_neither_a_pixel_nor_a_gap() {
        assert_eq!(drawn([0, 0, 0], 10, 100), [None; 3]);
        assert_eq!(drawn([0, 0, 7], 7, 100), [None, None, Some((0, 100))]);
        assert_eq!(
            drawn([0, 20, 20], 40, 101),
            [None, Some((0, 50)), Some((51, 50))]
        );
    }

    #[test]
    fn a_tiny_part_borrows_its_pixel_from_the_largest() {
        assert_eq!(
            drawn([1_000_000, 1, 1], 1_000_002, 100),
            [Some((0, 96)), Some((97, 1)), Some((99, 1))]
        );
        assert_eq!(
            drawn([1, 1_000_000, 1], 1_000_002, 100),
            [Some((0, 1)), Some((2, 96)), Some((99, 1))]
        );
    }

    #[test]
    fn a_short_bar_drops_gaps_first_and_then_its_smallest_parts() {
        let bar = |height: u32| drawn([20, 30, 50], 100_000, height * 1_000);
        // Less than one pixel still shows, as its largest part.
        assert_eq!(
            drawn([20, 30, 50], 1_000_000, 100),
            [None, None, Some((0, 1))]
        );
        assert_eq!(bar(1), [None, None, Some((0, 1))]);
        assert_eq!(bar(2), [None, Some((0, 1)), Some((1, 1))]);
        assert_eq!(bar(3), [Some((0, 1)), Some((1, 1)), Some((2, 1))]);
        assert_eq!(bar(4), [Some((0, 1)), Some((1, 1)), Some((2, 2))]);
        // Exactly three parts and two gaps.
        assert_eq!(bar(5), [Some((0, 1)), Some((2, 1)), Some((4, 1))]);
    }

    #[test]
    fn a_thicker_hairline_keeps_every_rule_on_dense_displays() {
        let bar =
            |plot| stack([1_000, 1, 1], 1_002, plot, 2).map(|s| s.map(|s| (s.base, s.height)));
        assert_eq!(bar(1), [Some((0, 1)), None, None]);
        assert_eq!(bar(3), [Some((0, 3)), None, None]);
        assert_eq!(bar(6), [Some((0, 2)), Some((2, 2)), Some((4, 2))]);
        assert_eq!(bar(10), [Some((0, 2)), Some((4, 2)), Some((8, 2))]);
        assert_eq!(bar(200), [Some((0, 192)), Some((194, 2)), Some((198, 2))]);
    }

    #[test]
    fn the_tallest_bar_fills_the_plot_and_none_rises_above_it() {
        let large = i64::MAX as u64;
        for parts in [[0, large, large], [large - 2, 1, 1], [3, 2, 1]] {
            let peak = parts.iter().sum();
            for plot in 1..=400 {
                let top = drawn(parts, peak, plot)
                    .into_iter()
                    .flatten()
                    .map(|(base, height)| base + height)
                    .max();
                assert_eq!(top, Some(plot), "{parts:?}");
            }
        }
    }
}
