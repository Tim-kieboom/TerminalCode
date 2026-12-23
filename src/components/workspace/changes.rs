//! The changes view's list: a snippet for each stretch of changed lines, with the lines of
//! `HEAD` that are gone drawn above the new ones. See "The excerpt tab" in `docs/design.md`.

use std::sync::Arc;

use super::{ExcerptItem, LineChange, Snapshot};
use crate::git::changes::{ChangedBlock, ChangedFile, What};
use crate::git::commit::CommitFile;

impl super::Workspace {
    /// The text of every open document that has a file and unsaved changes, by path.
    pub(crate) fn unsaved_texts(&self) -> std::collections::HashMap<std::path::PathBuf, String> {
        self.documents
            .values()
            .filter(|document| document.buffer.is_dirty())
            .filter_map(|document| {
                Some((
                    document.buffer.path()?.to_path_buf(),
                    document.buffer.text(),
                ))
            })
            .collect()
    }
}

/// How many lines around a change a snippet shows.
const CONTEXT: usize = 3;

/// How many lines of a file that is all new are shown.
const NEW_FILE_LINES: usize = 300;

/// What the changes view lists, and what it left out.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ChangeList {
    pub(crate) items: Vec<ExcerptItem>,
    /// How many files could not be compared (not text, too large, unreadable).
    pub(crate) skipped: usize,
}

/// The snippets for the files of a commit: the same as for the changes against `HEAD`, except
/// that the new text is the file as the commit has it (a document of its own that cannot be
/// edited) and there is nothing to revert.
pub(crate) fn commit_items(files: &[CommitFile]) -> ChangeList {
    let changed: Vec<ChangedFile> = files.iter().map(CommitFile::changed).collect();
    let mut list = change_items(&changed);
    for item in &mut list.items {
        item.changes.clear();
        if item.deleted {
            continue;
        }
        let text = files
            .iter()
            .find(|file| file.path == item.path)
            .and_then(|file| file.text.clone());
        item.snapshot = text.map(|text| Snapshot {
            title: item.path.display().to_string(),
            text,
        });
    }
    list
}

/// The snippets for `files`, in the order of the files.
pub(crate) fn change_items(files: &[ChangedFile]) -> ChangeList {
    let mut list = ChangeList::default();
    for file in files {
        match &file.what {
            What::Blocks {
                blocks,
                lines,
                head,
            } => blocks_items(file, blocks, *lines, head, &mut list.items),
            What::Renamed {
                from,
                to,
                blocks,
                lines,
                head,
            } => {
                let moved = format!("renamed from {} to {}", from.display(), to.display());
                renamed_items(file, moved, blocks, *lines, head, &mut list.items);
            }
            What::New { lines } => list.items.push(new_file_item(file, *lines)),
            What::Deleted { old } => list.items.push(ExcerptItem {
                path: file.path.clone(),
                note: Some(format!(
                    "deleted file, {} lines",
                    old.len().saturating_sub(1)
                )),
                above: without_last_empty(old),
                deleted: true,
                ..ExcerptItem::default()
            }),
            What::Skipped(_) => list.skipped += 1,
        }
    }
    list
}

/// A file that moved: with no other change it is one title line saying where it came from; with
/// changes they are shown as for any file, and the first snippet says it moved too.
fn renamed_items(
    file: &ChangedFile,
    moved: String,
    blocks: &[ChangedBlock],
    lines: usize,
    head: &Arc<str>,
    into: &mut Vec<ExcerptItem>,
) {
    if blocks.is_empty() {
        // Nothing to show of it: no lines and no document, like a file that is gone.
        into.push(ExcerptItem {
            path: file.path.clone(),
            note: Some(moved),
            deleted: true,
            ..ExcerptItem::default()
        });
        return;
    }
    let at = into.len();
    blocks_items(file, blocks, lines, head, into);
    if let Some(first) = into.get_mut(at) {
        first.note = Some(match first.note.take() {
            Some(note) => format!("{note}, {moved}"),
            None => moved,
        });
    }
}

fn without_last_empty(lines: &[String]) -> Vec<String> {
    match lines.split_last() {
        Some((last, rest)) if last.is_empty() => rest.to_vec(),
        _ => lines.to_vec(),
    }
}

fn new_file_item(file: &ChangedFile, lines: usize) -> ExcerptItem {
    let shown = lines.min(NEW_FILE_LINES);
    let note = match shown < lines {
        true => format!("new file, the first {shown} of {lines} lines"),
        false => format!("new file, {} lines", lines.saturating_sub(1)),
    };
    ExcerptItem {
        path: file.path.clone(),
        first_line: 0,
        lines: shown,
        note: Some(note),
        base: Some(Arc::from("")),
        ..ExcerptItem::default()
    }
}

/// A block, and where its snippet puts it.
struct Placed<'a> {
    block: &'a ChangedBlock,
    /// The first line it is drawn at. The lines of a removal at the very end of a file that has
    /// no line break after its last line are drawn above its last line.
    first: usize,
    /// One past its last line, which a removal has none of: it takes one.
    end: usize,
}

/// The lines each block shows: the lines of the new text and the context around them, where
/// blocks whose lines touch are one range. A range is cut where lines of `HEAD` are gone, and
/// the part from there on has them above its first line.
fn blocks_items(
    file: &ChangedFile,
    blocks: &[ChangedBlock],
    lines: usize,
    head: &Arc<str>,
    into: &mut Vec<ExcerptItem>,
) {
    let last_line = lines.saturating_sub(1);
    let placed: Vec<Placed> = blocks
        .iter()
        .map(|block| {
            let first = block.new.start.min(last_line);
            Placed {
                block,
                first,
                end: block.new.end.max(first + 1),
            }
        })
        .collect();
    let region = |placed: &Placed| {
        (
            placed.first.saturating_sub(CONTEXT),
            (placed.end + CONTEXT).min(lines),
        )
    };
    let mut at = 0;
    while at < placed.len() {
        let (start, mut end) = region(&placed[at]);
        let mut next = at + 1;
        while next < placed.len() && region(&placed[next]).0 <= end {
            end = end.max(region(&placed[next]).1);
            next += 1;
        }
        range_items(file, &placed[at..next], start..end, head, into);
        at = next;
    }
}

fn range_items(
    file: &ChangedFile,
    placed: &[Placed],
    range: std::ops::Range<usize>,
    head: &Arc<str>,
    into: &mut Vec<ExcerptItem>,
) {
    // Where each segment starts: the start, and each place lines are gone.
    let mut starts: Vec<usize> = vec![range.start];
    for one in placed.iter().filter(|one| !one.block.old.is_empty()) {
        if starts.last() != Some(&one.first) {
            starts.push(one.first);
        }
    }
    for (index, start) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(range.end);
        if end <= *start {
            continue;
        }
        let mut item = ExcerptItem {
            path: file.path.clone(),
            first_line: *start,
            lines: end - start,
            base: Some(Arc::clone(head)),
            ..ExcerptItem::default()
        };
        let (mut added, mut removed) = (0, 0);
        for one in placed
            .iter()
            .filter(|one| one.first >= *start && one.first < end)
        {
            let block = one.block;
            if !block.old.is_empty() {
                item.above = block.old.clone();
            }
            added += block.added.len();
            removed += block.old.len();
            // A removal drawn above a line it was not above cannot be put back there.
            if one.first == block.new.start {
                item.changes.push(LineChange {
                    offset: block.new.start - start,
                    old: block.old.clone(),
                    new: block.added.clone(),
                });
            }
        }
        if added + removed > 0 {
            item.note = Some(format!("+{added} -{removed}"));
        }
        into.push(item);
    }
}
