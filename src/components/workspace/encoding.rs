//! The encoding and the line ending of a document: reading its file again as another
//! encoding, saving it as another, and converting its line breaks.

use std::ops::Range;

use super::Workspace;
use super::disk::SaveOutcome;
use crate::buffer::{Encoding, FileError, LineEnding};

/// Why a file could not be read again as another encoding.
#[derive(Debug)]
pub(crate) enum ReopenError {
    /// There is no file to read.
    NoFile,
    /// The document has edits that reading the file again would throw away.
    Unsaved,
    File(FileError),
}

impl std::fmt::Display for ReopenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoFile => write!(f, "this document has no file to read again"),
            Self::Unsaved => write!(
                f,
                "this document has unsaved changes, which reading the file again would throw away; save or undo them first"
            ),
            Self::File(error) => write!(f, "{error}"),
        }
    }
}

impl Workspace {
    /// The encoding and the line ending of the active document, as the status bar says them.
    pub(crate) fn active_format_label(&self) -> Option<String> {
        let buffer = &self.documents.get(&self.active_document_id()?)?.buffer;
        Some(format!(
            "{}  {}",
            buffer.encoding().label(),
            buffer.line_ending().label()
        ))
    }

    /// The encoding of the active document.
    pub(crate) fn active_encoding(&self) -> Option<Encoding> {
        let id = self.active_document_id()?;
        Some(self.documents.get(&id)?.buffer.encoding())
    }

    /// Reads the active document's file again as `encoding`. Nothing is converted: the text
    /// is what those bytes mean in that encoding.
    pub(crate) fn reopen_active_as(&mut self, encoding: Encoding) -> Result<(), ReopenError> {
        let id = self.active_document_id().ok_or(ReopenError::NoFile)?;
        let doc = self.documents.get(&id).ok_or(ReopenError::NoFile)?;
        if doc.buffer.path().is_none() {
            return Err(ReopenError::NoFile);
        }
        if doc.buffer.is_dirty() {
            return Err(ReopenError::Unsaved);
        }
        self.reload_document_as(id, Some(encoding))
            .map_err(ReopenError::File)
    }

    /// Saves the active document as `encoding`. A character the encoding cannot hold refuses
    /// the save and leaves the document (and its file) as they were.
    pub(crate) fn save_active_as(&mut self, encoding: Encoding) -> Result<SaveOutcome, FileError> {
        let id = self.active_document_id();
        let Some(doc) = id.and_then(|id| self.documents.get_mut(&id)) else {
            return Ok(SaveOutcome::Saved);
        };
        let before = doc.buffer.encoding();
        doc.buffer.set_encoding(encoding);
        let outcome = self.save_active();
        // A save that did not happen leaves the encoding as it was.
        if !matches!(outcome, Ok(SaveOutcome::Saved))
            && let Some(doc) = id.and_then(|id| self.documents.get_mut(&id))
        {
            doc.buffer.set_encoding(before);
        }
        outcome
    }

    /// Makes every line break of the active document `target`, as one undo step with the
    /// cursors kept. How many line breaks changed; `None` when there is no document.
    pub(crate) fn convert_line_endings(&mut self, target: LineEnding) -> Option<usize> {
        let id = self.active_document_id()?;
        let text = self.documents.get(&id)?.buffer.snapshot().to_string();
        let plan = line_ending_plan(&text, target);
        if !plan.is_empty() {
            let replacements: Vec<(Range<usize>, &str)> = plan
                .iter()
                .map(|range| (range.clone(), target.as_str()))
                .collect();
            self.edit_document(id, |editor| {
                editor.replace_ranges_keeping_selections(&replacements)
            })?
            .ok()?;
        }
        self.documents.get_mut(&id)?.buffer.set_line_ending(target);
        Some(plan.len())
    }
}

/// The line breaks of `text` that are not `target`, as the ranges to replace.
fn line_ending_plan(text: &str, target: LineEnding) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut plan = Vec::new();
    for (at, byte) in bytes.iter().enumerate() {
        if *byte != b'\n' {
            continue;
        }
        let crlf = at > 0 && bytes[at - 1] == b'\r';
        match (target, crlf) {
            (LineEnding::Lf, true) => plan.push(at - 1..at + 1),
            (LineEnding::Crlf, false) => plan.push(at..at + 1),
            _ => {}
        }
    }
    plan
}
