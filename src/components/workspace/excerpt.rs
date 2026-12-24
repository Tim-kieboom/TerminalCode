//! A tab that shows snippets (line ranges) of several documents, one below the other, each in
//! a title line of its own. The snippets are the real documents: an edit goes straight into the
//! document, and undo and redo act on the document the cursor is in.
//!
//! The tab keeps `document` and `view` of the snippet the cursor is in, so everything that
//! works on the active tab (editing, undo, saving, the status bar, the language server) works
//! on that snippet without knowing about excerpts. The views of the other snippets are parked
//! in their snippet, and swapped in when the cursor moves there.
//!
//! A snippet is kept as the bytes from the start of its first line to the end of its last,
//! moved along by every edit of its document, so it grows and shrinks with its lines. A
//! document is opened when its snippet comes into view; until then the snippet has the
//! height it was listed with.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::widgets::Paragraph;

mod revert;
mod split;

use super::{Document, Tab, Workspace};
use crate::app::state::{AppState, Focus};
use crate::buffer::{Buffer, EditInfo, Position};
use crate::components::editor::render as editor_render;
use crate::components::editor::{EditorRef, Motion, Scroll, ViewState, display_name};
use crate::git::Side as DiffSide;
use crate::ids::DocumentId;
use crate::syntax::DocumentSyntax;
use crate::ui::ComponentKind;
use crate::ui::pane_frame::{BorderStyle, FrameSpec, PaneFrame, Side, Title};
use crate::ui::theme::Theme;

/// The rows the frame of a snippet takes besides its lines: the top border, which has the title.
/// How many rows a wheel notch scrolls an excerpt tab, as in an editor.
const WHEEL_ROWS: isize = 3;
const FRAME_ROWS: u16 = 1;

/// How long after a save the snippets of the file are dropped as soon as their problems are
/// gone: a checker may take a while to say so.
const AFTER_SAVE: Duration = Duration::from_secs(60);

/// How often the list of problems is looked at while that waits.
const CHECK_EVERY: Duration = Duration::from_millis(300);

/// The least room worth drawing a snippet in: its frame and one line.
const MIN_ROOM: u16 = FRAME_ROWS + 1;

/// What [`Workspace::drop_fixed_snippets`] did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Dropped {
    /// How many snippets were dropped.
    pub(crate) snippets: usize,
    /// How many tabs were closed because none was left.
    pub(crate) closed_tabs: usize,
}

/// One entry of the list an excerpt tab is made from: some lines of a file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ExcerptItem {
    pub(crate) path: PathBuf,
    /// The first line of the snippet, counted from 0.
    pub(crate) first_line: usize,
    /// How many lines it has, which is its height until the file is read.
    pub(crate) lines: usize,
    /// What its title line says besides the file and the lines (the problem, for the error
    /// view).
    pub(crate) note: Option<String>,
    /// Lines of the old text that are gone, drawn in red under the title line, above the first
    /// line of the snippet. They are not in the document: the cursor never stops on them.
    pub(crate) above: Vec<String>,
    /// The changes the snippet shows, for reverting one (the changes view).
    pub(crate) changes: Vec<LineChange>,
    /// The text of the file in `HEAD`, for the split view's old side (an empty text for a file
    /// that is all new).
    pub(crate) base: Option<Arc<str>>,
    /// The file is gone from the disk, or only moved and has no change to show: the snippet is
    /// `above` alone (the lines that are gone, if any), there is no document and the cursor
    /// never goes there.
    pub(crate) deleted: bool,
    /// The text the snippet is made of when it is not a file on the disk (a file as a commit
    /// had it): a read-only document of its own, with no path.
    pub(crate) snapshot: Option<Snapshot>,
}

/// A file as it was at some point of its history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Snapshot {
    /// What the title line calls the file.
    pub(crate) title: String,
    pub(crate) text: Arc<str>,
}

/// A stretch of the lines of a snippet that replaced lines of the old text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LineChange {
    /// Where its first line is, counted from the first line of the snippet.
    pub(crate) offset: usize,
    /// The lines it replaced (the red lines).
    pub(crate) old: Vec<String>,
    /// The lines it is made of, as they were when the list was made.
    pub(crate) new: Vec<String>,
}

/// What an excerpt tab was made from, which is how it is made again on a refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExcerptSource {
    /// A list made by hand (the palette's demo).
    Demo,
    /// The problems the language servers published.
    Errors,
    /// The files changed against `HEAD`.
    Changes,
    /// What one commit changed (read-only).
    Commit,
}

impl ExcerptSource {
    fn name(self) -> &'static str {
        match self {
            Self::Demo => "Excerpts",
            Self::Errors => "Errors",
            Self::Changes => "Changes",
            Self::Commit => "Commit",
        }
    }
}

/// The state of an excerpt tab.
#[derive(Debug)]
pub(super) struct ExcerptTab {
    source: ExcerptSource,
    snippets: Vec<Snippet>,
    /// The snippet the cursor is in; its document and view are the tab's own.
    active: usize,
    /// What the tab is called when that is not the source's name and the number of snippets (a
    /// commit: its hash and subject).
    title: Option<String>,
    /// The first snippet drawn.
    first: usize,
    /// How many rows of the body of the first snippet are scrolled off (its title line stays
    /// at the top): the tab scrolls by rows, through a snippet taller than the pane too.
    inner: usize,
    /// The heights the snippets had (as if none were scrolled) at the last layout, which is
    /// what the wheel counts rows with.
    heights: Vec<u16>,
    /// Where the snippets drawn are on screen, as of the last layout pass.
    shown: Vec<(usize, Rect)>,
    /// The snippet and place the cursor was at when last looked at.
    seen: Option<(usize, Position)>,
    /// The documents saved lately, and when: their snippets are dropped once the problems in
    /// them are gone.
    saved: Vec<(DocumentId, Instant)>,
    /// When the list of problems was last looked at for that.
    checked: Option<Instant>,
    /// Whether the next layout scrolls to the active snippet: the cursor moved since. The
    /// wheel clears it, so that it can scroll the cursor out of view.
    follow: bool,
    /// Whether a snippet with an old text is drawn as the old text on the left and the document
    /// on the right (see `split.rs`).
    split: bool,
    /// The old text of each file there is one of, when split.
    bases: HashMap<PathBuf, split::Base>,
    /// How each document lines up with its old text, when split.
    aligned: HashMap<DocumentId, split::Aligned>,
}

#[derive(Debug)]
struct Snippet {
    item: ExcerptItem,
    /// What was read of the file; `None` until its snippet is in view.
    loaded: Option<Loaded>,
    /// Why the file could not be read.
    failure: Option<String>,
    /// The view of the old side, when split.
    old_view: ViewState,
    /// The lines of the old text the snippet shows, as of the last layout (for their colors).
    old_lines: Option<Range<usize>>,
}

