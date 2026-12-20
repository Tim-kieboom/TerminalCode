//! "Revert hunk" in the changes view: the lines of the snippet that were changed are put back
//! as the old text, as one edit of the document (undo brings the change back).

use std::ops::Range;

use super::{ExcerptItem, LineChange, Workspace, lines_of};
use crate::buffer::{Buffer, Position};

impl Workspace {
    /// Puts back the old lines of the change the cursor is at (or the one before it, in a
    /// snippet with several). The reason when it cannot be done.
    pub(crate) fn revert_hunk(&mut self) -> Result<(), String> {
        let pane = self.focused_index();
        let tab_index = self.panes[pane].active;
        let tab = &self.panes[pane].tabs[tab_index];
        let Some(excerpt) = tab.excerpt.as_deref() else {
            return Err("this is not an excerpt tab".to_owned());
        };
        let snippet = &excerpt.snippets[excerpt.active];
        let Some(loaded) = &snippet.loaded else {
            return Err("this snippet is not read yet".to_owned());
        };
        let item: &ExcerptItem = &snippet.item;
        if item.changes.is_empty() {
            return Err("there is no change to revert here".to_owned());
        }
        let buffer = &self.documents[&tab.document].buffer;
        let lines = lines_of(buffer, &loaded.bytes);
        let head = tab.view.selections().primary().head();
        let wanted = head.line.saturating_sub(lines.start);
        let change = item
            .changes
            .iter()
            .rev()
            .find(|change| change.offset <= wanted)
            .unwrap_or(&item.changes[0]);

        let first = lines.start + change.offset;
        if !still_there(buffer, first, change) {
            return Err(
                "the lines were edited since the list was made: refresh first (ctrl+k ctrl+r)"
                    .to_owned(),
            );
        }
        let (bytes, text) = put_back(buffer, first, change);
        let (anchor, end) = match (
            buffer.byte_to_position(bytes.start),
            buffer.byte_to_position(bytes.end),
        ) {
            (Ok(anchor), Ok(end)) => (anchor, end),
            _ => return Err("the lines are not in the document any more".to_owned()),
        };
        self.with_editor(|editor| {
            editor.select_range(anchor, end);
            editor.insert_text(&text)
        })
        .map_err(|error| error.to_string())?;
        // The cursor goes to where the lines were.
        self.with_editor(|editor| editor.go_to(Position::new(first, 0)));
        Ok(())
    }
}

/// Whether the lines of `change` are still at `first`, as they were.
fn still_there(buffer: &Buffer, first: usize, change: &LineChange) -> bool {
    if first + change.new.len() > buffer.len_lines() {
        return false;
    }
    change.new.iter().enumerate().all(|(index, line)| {
        buffer
            .line_content(first + index)
            .is_ok_and(|now| now.trim_end_matches('\r') == line)
    })
}

/// The bytes to replace, and what to put there, to give `change` (whose lines start at line
/// `first`) back its old lines.
fn put_back(buffer: &Buffer, first: usize, change: &LineChange) -> (Range<usize>, String) {
    let eol = buffer.line_ending().as_str();
    let with_breaks: String = change
        .old
        .iter()
        .map(|line| format!("{line}{eol}"))
        .collect();
    let last = buffer.len_lines().saturating_sub(1);
    let after = first + change.new.len();
    if after <= last {
        return (
            buffer.line_start_byte(first)..buffer.line_start_byte(after),
            with_breaks,
        );
    }
    // The lines end the document with no line break after them: the break before them goes
    // when there is nothing to put back.
    let start = match change.old.is_empty() && first > 0 {
        true => {
            let before = first - 1;
            buffer.line_start_byte(before)
                + buffer.line_content(before).map_or(0, |line| line.len())
        }
        false => buffer.line_start_byte(first),
    };
    (start..buffer.len_bytes(), change.old.join(eol))
}
