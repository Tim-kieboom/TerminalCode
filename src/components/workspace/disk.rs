//! Keeping documents in step with their files: noticing that a file changed
//! under an open document, and refusing to overwrite such a change by accident.

use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::documents::format_new_file;
use super::{DocumentId, SaveHygiene, Workspace, canonical};
use crate::buffer::{Buffer, DiskChange, Encoding, FileError, Selection, Selections};

/// What was done about a document whose file changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DiskEvent {
    /// The document had no edits of its own and took the new contents.
    Reloaded(String),
    /// The file changed but the document has unsaved edits. They are kept;
    /// saving will ask before overwriting the file.
    Conflict(String),
    /// The file is gone. The document keeps its text.
    Deleted(String),
    /// The file became read-only (`true`) or writable again (`false`), by a
    /// change of its permissions. The tab's note follows.
    ReadOnly(String, bool),
    /// The file could not be read.
    Unreadable(String),
}

/// What saving a document did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SaveOutcome {
    Saved,
    /// The file changed on disk since the document read it, so nothing was
    /// written. Saving again overwrites it.
    NeedsConfirmation(String),
    /// The file was deleted since the document read it, so nothing was written.
    /// Saving again recreates it (in the folder it was in, which must exist).
    FileDeleted(String),
}

impl Workspace {
    /// Looks at every document whose file is in `changed` and brings it in
    /// step: reloads it if it has no edits, flags a conflict if it has.
    /// A change already reported is not reported again.
    pub(crate) fn check_disk(&mut self, changed: &[PathBuf]) -> Vec<DiskEvent> {
        // A report can name thousands of files (a branch switch), and resolving a
        // path asks the file system. Only the paths with the name of an open
        // document's file can be that file, so only those are resolved.
        let open: Vec<(DocumentId, PathBuf)> = self
            .documents
            .iter()
            .filter_map(|(id, doc)| Some((*id, canonical(doc.buffer.path()?))))
            .collect();

        let names: HashSet<&OsStr> = open
            .iter()
            .filter_map(|(_, path)| path.file_name())
            .collect();

        let changed: HashSet<PathBuf> = changed
            .iter()
            .filter(|path| path.file_name().is_some_and(|name| names.contains(name)))
            .map(|path| canonical(path))
            .collect();

        let mut affected: Vec<DocumentId> = open
            .into_iter()
            .filter(|(_, path)| changed.contains(path))
            .map(|(id, _)| id)
            .collect();

        affected.sort();
        affected
            .into_iter()
            .filter_map(|id| self.check_document(id))
            .collect()
    }

    fn check_document(&mut self, id: DocumentId) -> Option<DiskEvent> {
        let doc = self.documents.get_mut(&id)?;
        let read_only = doc.buffer.sync_read_only();
        let permissions = (read_only != doc.read_only)
            .then(|| DiskEvent::ReadOnly(file_name(&doc.buffer), read_only));
        doc.read_only = read_only;
        self.check_content(id).or(permissions)
    }

    fn check_content(&mut self, id: DocumentId) -> Option<DiskEvent> {
        let doc = self.documents.get_mut(&id)?;
        let name = file_name(&doc.buffer);
        let change = match doc.buffer.disk_change() {
            Ok(change) => change,
            Err(error) => return Some(DiskEvent::Unreadable(error.to_string())),
        };
        let Some(change) = change else {
            doc.warned = None;
            return None;
        };
        if doc.warned == Some(change) {
            return None;
        }
        match change {
            DiskChange::Deleted => {
                doc.warned = Some(change);
                Some(DiskEvent::Deleted(name))
            }
            DiskChange::Modified(_) if doc.buffer.is_dirty() => {
                doc.warned = Some(change);
                Some(DiskEvent::Conflict(name))
            }
            DiskChange::Modified(_) => match self.reload_document(id) {
                Ok(()) => Some(DiskEvent::Reloaded(name)),
                Err(error) => Some(DiskEvent::Unreadable(error.to_string())),
            },
        }
    }

    /// Replaces a document's text with its file and moves every view's cursor
    /// to the nearest place that still exists (the line and column it was on,
    /// clamped).
    fn reload_document(&mut self, id: DocumentId) -> Result<(), FileError> {
        self.reload_document_as(id, None)
    }

