use std::ops::Range;

/// The most ranges a document is highlighted for at once: one per pane that
/// shows it, and one per snippet of an excerpt tab, up to this many.
pub const MAX_RANGES: usize = 64;

/// Sorts `ranges`, joins the ones that overlap or touch and drops empty ones. When there are
/// still more than `cap`, the neighbours with the least between them are joined too, so that
/// every range stays covered (a range that was left out would show uncolored text) at the cost
/// of coloring the text in the gaps.
pub fn merge(mut ranges: Vec<Range<usize>>, cap: usize) -> Vec<Range<usize>> {
    ranges.retain(|range| range.start < range.end);
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    let cap = cap.max(1);
    while merged.len() > cap {
        let Some(at) = (1..merged.len()).min_by_key(|&at| merged[at].start - merged[at - 1].end)
        else {
            break;
        };
        let next = merged.remove(at);
        merged[at - 1].end = next.end;
    }
    merged
}