#[derive(Debug)]
struct Loaded {
    document: DocumentId,
    /// From the start of the first line to the end of the last, without its line break.
    bytes: Range<usize>,
    /// The view of the snippet while the cursor is in another one; empty while it is the
    /// active one, whose view is the tab's.
    view: ViewState,
    /// The version of the document when it was read: a document that has another since was
    /// edited after the list was made.
    version: u64,
}

/// Which way the cursor leaves a snippet.
#[derive(Debug, Clone, Copy)]
enum Direction {
    Forward,
    Backward,
}

/// Where the cursor goes when it moves into another snippet.
#[derive(Debug, Clone, Copy)]
enum Entry {
    /// Wherever the cursor of the snippet was: a click is about to place it.
    Keep,
    /// The first line, from the left: `down` came from the snippet above.
    Top,
    /// The last line, as far right as `column` allows: `up` came from the snippet below.
    Bottom { column: usize },
}

impl ExcerptTab {
    /// Whether the tab holds a snippet of `document`, and how many.
    pub(super) fn holds(&self, document: DocumentId) -> usize {
        self.loaded()
            .filter(|loaded| loaded.document == document)
            .count()
    }

    /// The documents the tab holds a snippet of, each once.
    pub(super) fn documents(&self) -> Vec<DocumentId> {
        let mut documents: Vec<DocumentId> = self.loaded().map(|loaded| loaded.document).collect();
        documents.sort();
        documents.dedup();
        documents
    }

    /// The part of each loaded document the tab shows, for its colors.
    pub(super) fn byte_ranges(&self) -> impl Iterator<Item = (DocumentId, Range<usize>)> + '_ {
        self.loaded()
            .map(|loaded| (loaded.document, loaded.bytes.clone()))
    }

    /// How many snippets the tab has.
    pub(super) fn len(&self) -> usize {
        self.snippets.len()
    }

    fn loaded(&self) -> impl Iterator<Item = &Loaded> {
        self.snippets
            .iter()
            .filter_map(|snippet| snippet.loaded.as_ref())
    }

    /// Moves the snippets of `document` along with an edit of it.
    fn follow(&mut self, document: DocumentId, edits: &[EditInfo]) {
        for loaded in self.snippets.iter_mut().filter_map(|s| s.loaded.as_mut()) {
            if loaded.document != document {
                continue;
            }
            for info in edits {
                loaded.bytes = remap(&loaded.bytes, info);
            }
        }
    }

    /// How many rows the snippet takes: its lines and its frame.
    fn height(&self, index: usize, documents: &HashMap<DocumentId, Document>) -> u16 {
        let snippet = &self.snippets[index];
        if let Some((rows, _)) = self.split_rows(index, documents) {
            return u16::try_from(rows.len())
                .unwrap_or(u16::MAX)
                .saturating_add(FRAME_ROWS);
        }
        let lines = match &snippet.loaded {
            Some(loaded) => documents.get(&loaded.document).map_or(1, |document| {
                let range = lines_of(&document.buffer, &loaded.bytes);
                range.end - range.start
            }),
            None if snippet.item.deleted => 0,
            None => snippet.item.lines.max(1),
        };
        // Split, the old lines are in the rows of the alignment; before the file is read the
        // snippet is as tall as it is going to be.
        let expects_split = self.split && snippet.loaded.is_none() && snippet.item.base.is_some();
        let above = match expects_split {
            true => Self::extra_rows(&snippet.item),
            false => snippet.item.above.len(),
        };
        u16::try_from(lines + above)
            .unwrap_or(u16::MAX)
            .saturating_add(FRAME_ROWS)
    }

    /// Which snippets are drawn in `room` rows, with where each starts and its height. The
    /// first one drawn is moved so that the active snippet is among them.
    fn plan(&mut self, room: u16, heights: &[u16]) -> Vec<(usize, u16, u16)> {
        let before = self.first;
        if self.follow {
            self.first = self.first.min(self.active);
        }
        self.first = self.first.min(heights.len().saturating_sub(1));
        while self.follow && self.first < self.active {
            let to_active: u32 = heights[self.first..=self.active]
                .iter()
                .map(|height| u32::from(*height))
                .sum();
            if to_active <= u32::from(room) {
                break;
            }
            self.first += 1;
        }
        self.follow = false;
        self.heights = heights.to_vec();
        // The first snippet shows from its title line and then from row `inner` of its body,
        // at least one row of it.
        if self.first != before {
            self.inner = 0;
        }
        let rows = heights.get(self.first).map_or(0, |height| {
            usize::from(height.saturating_sub(FRAME_ROWS)).max(1)
        });
        self.inner = self.inner.min(rows.saturating_sub(1));

        let mut plan = Vec::new();
        let mut y = 0;
        for (index, height) in heights.iter().enumerate().skip(self.first) {
            let left = room - y;
            if left < MIN_ROOM {
                break;
            }
            let scrolled = match index == self.first {
                true => u16::try_from(self.inner).unwrap_or(u16::MAX),
                false => 0,
            };
            let height = height.saturating_sub(scrolled).min(left);
            plan.push((index, y, height));
            y += height;
        }
        plan
    }

    /// Scrolls by `rows` rows (down when positive) through the bodies of the snippets, the
    /// title of the first one staying where it is.
    fn scroll_rows(&mut self, rows: isize) {
        self.follow = false;
        if self.heights.len() != self.snippets.len() || self.heights.is_empty() {
            let last = self.snippets.len().saturating_sub(1);
            self.first = self.first.saturating_add_signed(rows.signum()).min(last);
            self.inner = 0;
            return;
        }
        let body = |height: &u16| usize::from(height.saturating_sub(FRAME_ROWS)).max(1);
        let before: usize = self.heights[..self.first].iter().map(body).sum();
        let total: usize = self.heights.iter().map(body).sum();
        let mut at = (before + self.inner)
            .saturating_add_signed(rows)
            .min(total.saturating_sub(1));
        for (index, height) in self.heights.iter().enumerate() {
            let rows = body(height);
            if at < rows {
                self.first = index;
                self.inner = at;
                return;
            }
            at -= rows;
        }
    }

    /// The view of snippet `index`, which is the tab's own for the active one.
    fn view_of<'a>(&'a self, index: usize, active_view: &'a ViewState) -> Option<&'a ViewState> {
        if index == self.active {
            return Some(active_view);
        }
        Some(&self.snippets[index].loaded.as_ref()?.view)
    }
}

/// Where the bytes `range` of a text are after `edit`: the start stays before text typed at
/// it, and the end moves after text typed at it, so typing at either end is inside.
fn remap(range: &Range<usize>, edit: &EditInfo) -> Range<usize> {
    let end = &range.end;
    let end = if *end < edit.start_byte || (*end == edit.start_byte && edit.old_end_byte > *end) {
        *end
    } else if *end >= edit.old_end_byte {
        *end - edit.old_end_byte + edit.new_end_byte
    } else {
        edit.new_end_byte
    };
    let start = edit.remap_byte(range.start);
    start..end.max(start)
}