    /// [`Workspace::reload_document`], reading the file as `encoding` when one is asked for
    /// (and as it announces itself otherwise).
    pub(super) fn reload_document_as(
        &mut self,
        id: DocumentId,
        encoding: Option<Encoding>,
    ) -> Result<(), FileError> {
        let Some(doc) = self.documents.get_mut(&id) else {
            return Ok(());
        };
        match encoding {
            Some(encoding) => doc.buffer.reload_as(encoding)?,
            None => {
                doc.buffer.reload()?;
                // A file that is still empty stays in the project's format.
                format_new_file(&mut doc.buffer, &doc.rules);
            }
        }
        doc.reloads += 1;
        doc.warned = None;
        doc.last_editor = None;

        let buffer = &doc.buffer;
        for tab in self.panes.iter_mut().flat_map(|pane| pane.tabs.iter_mut()) {
            if tab.document != id {
                continue;
            }
            let selection = *tab.view.selections().primary();
            let clamped = Selection::new(
                buffer.clamp_position(selection.anchor()),
                buffer.clamp_position(selection.head()),
            );
            tab.view
                .follow_remote_edit(Selections::single(clamped), buffer.version());
        }
        Ok(())
    }

    /// Writes document `id` to its file, unless the file changed on disk since
    /// the document read it: then nothing is written and the next save of the
    /// same document, with nothing else done in between, overwrites it. A
    /// document that is no longer open counts as saved.
    pub(crate) fn save_document(&mut self, id: DocumentId) -> Result<SaveOutcome, FileError> {
        let Some(doc) = self.documents.get_mut(&id) else {
            return Ok(SaveOutcome::Saved);
        };
        if doc.buffer.path().is_none() && doc.buffer.is_read_only() {
            return Err(FileError::DefaultsCopy {
                name: file_name(&doc.buffer),
            });
        }
        if let Some(error) = doc.buffer.read_only_error() {
            doc.read_only = true;
            doc.buffer.set_read_only(true);
            self.confirm_overwrite = None;
            return Err(error);
        }
        let confirmed = self.confirm_overwrite == Some(id);
        let change = doc.buffer.disk_change()?;
        if matches!(change, Some(DiskChange::Deleted))
            && let Some(error) = doc.buffer.folder_gone()
        {
            self.confirm_overwrite = None;
            return Err(error);
        }
        if change.is_some() && !confirmed {
            self.confirm_overwrite = Some(id);
            let name = file_name(&doc.buffer);
            return Ok(match change {
                Some(DiskChange::Deleted) => SaveOutcome::FileDeleted(name),
                _ => SaveOutcome::NeedsConfirmation(name),
            });
        }
        self.confirm_overwrite = None;
        self.tidy_before_save(id);
        let Some(doc) = self.documents.get_mut(&id) else {
            return Ok(SaveOutcome::Saved);
        };
        doc.buffer.save()?;
        doc.saves += 1;
        doc.warned = None;
        self.note_saved_in_excerpts(id);
        Ok(SaveOutcome::Saved)
    }

    /// Makes the tidying the settings ask for in document `id`, as one undo step, so the buffer
    /// is what is written. A document no tab shows is written as it is.
    fn tidy_before_save(&mut self, id: DocumentId) {
        let Some(doc) = self.documents.get(&id) else {
            return;
        };
        // What the project's `.editorconfig` says about the file wins over the settings.
        let hygiene = SaveHygiene {
            trim_trailing_whitespace: doc
                .rules
                .trim_trailing_whitespace
                .unwrap_or(self.hygiene.trim_trailing_whitespace),
            insert_final_newline: doc
                .rules
                .insert_final_newline
                .unwrap_or(self.hygiene.insert_final_newline),
        };
        if !hygiene.is_on() {
            return;
        }
        let text = doc.buffer.snapshot().to_string();
        let line_ending = doc.buffer.line_ending().as_str();
        let plan = hygiene.plan(&text, line_ending);
        if plan.is_empty() {
            return;
        }
        let replacements: Vec<(std::ops::Range<usize>, &str)> = plan
            .iter()
            .map(|(range, written)| (range.clone(), written.as_str()))
            .collect();
        // A tidying that cannot be made leaves the text as it is: the save goes on.
        let _ = self.edit_document(id, |editor| {
            editor.replace_ranges_keeping_selections(&replacements)
        });
    }

