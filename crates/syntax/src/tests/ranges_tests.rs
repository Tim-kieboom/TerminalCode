use std::ops::Range;

use crate::merge_ranges;

#[test]
fn overlapping_and_touching_ranges_are_joined() {
    assert_eq!(
        merge_ranges(vec![0..5, 3..8, 8..10, 20..30], 8),
        [0..10, 20..30]
    );
}

#[test]
fn ranges_come_out_sorted() {
    assert_eq!(merge_ranges(vec![20..30, 0..5], 8), [0..5, 20..30]);
}

#[test]
fn empty_ranges_are_dropped() {
    assert_eq!(
        merge_ranges(vec![4..4, Range { start: 9, end: 2 }, 0..1], 8),
        vec![0..1]
    );
}

#[test]
fn a_range_inside_another_disappears_into_it() {
    assert_eq!(merge_ranges(vec![0..100, 10..20], 8), vec![0..100]);
}

#[test]
fn more_than_the_cap_are_joined_across_their_smallest_gaps_and_none_is_left_out() {
    // Twelve ranges, the gaps getting wider: 5, 6, 7, ...
    let mut start = 0;
    let many: Vec<_> = (0..12)
        .map(|n| {
            let range = start..start + 10;
            start += 10 + 5 + n;
            range
        })
        .collect();

    let merged = merge_ranges(many.clone(), 8);

    assert_eq!(merged.len(), 8);
    for range in &many {
        assert!(
            merged
                .iter()
                .any(|kept| kept.start <= range.start && range.end <= kept.end),
            "{range:?} is not covered by {merged:?}"
        );
    }
    // The widest gaps stay: the last two ranges are apart.
    assert_eq!(merged.last().unwrap().end, many.last().unwrap().end);
    assert!(merged[6].end < merged[7].start);
}

#[test]
fn a_cap_of_one_covers_everything_in_one_range() {
    let merged = merge_ranges(vec![0..5, 20..30, 50..60], 1);

    assert_eq!(merged.len(), 1);
    assert_eq!((merged[0].start, merged[0].end), (0, 60));
}