/// The lines `bytes` of `buffer` are in.
fn lines_of(buffer: &Buffer, bytes: &Range<usize>) -> Range<usize> {
    let last = buffer.len_lines().saturating_sub(1);
    let line_of = |byte: usize| {
        buffer
            .byte_to_position(byte.min(buffer.len_bytes()))
            .map_or(last, |position| position.line)
            .min(last)
    };
    line_of(bytes.start)..line_of(bytes.end) + 1
}

impl Workspace {
    /// Opens a tab with a snippet for each of `items`, in the focused pane. The first file is
    /// read now (the cursor starts in it); the others when they come into view. The reason
    /// when there is nothing to show or the first file cannot be read.
    pub(crate) fn open_excerpt(
        &mut self,
        source: ExcerptSource,
        items: Vec<ExcerptItem>,
    ) -> Result<(), String> {
        if items.is_empty() {
            return Err("there is nothing to show in an excerpt tab".to_owned());
        }
        let Some(first) = editable_from(&items, 0) else {
            return Err("there is nothing to edit here: every file is gone".to_owned());
        };
        let loaded = self.load_snippet(&items[first])?;
        let document = loaded.document;
        let start = lines_of(&self.documents[&document].buffer, &loaded.bytes).start;

        self.reset_confirmations();
        let mut view = self.snippet_view();
        view.restore(
            Position::new(start, 0),
            Scroll {
                top: start,
                ..Scroll::default()
            },
        );
        let mut snippets: Vec<Snippet> = items
            .into_iter()
            .map(|item| Snippet {
                item,
                loaded: None,
                failure: None,
                old_view: ViewState::default(),
                old_lines: None,
            })
            .collect();
        snippets[first].loaded = Some(loaded);

        let mut tab = self.new_tab(document, view);
        // Snippets keep the default marks and numbers, this first one like the others.
        tab.view.set_display(Default::default());
        tab.excerpt = Some(Box::new(ExcerptTab {
            source,
            snippets,
            active: first,
            title: None,
            first: 0,
            inner: 0,
            heights: Vec::new(),
            shown: Vec::new(),
            seen: None,
            saved: Vec::new(),
            checked: None,
            follow: true,
            split: false,
            bases: HashMap::new(),
            aligned: HashMap::new(),
        }));
        let pane = self.focused_pane_mut();
        pane.tabs.push(tab);
        pane.active = pane.tabs.len() - 1;
        Ok(())
    }

    /// An empty view for a snippet: no wrapping, since a snippet clips its long lines.
    fn snippet_view(&self) -> ViewState {
        let mut view = ViewState::default();
        view.set_tab_width(self.indent_prefs.size);
        view.set_wrap(false);
        view.set_height_is_free(true);
        view
    }

    /// Opens the file of `item` (or finds it open) and takes its lines.
    fn load_snippet(&mut self, item: &ExcerptItem) -> Result<Loaded, String> {
        if item.deleted {
            return Err(format!("{} is gone from the disk", item.path.display()));
        }
        let document = match &item.snapshot {
            // Not the file on the disk: a document of its own that nothing can change.
            Some(snapshot) => {
                let buffer = Buffer::defaults_copy(&snapshot.text, snapshot.title.clone());
                let document = self.add_document(buffer);
                if let Some(opened) = self.documents.get_mut(&document) {
                    opened.syntax = DocumentSyntax::new(u64::from(document.number()))
                        .with_language_of(&item.path);
                }
                document
            }
            None => match self.document_of_path(&item.path) {
                Some(document) => document,
                None => {
                    let buffer = Buffer::open(&item.path)
                        .map_err(|error| format!("{}: {error}", item.path.display()))?;
                    self.add_document(buffer)
                }
            },
        };
        let buffer = &self.documents[&document].buffer;
        let last = buffer.len_lines().saturating_sub(1);
        let first = item.first_line.min(last);
        let end_line = (first + item.lines.max(1) - 1).min(last);
        let end_content = buffer.line_content(end_line).map_or(0, |line| line.len());
        let bytes = buffer.line_start_byte(first)..buffer.line_start_byte(end_line) + end_content;
        // The cursor starts in the snippet: a view scrolls to its cursor.
        let mut view = self.snippet_view();
        view.restore(Position::new(first, 0), Scroll::default());
        Ok(Loaded {
            document,
            bytes,
            view,
            version: buffer.version(),
        })
    }

    /// Shows the commit view: the tab there is is made again with `items` (another commit may
    /// be shown in it), else a new one is opened, split like a diff. `title` is what the tab is
    /// called.
    pub(crate) fn show_commit(
        &mut self,
        title: String,
        items: Vec<ExcerptItem>,
    ) -> Result<(), String> {
        match self.refresh_excerpt_of(ExcerptSource::Commit, items.clone()) {
            Some(result) => result?,
            None => {
                self.open_excerpt(ExcerptSource::Commit, items)?;
                self.set_excerpt_split(true);
            }
        }
        let pane = self.focused_pane_mut();
        let active = pane.active;
        if let Some(excerpt) = pane
            .tabs
            .get_mut(active)
            .and_then(|tab| tab.excerpt.as_deref_mut())
        {
            excerpt.title = Some(title);
        }
        Ok(())
    }

    /// The changes view, if there is one: puts the cursor in the first snippet of `path` and
    /// shows that tab. False (and nothing changes) when there is no such tab, or the file has
    /// no snippet a cursor can be in (a file that is gone from the disk has none).
    pub(crate) fn show_changes_of(&mut self, path: &std::path::Path) -> bool {
        let found = self.panes.iter().enumerate().find_map(|(pane, p)| {
            p.tabs.iter().enumerate().find_map(|(tab_index, tab)| {
                let excerpt = tab.excerpt.as_deref()?;
                if excerpt.source != ExcerptSource::Changes {
                    return None;
                }
                let index = excerpt
                    .snippets
                    .iter()
                    .position(|snippet| snippet.item.path == path && !snippet.item.deleted)?;
                Some((pane, tab_index, index))
            })
        });
        let Some((pane, tab_index, index)) = found else {
            return false;
        };
        if !self.enter_snippet(pane, tab_index, index, Entry::Top) {
            return false;
        }
        self.focused = self.panes[pane].id;
        self.panes[pane].active = tab_index;
        true
    }

