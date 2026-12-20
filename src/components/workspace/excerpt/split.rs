//! The split mode of an excerpt tab, for the changes view: each snippet is drawn as the old text
//! (from `HEAD`) on the left and the document on the right, the changes lined up row for row as
//! in a diff tab (see [`Alignment`]), where the shorter side has filler rows. The right side is
//! the real document, edited as usual; the left side is a locked copy of the file in `HEAD`.
//!
//! The alignment is of the whole file against its old text (worked out again when the document
//! changes), and a snippet is the rows from just after the line above it to its own last line, so
//! the old lines of a change are in the rows of the snippet that holds the change.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use super::{ExcerptItem, ExcerptTab, Workspace, lines_of};
use crate::buffer::Buffer;
use crate::git::{Alignment, MAX_DIFF_BYTES, MAX_DIFF_LINES, Side, hash_lines, line_hashes};
use crate::ids::DocumentId;
use crate::syntax::{DocumentSyntax, MAX_RANGES, Output, SyntaxWorker, merge_ranges};

/// The old text of a file.
#[derive(Debug)]
pub(super) struct Base {
    pub(super) buffer: Buffer,
    hashes: Vec<u64>,
    /// The colors of the old text.
    pub(super) syntax: DocumentSyntax,
}

impl Base {
    fn new(text: &str, item: &ExcerptItem, key: u64) -> Self {
        let name = file_name(item);
        // A file that is all new has no old lines at all, not one empty one.
        let hashes = match text.is_empty() {
            true => Vec::new(),
            false => hash_lines(text),
        };
        Self {
            buffer: Buffer::defaults_copy(text, format!("{name} (HEAD)")),
            hashes,
            syntax: DocumentSyntax::new(key).with_language_of(&item.path),
        }
    }
}

/// How the old text and a document line up, as of a version of the document.
#[derive(Debug)]
pub(super) struct Aligned {
    version: u64,
    alignment: Arc<Alignment>,
}

/// The rows a snippet takes in the alignment and the alignment itself.
pub(super) type SplitRows = (Range<usize>, Arc<Alignment>);

impl ExcerptTab {
    /// Reads the old text of the loaded snippets that have one and lines it up with their
    /// documents, where that is not done for the version of the document there is now.
    pub(super) fn prepare_split(
        &mut self,
        documents: &HashMap<DocumentId, super::Document>,
        keys: &mut Vec<u64>,
    ) {
        if !self.split {
            return;
        }
        for snippet in &self.snippets {
            let (Some(loaded), Some(text)) = (&snippet.loaded, &snippet.item.base) else {
                continue;
            };
            let Some(document) = documents.get(&loaded.document) else {
                continue;
            };
            if !self.bases.contains_key(&snippet.item.path) {
                let Some(key) = keys.pop() else {
                    continue;
                };
                self.bases.insert(
                    snippet.item.path.clone(),
                    Base::new(text, &snippet.item, key),
                );
            }
            let Some(base) = self.bases.get(&snippet.item.path) else {
                continue;
            };
            let buffer = &document.buffer;
            let current = self
                .aligned
                .get(&loaded.document)
                .is_some_and(|aligned| aligned.version == buffer.version());
            if current {
                continue;
            }
            if buffer.len_lines() > MAX_DIFF_LINES || buffer.len_bytes() > MAX_DIFF_BYTES {
                self.aligned.remove(&loaded.document);
                continue;
            }
            let alignment = Arc::new(Alignment::new(&base.hashes, &line_hashes(buffer)));
            self.aligned.insert(
                loaded.document,
                Aligned {
                    version: buffer.version(),
                    alignment,
                },
            );
        }
    }

    /// The rows snippet `index` takes when it is drawn split, and how they line up; `None` when
    /// it is not (not split, not read yet, no old text, or a file too large to compare).
    pub(super) fn split_rows(
        &self,
        index: usize,
        documents: &HashMap<DocumentId, super::Document>,
    ) -> Option<SplitRows> {
        if !self.split {
            return None;
        }
        let snippet = self.snippets.get(index)?;
        let loaded = snippet.loaded.as_ref()?;
        snippet.item.base.as_ref()?;
        let alignment = &self.aligned.get(&loaded.document)?.alignment;
        let buffer = &documents.get(&loaded.document)?.buffer;
        let lines = lines_of(buffer, &loaded.bytes);
        // From the row after the line above the snippet: the old lines of a change at its start
        // are in the rows before its first line.
        let start = match lines.start {
            0 => 0,
            line => alignment.row_of(Side::New, line - 1) + 1,
        };
        let end = alignment.row_of(Side::New, lines.end - 1) + 1;
        Some((start..end.max(start + 1), Arc::clone(alignment)))
    }

