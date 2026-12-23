//! What saving tidies in a file: the whitespace at the ends of its lines and its final newline.
//!
//! The two are settings (`trim_trailing_whitespace`, `insert_final_newline`, both off by
//! default). They are made as one undo step just before the write, after any formatting, so
//! the buffer matches the disk and a formatter has the last word on what a file says.

use std::ops::Range;

/// Which of the tidying a save does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SaveHygiene {
    /// Take the spaces and tabs off the end of every line.
    pub(crate) trim_trailing_whitespace: bool,
    /// End a file that is not empty with a line ending.
    pub(crate) insert_final_newline: bool,
}

impl SaveHygiene {
    /// Whether a save changes anything at all.
    pub(crate) fn is_on(self) -> bool {
        self.trim_trailing_whitespace || self.insert_final_newline
    }

    /// The replacements that tidy `text`, in text order and not overlapping, each a byte
    /// range and what is written there. `line_ending` is what a line of this file ends with.
    /// Empty when the text is tidy already.
    pub(crate) fn plan(self, text: &str, line_ending: &str) -> Vec<(Range<usize>, String)> {
        let mut replacements = Vec::new();
        let mut start = 0;
        while start < text.len() {
            let (content_end, next) = match text[start..].find('\n') {
                Some(offset) => (start + offset, start + offset + 1),
                None => (text.len(), text.len()),
            };
            let line = &text[start..content_end];
            let without_cr = line.strip_suffix('\r').unwrap_or(line);
            let kept = without_cr.trim_end_matches([' ', '\t']);
            let tail = start + kept.len()..start + without_cr.len();
            let last_line_without_ending = next == text.len() && content_end == text.len();
            let ends_with_content = !kept.is_empty();
            if last_line_without_ending && self.insert_final_newline && ends_with_content {
                // The whitespace before the end and the new line ending are one replacement.
                let trimmed = self.trim_trailing_whitespace && !tail.is_empty();
                let from = if trimmed { tail.start } else { text.len() };
                replacements.push((from..text.len(), line_ending.to_owned()));
            } else if self.trim_trailing_whitespace && !tail.is_empty() {
                replacements.push((tail, String::new()));
            }
            start = next;
        }
        replacements
    }
}

/// Where byte `offset` of the old text is in the text after `replacements` (text order, not
/// overlapping, byte ranges of the old text): a byte before a replacement stays before it, a
/// byte after one moves with it, and a byte inside one lands in what was written there.
pub(crate) fn moved_by(offset: usize, replacements: &[(Range<usize>, &str)]) -> usize {
    let mut shift: isize = 0;
    for (range, written) in replacements {
        if offset <= range.start {
            break;
        }
        if offset >= range.end {
            shift += written.len() as isize - (range.end - range.start) as isize;
            continue;
        }
        let inside = (offset - range.start).min(written.len());
        return (range.start as isize + shift) as usize + inside;
    }
    (offset as isize + shift) as usize
}

#[cfg(test)]
mod tests;