    /// Moves the snippets of `document` in every excerpt tab along with an edit of it.
    pub(super) fn follow_edits_in_excerpts(&mut self, document: DocumentId, edits: &[EditInfo]) {
        for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
            if let Some(excerpt) = tab.excerpt.as_deref_mut() {
                excerpt.follow(document, edits);
            }
        }
    }

    /// The wheel over an excerpt tab: scrolls it by `snippets` notches of rows. Whether the
    /// pane under the cell has one.
    pub(crate) fn scroll_excerpt_at(&mut self, column: u16, row: u16, notches: isize) -> bool {
        let Some(pane) = self.pane_at(column, row) else {
            return false;
        };
        let active = self.panes[pane].active;
        let Some(excerpt) = self.panes[pane]
            .tabs
            .get_mut(active)
            .and_then(|tab| tab.excerpt.as_deref_mut())
        else {
            return false;
        };
        excerpt.scroll_rows(notches * WHEEL_ROWS);
        true
    }

    /// A press on a snippet other than the active one makes it the active one, before the
    /// press places the cursor in it.
    pub(super) fn focus_snippet_at(&mut self, pane: usize, column: u16, row: u16) {
        let tab_index = self.panes[pane].active;
        let excerpt = self.panes[pane]
            .tabs
            .get(tab_index)
            .and_then(|tab| tab.excerpt.as_deref());
        let Some(excerpt) = excerpt else {
            return;
        };
        let hit = excerpt
            .shown
            .iter()
            .find(|(_, rect)| super::contains(*rect, column, row))
            .map(|(index, _)| *index);
        let Some(index) = hit.filter(|index| *index != excerpt.active) else {
            return;
        };
        if excerpt.snippets[index].loaded.is_some() {
            self.enter_snippet(pane, tab_index, index, Entry::Keep);
        }
    }

    /// Shows the whole file of the snippet the cursor is in, in an ordinary tab (the one that
    /// has it, or a new one), with the cursor where it was in the snippet. Whether the tab in
    /// front is an excerpt tab.
    pub(crate) fn open_snippet_file(&mut self) -> bool {
        let Some(tab) = self.active_tab().filter(|tab| tab.excerpt.is_some()) else {
            return false;
        };
        let (document, head) = (tab.document, tab.view.selections().primary().head());
        self.show_file_at(document, head);
        true
    }

    /// A press on the title line of a snippet shows the whole file of it, like
    /// [`Workspace::open_snippet_file`], with the cursor where the snippet has it. Whether the
    /// press was on a title line.
    pub(super) fn open_file_at_title(&mut self, pane: usize, column: u16, row: u16) -> bool {
        let tab_index = self.panes[pane].active;
        let Some(tab) = self.panes[pane].tabs.get(tab_index) else {
            return false;
        };
        let Some(excerpt) = tab.excerpt.as_deref() else {
            return false;
        };
        let hit = excerpt
            .shown
            .iter()
            .find(|(_, rect)| rect.y == row && super::contains(*rect, column, row));
        let Some((index, _)) = hit else {
            return false;
        };
        let Some(loaded) = excerpt.snippets[*index].loaded.as_ref() else {
            return false;
        };
        let Some(view) = excerpt.view_of(*index, &tab.view) else {
            return false;
        };
        let (document, head) = (loaded.document, view.selections().primary().head());
        self.show_file_at(document, head);
        true
    }

    fn show_file_at(&mut self, document: DocumentId, at: Position) {
        self.show_document(document);
        self.with_editor(|editor| editor.go_to(at));
    }

    /// Keys for the old texts the tab at `tab_index` of pane `index` still has to read, which
    /// the colors of each are asked for by.
    fn keys_for_old_texts(&mut self, index: usize, tab_index: usize) -> Vec<u64> {
        let missing = self.panes[index].tabs[tab_index]
            .excerpt
            .as_deref()
            .map_or(0, ExcerptTab::missing_bases);
        (0..missing).map(|_| u64::from(self.take_id())).collect()
    }

    /// Whether the tab in front of the focused pane is an excerpt tab.
    #[cfg(test)]
    pub(crate) fn active_is_excerpt(&self) -> bool {
        self.active_tab().is_some_and(|tab| tab.excerpt.is_some())
    }

    /// Notes that `document` was saved, for the error excerpt tabs that show it.
    pub(super) fn note_saved_in_excerpts(&mut self, document: DocumentId) {
        for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
            let Some(excerpt) = tab.excerpt.as_deref_mut() else {
                continue;
            };
            if excerpt.source != ExcerptSource::Errors || excerpt.holds(document) == 0 {
                continue;
            }
            excerpt.saved.retain(|(saved, _)| *saved != document);
            excerpt.saved.push((document, Instant::now()));
            excerpt.checked = None;
        }
    }

    /// Whether it is time to look at the problems for the snippets whose problems may have been
    /// fixed by a save (see [`Workspace::drop_fixed_snippets`]). Says so at most every
    /// [`CHECK_EVERY`], and only while a save is recent.
    pub(crate) fn fixed_check_due(&mut self, now: Instant) -> bool {
        let mut due = false;
        for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
            let Some(excerpt) = tab.excerpt.as_deref_mut() else {
                continue;
            };
            excerpt
                .saved
                .retain(|(_, at)| now.duration_since(*at) < AFTER_SAVE);
            let waiting = !excerpt.saved.is_empty();
            let looked = excerpt
                .checked
                .is_some_and(|at| now.duration_since(at) < CHECK_EVERY);
            if waiting && !looked {
                excerpt.checked = Some(now);
                due = true;
            }
        }
        due
    }

    /// Drops, from the error excerpt tabs, the snippets of documents saved lately that have
    /// none of `problems` (a file and a line, from 0) in their lines any more. A snippet of a
    /// document with unsaved changes stays. When the cursor was in a dropped snippet it goes
    /// to the next one; a tab with no snippet left is closed.
    pub(crate) fn drop_fixed_snippets(&mut self, problems: &[(PathBuf, usize)]) -> Dropped {
        let at: Vec<(Option<DocumentId>, usize)> = problems
            .iter()
            .map(|(path, line)| (self.document_of_path(path), *line))
            .collect();
        let tabs: Vec<(usize, usize)> = self
            .panes
            .iter()
            .enumerate()
            .flat_map(|(pane, p)| (0..p.tabs.len()).map(move |tab| (pane, tab)))
            .filter(|&(pane, tab)| {
                let excerpt = self.panes[pane].tabs[tab].excerpt.as_deref();
                excerpt.is_some_and(|excerpt| {
                    excerpt.source == ExcerptSource::Errors && !excerpt.saved.is_empty()
                })
            })
            .collect();

        let mut dropped = Dropped::default();
        let mut closing = Vec::new();
        for (pane, tab_index) in tabs {
            let Some(excerpt) = self.panes[pane].tabs[tab_index].excerpt.as_deref() else {
                continue;
            };
            let (mut remaining, mut fixed, mut prefer) = (Vec::new(), 0, None);
            for (index, snippet) in excerpt.snippets.iter().enumerate() {
                let item = self.current_item(snippet);
                if self.is_fixed(excerpt, snippet, &at) {
                    fixed += 1;
                    if index == excerpt.active {
                        prefer = Some(remaining.len());
                    }
                    continue;
                }
                remaining.push(item);
            }
            if fixed == 0 {
                continue;
            }
            if remaining.is_empty() {
                closing.push((pane, tab_index));
                dropped.snippets += fixed;
                continue;
            }
            if self
                .refresh_excerpt_at(pane, tab_index, remaining, prefer)
                .is_ok()
            {
                dropped.snippets += fixed;
            }
        }
        for (pane, tab_index) in closing.into_iter().rev() {
            self.remove_tab(pane, tab_index);
            dropped.closed_tabs += 1;
        }
        dropped
    }

    /// The item of `snippet` with the lines it has now.
    fn current_item(&self, snippet: &Snippet) -> ExcerptItem {
        let mut item = snippet.item.clone();
        if let Some(loaded) = &snippet.loaded {
            let lines = lines_of(&self.documents[&loaded.document].buffer, &loaded.bytes);
            item.first_line = lines.start;
            item.lines = lines.end - lines.start;
        }
        item
    }

    /// Whether `snippet` is of a document saved lately with no problem in its lines.
    fn is_fixed(
        &self,
        excerpt: &ExcerptTab,
        snippet: &Snippet,
        problems: &[(Option<DocumentId>, usize)],
    ) -> bool {
        let Some(loaded) = &snippet.loaded else {
            return false;
        };
        if !excerpt
            .saved
            .iter()
            .any(|(saved, _)| *saved == loaded.document)
        {
            return false;
        }
        let buffer = &self.documents[&loaded.document].buffer;
        let lines = lines_of(buffer, &loaded.bytes);
        let has_problem = problems
            .iter()
            .any(|(document, line)| *document == Some(loaded.document) && lines.contains(line));
        !buffer.is_dirty() && !has_problem
    }

    /// Makes the list of the first excerpt tab made from `source` again, and shows that tab.
    /// `None` when there is no such tab.
    pub(crate) fn refresh_excerpt_of(
        &mut self,
        source: ExcerptSource,
        items: Vec<ExcerptItem>,
    ) -> Option<Result<(), String>> {
        let (pane, tab_index) = self.panes.iter().enumerate().find_map(|(pane, p)| {
            let tab = p.tabs.iter().position(|tab| {
                tab.excerpt
                    .as_deref()
                    .is_some_and(|excerpt| excerpt.source == source)
            })?;
            Some((pane, tab))
        })?;
        let result = self.refresh_excerpt_at(pane, tab_index, items, None);
        if result.is_ok() {
            self.focused = self.panes[pane].id;
            self.panes[pane].active = tab_index;
        }
        Some(result)
    }

    /// Draws the snippets of the excerpt tab in front split (the old text on the left) or not.
    /// Whether the tab in front is an excerpt tab.
    pub(crate) fn set_excerpt_split(&mut self, split: bool) -> bool {
        let pane = self.focused_index();
        let active = self.panes[pane].active;
        let Some(excerpt) = self.panes[pane]
            .tabs
            .get_mut(active)
            .and_then(|tab| tab.excerpt.as_deref_mut())
        else {
            return false;
        };
        excerpt.split = split;
        true
    }

    /// Whether the excerpt tab in front is drawn split; `None` when it is not an excerpt tab.
    pub(crate) fn excerpt_is_split(&self) -> Option<bool> {
        Some(self.active_tab()?.excerpt.as_deref()?.split)
    }

    /// What the excerpt tab in front was made from, when there is one.
    pub(crate) fn excerpt_source(&self) -> Option<ExcerptSource> {
        Some(self.active_tab()?.excerpt.as_deref()?.source)
    }

    /// Makes the snippets of the excerpt tab in front again from `items`. The snippet the
    /// cursor is in stays the active one when the new list has the place the cursor is at
    /// (the cursor stays); otherwise it is the first. A snippet of a document with unsaved
    /// changes that the list no longer has is kept, so that the changes are not lost out of
    /// sight. The documents the tab no longer shows are closed. The reason when it cannot be
    /// done, and then the tab is as it was.
    pub(crate) fn refresh_excerpt(&mut self, items: Vec<ExcerptItem>) -> Result<(), String> {
        let pane = self.focused_index();
        let tab_index = self.panes[pane].active;
        self.refresh_excerpt_at(pane, tab_index, items, None)
    }

    /// [`Workspace::refresh_excerpt`] for any tab. When the snippet the cursor is in is not in
    /// the new list, the cursor goes to snippet `prefer` of it (the first when there is none).
    fn refresh_excerpt_at(
        &mut self,
        pane: usize,
        tab_index: usize,
        items: Vec<ExcerptItem>,
        prefer: Option<usize>,
    ) -> Result<(), String> {
        let tab = &self.panes[pane].tabs[tab_index];
        let Some(excerpt) = tab.excerpt.as_deref() else {
            return Err("this is not an excerpt tab".to_owned());
        };
        let old_documents = excerpt.documents();
        let old_active = excerpt.active;
        let old_head = tab.view.selections().primary().head();
        let old_document = tab.document;

        // The old snippets that stay: those with unsaved changes the new list leaves out.
        let new_documents: Vec<Option<DocumentId>> = items
            .iter()
            .map(|item| self.document_of_path(&item.path))
            .collect();
        let keeps: Vec<bool> = excerpt
            .snippets
            .iter()
            .map(|snippet| {
                let Some(loaded) = &snippet.loaded else {
                    return false;
                };
                self.documents[&loaded.document].buffer.is_dirty()
                    && !new_documents.contains(&Some(loaded.document))
            })
            .collect();
        if items.is_empty() && !keeps.contains(&true) {
            return Err("there is nothing to show now".to_owned());
        }

        // Where the cursor goes: the snippet of the new list that has its place, else the
        // old active snippet if it stays, else the first.
        let place_of_cursor = items.iter().enumerate().position(|(index, item)| {
            let range = item.first_line..item.first_line + item.lines;
            new_documents[index] == Some(old_document) && range.contains(&old_head.line)
        });
        let active_stays = keeps.get(old_active).copied().unwrap_or(false);
        let fresh_active = match (place_of_cursor, active_stays) {
            (Some(index), _) => Some(index),
            (None, true) => None,
            (None, false) => {
                let from = prefer.map_or(0, |index| index.min(items.len().saturating_sub(1)));
                match editable_from(&items, from) {
                    Some(index) => Some(index),
                    None => return Err("there is nothing to edit now".to_owned()),
                }
            }
        };
        let preloaded = match fresh_active {
            Some(index) => Some(self.load_snippet(&items[index])?),
            None => None,
        };
        let fresh_view = self.snippet_view();

        let documents = &self.documents;
        let Tab {
            document,
            view,
            excerpt,
            ..
        } = &mut self.panes[pane].tabs[tab_index];
        let Some(excerpt) = excerpt.as_deref_mut() else {
            return Err("this is not an excerpt tab".to_owned());
        };
        if let Some(loaded) = excerpt.snippets[old_active].loaded.as_mut() {
            loaded.view = std::mem::take(view);
        }
        let old = std::mem::take(&mut excerpt.snippets);
        let mut snippets: Vec<Snippet> = items
            .into_iter()
            .map(|item| Snippet {
                item,
                loaded: None,
                failure: None,
                old_view: ViewState::default(),
                old_lines: None,
            })
            .collect();
        let mut active = fresh_active.unwrap_or(0);
        for (index, snippet) in old.into_iter().enumerate() {
            if keeps[index] {
                if index == old_active && fresh_active.is_none() {
                    active = snippets.len();
                }
                snippets.push(snippet);
            }
        }

        match (fresh_active, preloaded) {
            (Some(index), Some(mut loaded)) => {
                let buffer = &documents[&loaded.document].buffer;
                let lines = lines_of(buffer, &loaded.bytes);
                let stays = loaded.document == old_document && lines.contains(&old_head.line);
                let at = match stays {
                    true => buffer.clamp_position(old_head),
                    false => Position::new(lines.start, 0),
                };
                *view = fresh_view;
                view.restore(at, Scroll::default());
                *document = loaded.document;
                loaded.view = ViewState::default();
                snippets[index].loaded = Some(loaded);
            }
            _ => {
                if let Some(loaded) = snippets[active].loaded.as_mut() {
                    *view = std::mem::take(&mut loaded.view);
                    *document = loaded.document;
                }
            }
        }
        excerpt.snippets = snippets;
        // The old texts are of the files as `HEAD` had them when the list was made.
        self.forgotten.extend(excerpt.base_keys());
        excerpt.bases.clear();
        excerpt.aligned.clear();
        excerpt.active = active;
        excerpt.first = 0;
        excerpt.inner = 0;
        excerpt.shown.clear();
        excerpt.seen = None;
        excerpt.follow = true;

        self.drop_unheld(old_documents);
        Ok(())
    }

    /// `down` on the last line of a snippet (or `up` on the first) goes to the first line of
    /// the next snippet (the last line of the one before), not to the next line of the file.
    /// Whether that was done: when it was not, the motion is made as usual.
    pub(crate) fn cross_snippet(&mut self, motion: Motion) -> bool {
        let direction = match motion {
            Motion::Down => Direction::Forward,
            Motion::Up => Direction::Backward,
            _ => return false,
        };
        let pane = self.focused_index();
        let tab_index = self.panes[pane].active;
        let Some((index, entry)) = self.snippet_beyond(pane, tab_index, direction) else {
            return false;
        };
        self.enter_snippet(pane, tab_index, index, entry)
    }

    /// The snippet the cursor goes to when it leaves the active one in `direction`, if it is
    /// on the edge of its snippet that way and there is one.
    fn snippet_beyond(
        &self,
        pane: usize,
        tab_index: usize,
        direction: Direction,
    ) -> Option<(usize, Entry)> {
        let tab = self.panes[pane].tabs.get(tab_index)?;
        let excerpt = tab.excerpt.as_deref()?;
        let loaded = excerpt.snippets[excerpt.active].loaded.as_ref()?;
        let selections = tab.view.selections();
        let head = selections.primary().head();
        if selections.len() > 1 || !selections.primary().is_empty() {
            return None;
        }
        let lines = lines_of(&self.documents[&tab.document].buffer, &loaded.bytes);
        let (edge, entry) = match direction {
            Direction::Forward => (lines.end - 1, Entry::Top),
            Direction::Backward => (
                lines.start,
                Entry::Bottom {
                    column: head.column,
                },
            ),
        };
        if head.line != edge {
            return None;
        }
        // A file that is gone has nothing to put the cursor in: the next one is the neighbour.
        let mut neighbour = excerpt.active;
        loop {
            neighbour = match direction {
                Direction::Forward => neighbour.checked_add(1)?,
                Direction::Backward => neighbour.checked_sub(1)?,
            };
            let snippet = excerpt.snippets.get(neighbour)?;
            if !snippet.item.deleted {
                return Some((neighbour, entry));
            }
        }
    }

    /// After an edit or a motion in an excerpt tab: keeps the cursor inside its snippet,
    /// stopping at the edge when it went out.
    pub(super) fn keep_in_snippet(&mut self, pane: usize, tab_index: usize) {
        self.clamp_in_snippet(pane, tab_index);
        let Some(tab) = self.panes[pane].tabs.get_mut(tab_index) else {
            return;
        };
        let Tab { view, excerpt, .. } = tab;
        let Some(excerpt) = excerpt.as_deref_mut() else {
            return;
        };
        let now = (excerpt.active, view.selections().primary().head());
        if excerpt.seen != Some(now) {
            excerpt.seen = Some(now);
            excerpt.follow = true;
        }
    }

    fn clamp_in_snippet(&mut self, pane: usize, tab_index: usize) {
        let Some(tab) = self.panes[pane].tabs.get(tab_index) else {
            return;
        };
        let Some(excerpt) = tab.excerpt.as_deref() else {
            return;
        };
        let Some(loaded) = excerpt.snippets[excerpt.active].loaded.as_ref() else {
            return;
        };
        let buffer = &self.documents[&tab.document].buffer;
        let lines = lines_of(buffer, &loaded.bytes);
        let head = tab.view.selections().primary().head();
        if lines.contains(&head.line) {
            return;
        }

        let line = head.line.clamp(lines.start, lines.end - 1);
        let at = buffer.clamp_position(Position::new(line, head.column));
        let view = &mut self.panes[pane].tabs[tab_index].view;
        let scroll = view.scroll();
        view.restore(at, scroll);
    }

    /// Makes snippet `index` the one the cursor is in, reading its file if that is not done
    /// yet. Whether it could be done.
    fn enter_snippet(&mut self, pane: usize, tab_index: usize, index: usize, entry: Entry) -> bool {
        let item = {
            let excerpt = self.panes[pane].tabs[tab_index].excerpt.as_deref();
            let Some(snippet) = excerpt.and_then(|excerpt| excerpt.snippets.get(index)) else {
                return false;
            };
            if snippet.item.deleted {
                return false;
            }
            match snippet.loaded {
                Some(_) => None,
                None => Some(snippet.item.clone()),
            }
        };
        if let Some(item) = item {
            let loaded = self.load_snippet(&item);
            let Some(excerpt) = self.panes[pane].tabs[tab_index].excerpt.as_deref_mut() else {
                return false;
            };
            match loaded {
                Ok(loaded) => excerpt.snippets[index].loaded = Some(loaded),
                Err(reason) => {
                    excerpt.snippets[index].failure = Some(reason);
                    return false;
                }
            }
        }

        let tab = &mut self.panes[pane].tabs[tab_index];
        let Tab {
            document,
            view,
            excerpt,
            ..
        } = tab;
        let Some(excerpt) = excerpt.as_deref_mut() else {
            return false;
        };
        let current = excerpt.active;
        if let Some(loaded) = excerpt.snippets[current].loaded.as_mut() {
            loaded.view = std::mem::take(view);
        }
        let Some(next) = excerpt.snippets[index].loaded.as_mut() else {
            return false;
        };
        *view = std::mem::take(&mut next.view);
        *document = next.document;
        let bytes = next.bytes.clone();
        excerpt.active = index;

        let buffer = &self.documents[document].buffer;
        let lines = lines_of(buffer, &bytes);
        let wanted = match entry {
            Entry::Keep => return true,
            Entry::Top => Position::new(lines.start, 0),
            Entry::Bottom { column } => Position::new(lines.end - 1, column),
        };
        let at = buffer.clamp_position(wanted);
        let scroll = view.scroll();
        view.restore(at, scroll);
        true
    }

    /// Reads the files of the snippets in view, works out where each is on screen and tells
    /// its view where its text goes. Whether the tab in front of pane `index` is an excerpt tab.
    pub(super) fn layout_excerpt(&mut self, index: usize) -> bool {
        let (outer, bare) = frames();
        let Some(tab) = self.panes[index].tabs.get(self.panes[index].active) else {
            return false;
        };
        if tab.excerpt.is_none() {
            return false;
        }
        let active_tab = self.panes[index].active;
        self.keep_in_snippet(index, active_tab);

        let area = self.panes[index].editor_area;
        let mut keys = self.keys_for_old_texts(index, active_tab);
        let documents = &self.documents;
        let tab = &mut self.panes[index].tabs[active_tab];
        let Some(excerpt) = tab.excerpt.as_deref_mut() else {
            return false;
        };
        excerpt.prepare_split(documents, &mut keys);
        let heights: Vec<u16> = (0..excerpt.len())
            .map(|snippet| excerpt.height(snippet, documents))
            .collect();
        let plan = excerpt.plan(area.height, &heights);

        let unread: Vec<(usize, ExcerptItem)> = plan
            .iter()
            .filter(|(snippet, ..)| {
                let snippet = &excerpt.snippets[*snippet];
                snippet.loaded.is_none() && snippet.failure.is_none() && !snippet.item.deleted
            })
            .map(|(snippet, ..)| (*snippet, excerpt.snippets[*snippet].item.clone()))
            .collect();
        for (snippet, item) in unread {
            let loaded = self.load_snippet(&item);
            let Some(excerpt) = self.panes[index].tabs[active_tab].excerpt.as_deref_mut() else {
                return false;
            };
            match loaded {
                Ok(loaded) => excerpt.snippets[snippet].loaded = Some(loaded),
                Err(reason) => excerpt.snippets[snippet].failure = Some(reason),
            }
        }

        let mut keys = self.keys_for_old_texts(index, active_tab);
        let documents = &self.documents;
        let Tab { view, excerpt, .. } = &mut self.panes[index].tabs[active_tab];
        let Some(excerpt) = excerpt.as_deref_mut() else {
            return false;
        };
        excerpt.prepare_split(documents, &mut keys);
        let active = excerpt.active;
        let first = excerpt.first;
        let scrolled = excerpt.inner;
        // Where the first snippet is after the cursor scrolled it (the others are always at their
        // top).
        let mut adopted = None;
        excerpt.shown.clear();
        for snippet in &mut excerpt.snippets {
            snippet.old_lines = None;
        }
        for (snippet, y, height) in plan {
            let rect = Rect {
                y: area.y + y,
                height,
                ..area
            };
            excerpt.shown.push((snippet, rect));
            let skip = match snippet == first {
                true => scrolled,
                false => 0,
            };
            let split = excerpt.split_rows(snippet, documents);
            let ExcerptTab {
                snippets, bases, ..
            } = &mut *excerpt;
            let Snippet {
                item,
                loaded,
                old_view,
                old_lines,
                ..
            } = &mut snippets[snippet];
            let Some(loaded) = loaded.as_mut() else {
                continue;
            };
            let buffer = &documents[&loaded.document].buffer;
            let view = match snippet == active {
                true => &mut *view,
                false => &mut loaded.view,
            };
            let lines = lines_of(buffer, &loaded.bytes);
            if let Some((rows, alignment)) = split {
                let (left, right) = super::diff::sides_of(outer.inner(rect));
                let top = match skip {
                    0 => lines.start,
                    skip => alignment
                        .nearest_line(DiffSide::New, rows.start + skip)
                        .clamp(lines.start, lines.end.saturating_sub(1)),
                };
                view.show_from(top);
                let base = bases.get(&item.path);
                let other = base.map_or_else(Default::default, |base| base.buffer.snapshot());
                view.set_aligned(Arc::clone(&alignment), DiffSide::New, other);
                let expected = view.aligned_start();
                editor_render::prepare(buffer, view, right, &bare);
                let start = match view.aligned_start() {
                    // The cursor moved the view: that is where the snippet is scrolled to now.
                    at if at != expected => {
                        let at = at.unwrap_or(rows.start);
                        if snippet == first {
                            adopted = Some(at.saturating_sub(rows.start));
                        }
                        at
                    }
                    _ => rows.start + skip,
                };
                view.set_aligned_start(start, 0);
                *old_lines = split::old_lines_in(&alignment, &(start..rows.end.max(start + 1)));
                if let Some(base) = base {
                    old_view.set_aligned(alignment, DiffSide::Old, buffer.snapshot());
                    editor_render::prepare_following(
                        &base.buffer,
                        old_view,
                        left,
                        &bare,
                        (start, 0),
                    );
                }
                continue;
            }
            view.clear_aligned();
            old_view.clear_aligned();
            let above_skip = skip.min(item.above.len());
            let text = text_area(outer.inner(rect), item.above.len() - above_skip);
            if text.height == 0 {
                continue;
            }
            let top = (lines.start + skip - above_skip).min(lines.end.saturating_sub(1));
            view.show_from(top);
            editor_render::prepare(buffer, view, text, &bare);
            let now = view.scroll().top;
            if now != top && snippet == first {
                adopted = Some(match now > lines.start {
                    true => item.above.len() + now - lines.start,
                    false => 0,
                });
            }
        }
        if let Some(inner) = adopted {
            excerpt.inner = inner;
        }
        true
    }

    /// Draws the snippets of the excerpt tab `tab` in the area of its pane.
    pub(super) fn draw_excerpt(
        &self,
        frame: &mut Frame,
        state: &AppState,
        tab: &Tab,
        focused: bool,
    ) {
        let Some(excerpt) = tab.excerpt.as_deref() else {
            return;
        };
        let theme = state.theme();
        let (outer, bare) = frames();
        for (index, rect) in &excerpt.shown {
            let snippet = &excerpt.snippets[*index];
            let is_active = *index == excerpt.active;
            let Some(loaded) = &snippet.loaded else {
                match snippet.item.deleted {
                    true => {
                        // Scrolled into, its first rows are above the top, as a file's are.
                        let skip = match *index == excerpt.first {
                            true => excerpt.inner,
                            false => 0,
                        };
                        draw_deleted(frame, theme, snippet, *rect, &outer, excerpt.split, skip)
                    }
                    false => draw_unread(frame, theme, snippet, *rect, &outer),
                }
                continue;
            };
            let document = &self.documents[&loaded.document];
            let Some(view) = excerpt.view_of(*index, &tab.view) else {
                continue;
            };
            let lines = lines_of(&document.buffer, &loaded.bytes);
            let place = format!(
                "{} ({}-{})",
                display_name(&document.buffer),
                lines.start + 1,
                lines.end
            );
            let title = match &snippet.item.note {
                Some(note) => format!("{place}  {note}"),
                None => place,
            };
            // The list was made before this edit: the red lines and the marks may be old.
            let title = match document.buffer.version() == loaded.version {
                true => title,
                false => format!("{title}  [edited: refresh to see the changes again]"),
            };
            let here = focused && is_active;
            let block = outer.block(theme, Some(&title), here);
            frame.render_widget(block, *rect);
            let inner = outer.inner(*rect);
            let old_side = excerpt
                .split_rows(*index, &self.documents)
                .and_then(|_| excerpt.base_of(&snippet.item));
            let text = match old_side {
                Some(base) => {
                    let (left, right) = super::diff::sides_of(inner);
                    let no_marks = crate::git::Lines::default();
                    let old = editor_render::Content {
                        editor: EditorRef::new(&base.buffer, &snippet.old_view),
                        syntax: base.syntax.spans(),
                        focused: false,
                        live: false,
                        find: None,
                        diagnostics: &[],
                        git: &no_marks,
                        action_line: None,
                        occurrences: &[],
                        breakpoints: &[],
                        stop_line: None,
                        title: None,
                        cursor: false,
                    };
                    editor_render::draw(frame, theme, old, left, &bare);
                    right
                }
                None => {
                    let skip = match *index == excerpt.first {
                        true => excerpt.inner.min(snippet.item.above.len()),
                        false => 0,
                    };
                    let above = &snippet.item.above[skip..];
                    draw_removed(frame, theme, above, inner);
                    text_area(inner, above.len())
                }
            };
            if text.height == 0 {
                continue;
            }
            let shown_breakpoints = state.breakpoints().shown(loaded.document);
            let content = editor_render::Content {
                editor: EditorRef::new(&document.buffer, view),
                syntax: document.syntax.spans(),
                focused: here,
                live: here && state.has_keyboard(Focus::Editor) && !state.find_focused(),
                find: state.find().filter(|_| here),
                diagnostics: state.diagnostics().of(loaded.document),
                git: &document.git,
                action_line: state.action_mark_in(loaded.document),
                occurrences: &[],
                breakpoints: &shown_breakpoints,
                stop_line: state.debug().stop_line(document.buffer.path()),
                title: None,
                cursor: true,
            };
            editor_render::draw(frame, theme, content, text, &bare);
        }
    }
}