    /// How many old texts the loaded snippets need that are not read yet.
    pub(super) fn missing_bases(&self) -> usize {
        let mut paths: Vec<&std::path::PathBuf> = self
            .snippets
            .iter()
            .filter(|snippet| snippet.loaded.is_some() && snippet.item.base.is_some())
            .map(|snippet| &snippet.item.path)
            .filter(|path| !self.bases.contains_key(*path))
            .collect();
        paths.sort();
        paths.dedup();
        paths.len()
    }

    /// The keys the colors of the old texts are asked for by.
    pub(in crate::components::workspace) fn base_keys(&self) -> Vec<u64> {
        self.bases.values().map(|base| base.syntax.key()).collect()
    }

    /// The old text of the file of `item`, when it was read.
    pub(super) fn base_of(&self, item: &ExcerptItem) -> Option<&Base> {
        self.bases.get(&item.path)
    }

    /// How many rows a snippet not read yet is expected to take besides its lines: the old lines
    /// that are more than the new ones they replace.
    pub(super) fn extra_rows(item: &ExcerptItem) -> usize {
        item.changes
            .iter()
            .map(|change| change.old.len().saturating_sub(change.new.len()))
            .sum()
    }
}

fn file_name(item: &ExcerptItem) -> String {
    item.path.file_name().map_or_else(
        || item.path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The lines of the old side in the rows `rows` of `alignment`.
pub(super) fn old_lines_in(alignment: &Alignment, rows: &Range<usize>) -> Option<Range<usize>> {
    let lines = rows
        .clone()
        .filter_map(|row| alignment.line_at(Side::Old, row));
    let (first, last) = lines.fold((usize::MAX, 0), |(first, last), line| {
        (first.min(line), last.max(line))
    });
    (first != usize::MAX).then_some(first..last + 1)
}

impl ExcerptTab {
    /// Asks the syntax worker for the colors of the part of each old text that is on screen.
    fn update_old_syntax(&mut self, worker: &SyntaxWorker) -> Vec<String> {
        let mut errors = Vec::new();
        for (path, base) in &mut self.bases {
            let ranges: Vec<Range<usize>> = self
                .snippets
                .iter()
                .filter(|snippet| snippet.item.path == *path)
                .filter_map(|snippet| snippet.old_lines.clone())
                .map(|lines| {
                    base.buffer.line_start_byte(lines.start)..base.buffer.line_start_byte(lines.end)
                })
                .collect();
            if ranges.is_empty() {
                continue;
            }
            let ranges = merge_ranges(ranges, MAX_RANGES);
            base.syntax.update(&base.buffer, &ranges, worker);
            if let Some(error) = base.syntax.take_error() {
                errors.push(format!(
                    "{}: {error}",
                    base.buffer.title().unwrap_or("HEAD")
                ));
            }
        }
        errors
    }
}

impl Workspace {
    /// Asks the syntax worker for the colors of the old side of the split excerpt tabs on screen.
    pub(in crate::components::workspace) fn refresh_old_side_highlights(
        &mut self,
        worker: &SyntaxWorker,
    ) -> Vec<String> {
        let mut errors = Vec::new();
        for pane in &mut self.panes {
            let Some(tab) = pane.tabs.get_mut(pane.active) else {
                continue;
            };
            if let Some(excerpt) = tab.excerpt.as_deref_mut() {
                errors.extend(excerpt.update_old_syntax(worker));
            }
        }
        errors
    }

    /// Hands the colors the worker made to the old text they are for. `None` when no excerpt
    /// tab has it.
    pub(in crate::components::workspace) fn accept_old_side_highlights(
        &mut self,
        output: Output,
    ) -> Option<bool> {
        let base = self
            .panes
            .iter_mut()
            .flat_map(|pane| &mut pane.tabs)
            .filter_map(|tab| tab.excerpt.as_deref_mut())
            .flat_map(|excerpt| excerpt.bases.values_mut())
            .find(|base| base.syntax.key() == output.key)?;
        Some(base.syntax.accept(output))
    }

    /// Whether the colors of an old text of an excerpt tab are still to come.
    #[cfg(test)]
    pub(in crate::components::workspace) fn old_side_is_waiting(&self) -> bool {
        self.panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .filter_map(|tab| tab.excerpt.as_deref())
            .flat_map(|excerpt| excerpt.bases.values())
            .any(|base| base.syntax.is_waiting())
    }

    /// Has every old text of an excerpt tab ask the worker for its colors again.
    pub(in crate::components::workspace) fn restart_old_side_highlights(&mut self) {
        for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
            if let Some(excerpt) = tab.excerpt.as_deref_mut() {
                for base in excerpt.bases.values_mut() {
                    base.syntax.start_over();
                }
            }
        }
    }
}