    /// [`Workspace::save_document`] for the focused pane's active tab.
    pub(crate) fn save_active(&mut self) -> Result<SaveOutcome, FileError> {
        let Some(tab) = self.active_tab() else {
            return Ok(SaveOutcome::Saved);
        };
        let id = tab.document;
        self.save_document(id)
    }

    /// The directories that hold the open documents' files, without
    /// duplicates; the places to watch for outside changes.
    pub(crate) fn directories(&self) -> Vec<PathBuf> {
        let dirs: BTreeSet<PathBuf> = self
            .documents
            .values()
            .filter_map(|doc| doc.buffer.path())
            .map(|path| {
                canonical(path)
                    .parent()
                    .map_or_else(|| Path::new(".").to_path_buf(), Path::to_path_buf)
            })
            .collect();
        dirs.into_iter().collect()
    }

    /// Changes whenever a document is opened or closed.
    pub(crate) fn documents_version(&self) -> u64 {
        self.docs_version
    }
}

/// The file's name, without the modified marker the tab shows.
fn file_name(buffer: &Buffer) -> String {
    let name = buffer.path().and_then(Path::file_name);
    match (name, buffer.title()) {
        (Some(name), _) => name.to_string_lossy().into_owned(),
        (None, Some(title)) => title.to_owned(),
        (None, None) => "[no name]".to_owned(),
    }
}

impl Workspace {
    /// Looks at the file of the active tab, which may have changed without any
    /// report (a missed event): the same check as for a reported change.
    pub(crate) fn check_active_disk(&mut self) -> Option<DiskEvent> {
        let id = self.active_tab()?.document;
        self.check_document(id)
    }

    /// Looks at the file of every open document, for when the editor has been
    /// out of sight and anything may have changed.
    pub(crate) fn check_all_disk(&mut self) -> Vec<DiskEvent> {
        let mut ids: Vec<DocumentId> = self.documents.keys().copied().collect();
        ids.sort();
        ids.into_iter()
            .filter_map(|id| self.check_document(id))
            .collect()
    }

    /// The file of the active tab and how its document stands, when it has a file.
    pub(crate) fn active_file(&self) -> Option<crate::app::ActiveFile> {
        let doc = self.documents.get(&self.active_document_id()?)?;
        Some(crate::app::ActiveFile {
            path: doc.buffer.path()?.to_path_buf(),
            modified: doc.buffer.is_dirty(),
            saves: doc.saves,
            reloads: doc.reloads,
        })
    }

    /// What the active tab is, for noticing that another one came to the front.
    pub(crate) fn active_view(&self) -> Option<super::ViewId> {
        self.active_tab().map(|tab| tab.id)
    }

    /// How a document's tab says its file changed under it: nothing, or a word.
    pub(super) fn disk_note(&self, id: DocumentId) -> &'static str {
        match self.documents.get(&id).and_then(|doc| doc.warned) {
            Some(DiskChange::Deleted) => " [deleted]",
            Some(DiskChange::Modified(_)) => " [changed]",
            None => "",
        }
    }
}

/// A document as a language server is told about it.
#[derive(Debug, Clone)]
pub(crate) struct LspDocument {
    pub(crate) id: DocumentId,
    pub(crate) path: PathBuf,
    pub(crate) text: ropey::Rope,
    pub(crate) version: u64,
    pub(crate) saves: u64,
    pub(crate) reloads: u64,
}

impl Workspace {
    /// Every open document that has a file, in order, as it is now. Cheap: the
    /// text is shared, not copied.
    pub(crate) fn lsp_documents(&self) -> Vec<LspDocument> {
        let mut ids: Vec<DocumentId> = self.documents.keys().copied().collect();
        ids.sort();
        ids.into_iter()
            .filter_map(|id| {
                let doc = self.documents.get(&id)?;
                Some(LspDocument {
                    id,
                    path: doc.buffer.path()?.to_path_buf(),
                    text: doc.buffer.snapshot(),
                    version: doc.buffer.version(),
                    saves: doc.saves,
                    reloads: doc.reloads,
                })
            })
            .collect()
    }
}

impl Workspace {
    /// The document of the tab in front in the focused pane.
    pub(crate) fn active_document_id(&self) -> Option<DocumentId> {
        self.active_tab().map(|tab| tab.document)
    }
}