/// The part of `inner` that is left for the lines of a snippet under `above` red rows.
fn text_area(inner: Rect, above: usize) -> Rect {
    let rows = u16::try_from(above).unwrap_or(u16::MAX).min(inner.height);
    Rect {
        y: inner.y + rows,
        height: inner.height - rows,
        ..inner
    }
}

/// The old lines that are gone, in red, at the top of `inner`: as many as fit.
fn draw_removed(frame: &mut Frame, theme: &Theme, removed: &[String], inner: Rect) {
    let rows = usize::from(inner.height).min(removed.len());
    if rows == 0 {
        return;
    }
    let area = Rect {
        height: rows as u16,
        ..inner
    };
    let lines: Vec<String> = removed[..rows]
        .iter()
        .map(|line| format!(" - {line}"))
        .collect();
    frame.render_widget(
        Paragraph::new(lines.join("\n")).style(theme.style("diff.removed")),
        area,
    );
}

/// A file that is gone from the disk: its title and what it had, in red, from the row `skip`
/// (the rows above the top of the pane when it is scrolled into).
fn draw_deleted(
    frame: &mut Frame,
    theme: &Theme,
    snippet: &Snippet,
    area: Rect,
    pane_frame: &PaneFrame,
    split: bool,
    skip: usize,
) {
    let name = snippet.item.path.file_name().map_or_else(
        || snippet.item.path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let title = match &snippet.item.note {
        Some(note) => format!("{name}  {note}"),
        None => name,
    };
    let block = pane_frame.block(theme, pane_frame.title_text(&title), false);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    // Split, the old lines are on the left, where the old text is.
    let inner = match split {
        true => super::diff::sides_of(inner).0,
        false => inner,
    };
    let above = &snippet.item.above;
    draw_removed(frame, theme, &above[skip.min(above.len())..], inner);
}

/// The first snippet at or after `from` that has a document to put the cursor in, else the
/// first of all.
fn editable_from(items: &[ExcerptItem], from: usize) -> Option<usize> {
    let editable = |index: &usize| !items[*index].deleted;
    (from..items.len())
        .find(editable)
        .or_else(|| (0..items.len()).find(editable))
}

/// What a snippet shows before its file is read, or when it cannot be.
fn draw_unread(
    frame: &mut Frame,
    theme: &Theme,
    snippet: &Snippet,
    area: Rect,
    pane_frame: &PaneFrame,
) {
    let title = snippet.item.path.display().to_string();
    let block = pane_frame.block(theme, pane_frame.title_text(&title), false);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let text = match &snippet.failure {
        Some(reason) => format!(" {reason}"),
        None => " ...".to_owned(),
    };
    frame.render_widget(
        Paragraph::new(text).style(theme.style("tab.inactive")),
        inner,
    );
}

impl Tab {
    /// How many of the tab's views are of `document`.
    pub(super) fn holds(&self, document: DocumentId) -> usize {
        match self.excerpt.as_deref() {
            Some(excerpt) => excerpt.holds(document),
            None => usize::from(self.document == document),
        }
    }

    /// The documents the tab has a view of, each once.
    pub(super) fn documents(&self) -> Vec<DocumentId> {
        match self.excerpt.as_deref() {
            Some(excerpt) => excerpt.documents(),
            None => vec![self.document],
        }
    }
}

/// The frame of a snippet, which it has whatever the layout says of the editor's own, so
/// that where a snippet ends and the next begins can be seen; and the bare frame the editor is
/// drawn with inside it.
fn frames() -> (PaneFrame, PaneFrame) {
    let framed = FrameSpec {
        sides: Some(vec![Side::Top]),
        border: Some(BorderStyle::Plain),
        title: Some(Title::Name),
        ..FrameSpec::default()
    };
    let bare = FrameSpec {
        sides: Some(Vec::new()),
        title: Some(Title::Hidden),
        ..FrameSpec::default()
    };
    (
        PaneFrame::resolve(&framed, &ComponentKind::Editor),
        PaneFrame::resolve(&bare, &ComponentKind::Editor),
    )
}

/// What the title of an excerpt tab says.
pub(super) fn excerpt_title(excerpt: &ExcerptTab) -> String {
    if let Some(title) = &excerpt.title {
        return title.clone();
    }
    format!("{} ({})", excerpt.source.name(), excerpt.len())
}
