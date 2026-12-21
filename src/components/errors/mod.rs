//! The Errors view: what the language servers say is wrong with the open
//! documents, worst first, one row each. It is a view of a bar (the bottom one
//! in the default layout) and has its own keys and selection.

use std::path::{Path, PathBuf};

use ratatui::layout::Rect;
use serde::Deserialize;

use crate::buffer::Position;
use crate::components::list_cursor::{ListCursor, Step};
use crate::components::text::short_path;
use crate::ids::DocumentId;
use crate::lsp::Severity;

pub(crate) use excerpts::{Problem, excerpt_items};
use selection::{Pin, Selection};
pub(crate) use selection::{ProblemId, identify};

mod excerpts;
mod render;
mod selection;
#[cfg(test)]
mod tests;

/// What the Errors view can be asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ErrorsCommand {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
    /// Opens the file of the selected row at its place.
    Open,
    /// Gives the keyboard back to the editor.
    Leave,
    /// Copies the selected problem as `file:line:column message`.
    CopyFull,
    /// Copies what the server said about the selected problem.
    CopyMessage,
    /// Copies where the selected problem is, `file:line:column`.
    CopyPlace,
}

/// What of a problem is copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopyKind {
    Full,
    Message,
    Place,
}

impl ErrorsCommand {
    /// What the command copies, when it is one that copies.
    pub(crate) fn copy_kind(self) -> Option<CopyKind> {
        match self {
            Self::CopyFull => Some(CopyKind::Full),
            Self::CopyMessage => Some(CopyKind::Message),
            Self::CopyPlace => Some(CopyKind::Place),
            _ => None,
        }
    }
}

/// What a row opens: a document that is open, or a file that is not (the server said something
/// about it anyway).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ErrorTarget {
    Document(DocumentId),
    File(PathBuf),
}

/// One problem in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ErrorRow {
    pub(crate) target: ErrorTarget,
    /// The file, short (relative to the project when it is in it).
    pub(crate) file: String,
    /// Where it is, from 0.
    pub(crate) position: Position,
    pub(crate) severity: Severity,
    /// The first line of what the server said.
    pub(crate) message: String,
    /// The server's code for it (`E0308`).
    pub(crate) code: Option<String>,
    /// The version of the text of the file when it is open.
    pub(crate) version: Option<u64>,
    /// What tells it from the others (set by [`identify`], once the list is in order).
    pub(crate) id: ProblemId,
}

impl ErrorRow {
    pub(crate) fn new(
        target: ErrorTarget,
        path: Option<&Path>,
        name: &str,
        project: Option<&Path>,
        position: Position,
        severity: Severity,
        message: &str,
    ) -> Self {
        let file = match (path, project) {
            (Some(path), Some(project)) => short_path(path, project),
            (Some(path), None) => path.display().to_string(),
            (None, _) => name.to_owned(),
        };
        Self {
            target,
            file,
            position,
            severity,
            message: message.lines().next().unwrap_or_default().to_owned(),
            code: None,
            version: None,
            id: ProblemId::default(),
        }
    }

    /// The row with the server's code for the problem and the version of the open file.
    pub(crate) fn with_origin(mut self, code: Option<&str>, version: Option<u64>) -> Self {
        self.code = code.map(str::to_owned);
        self.version = version;
        self
    }

    /// What is put on the clipboard: `file:line:column message` (what `[copy]` copies), the
    /// message, or the place.
    pub(crate) fn copy_text(&self, kind: CopyKind) -> String {
        match kind {
            CopyKind::Full => format!("{} {}", self.place(), self.message),
            CopyKind::Message => self.message.clone(),
            CopyKind::Place => self.place(),
        }
    }

    /// `file:line:column`, counted from 1.
    pub(crate) fn place(&self) -> String {
        format!(
            "{}:{}:{}",
            self.file,
            self.position.line + 1,
            self.position.column + 1
        )
    }
}

/// Orders the rows: errors first, then warnings and the rest, each group by file
/// and then by place in it. Each gets its id.
pub(crate) fn sort(rows: &mut [ErrorRow]) {
    rows.sort_by(|a, b| (a.severity, &a.file, a.position).cmp(&(b.severity, &b.file, b.position)));
    identify(rows);
}

/// What the button on the title row says.
pub(crate) const COPY_BUTTON: &str = " [copy] ";

/// What the button that opens the problems as an excerpt tab says.
pub(crate) const EXCERPT_BUTTON: &str = " [excerpt] ";

/// The title row of the view `placement` as its row, the column its title or tabs end at and the
/// column the buttons may go up to; none when the frame has no title.
fn title_row(placement: &crate::ui::layout::Placement) -> Option<(u16, u16, u16)> {
    if !placement.frame.shows_title() {
        return None;
    }
    let (row, from, to) = placement.frame.tab_row(placement.area);
    let used = match crate::ui::bar::tab_rects(placement).last() {
        Some((rect, _)) => rect.right(),
        None => {
            let title = placement.frame.title_text(placement.kind.title());
            from + title.map_or(0, |title| title.chars().count() as u16 + 2)
        }
    };
    Some((row, used, to))
}

/// Where `[copy]` goes on the title row of the view `placement`: at the right end, when the
/// title or the tabs leave room for it.
pub(crate) fn copy_button_rect(placement: &crate::ui::layout::Placement) -> Option<Rect> {
    let (row, used, to) = title_row(placement)?;
    let width = COPY_BUTTON.len() as u16;
    let x = to.checked_sub(width)?;
    (x > used).then_some(Rect::new(x, row, width, 1))
}

/// Where `[excerpt]` goes: just left of `[copy]` (at the right end when that has no room), when
/// the title or the tabs leave room for it.
pub(crate) fn excerpt_button_rect(placement: &crate::ui::layout::Placement) -> Option<Rect> {
    let (row, used, to) = title_row(placement)?;
    let right = match copy_button_rect(placement) {
        Some(copy) => copy.x,
        None => to,
    };
    let width = EXCERPT_BUTTON.len() as u16;
    let x = right.checked_sub(width)?;
    (x > used).then_some(Rect::new(x, row, width, 1))
}

/// The move of the selection a command asks for, when it is one.
fn step_of(command: ErrorsCommand) -> Option<Step> {
    Some(match command {
        ErrorsCommand::Up => Step::Up,
        ErrorsCommand::Down => Step::Down,
        ErrorsCommand::PageUp => Step::PageUp,
        ErrorsCommand::PageDown => Step::PageDown,
        ErrorsCommand::First => Step::First,
        ErrorsCommand::Last => Step::Last,
        ErrorsCommand::Open
        | ErrorsCommand::Leave
        | ErrorsCommand::CopyFull
        | ErrorsCommand::CopyMessage
        | ErrorsCommand::CopyPlace => return None,
    })
}

/// The selection and the scroll of the list; the rows themselves are made from
/// the diagnostics at every draw.
#[derive(Debug, Default)]
pub(crate) struct ErrorsView {
    cursor: ListCursor,
    /// Whether the next draw scrolls to keep the selection in view; the wheel
    /// turns it off so scrolling does not snap back.
    follow_selection: bool,
    area: Rect,
    body: Rect,
    /// The problem that is selected: the cursor is its row while it is in the list.
    selection: Selection,
    /// Where `[copy]` is on the title row, as of the last draw.
    copy_button: Option<Rect>,
    /// Where `[excerpt]` is on the title row, as of the last draw.
    excerpt_button: Option<Rect>,
}

impl ErrorsView {
    #[cfg(test)]
    pub(crate) fn selected(&self) -> usize {
        self.cursor.selected()
    }

    pub(crate) fn scroll(&self) -> usize {
        self.cursor.scroll()
    }

    pub(crate) fn area(&self) -> Rect {
        self.area
    }

    /// Where the rows are drawn, as of the last draw.
    #[cfg(test)]
    pub(crate) fn body(&self) -> Rect {
        self.body
    }

    /// Whether a screen cell is inside the view.
    pub(crate) fn contains(&self, column: u16, row: u16) -> bool {
        self.area
            .contains(ratatui::layout::Position::new(column, row))
    }

    /// Whether the row at `index` is the selected problem.
    pub(crate) fn is_selected(&self, index: usize) -> bool {
        matches!(self.selection, Selection::Pinned(_)) && index == self.cursor.selected()
    }

    /// Makes the selection the problem of `rows` that it is: follows it to where it is now,
    /// and lets go of it when it is gone or was replaced (see `Pin::replaced_by`). Run when
    /// the rows were made.
    pub(crate) fn reconcile(&mut self, rows: &[ErrorRow]) {
        self.selection = match self.selection {
            Selection::Start if rows.is_empty() => Selection::Start,
            Selection::Start => self.pin_cursor(rows),
            Selection::Nothing => Selection::Nothing,
            Selection::Pinned(pin) => {
                let found = rows.iter().enumerate().find(|(_, row)| row.id == pin.id());
                match found {
                    Some((index, row)) if !pin.replaced_by(row) => {
                        self.cursor.select(index, rows.len());
                        Selection::Pinned(Pin::of(row))
                    }
                    _ => Selection::Nothing,
                }
            }
        };
    }

    /// Selects the problem the cursor is on (after it was moved by a key or a click).
    pub(crate) fn pin(&mut self, rows: &[ErrorRow]) {
        self.selection = self.pin_cursor(rows);
    }

    fn pin_cursor(&mut self, rows: &[ErrorRow]) -> Selection {
        // The list may have got shorter than the cursor's row since.
        self.cursor.select(self.cursor.selected(), rows.len());
        match rows.get(self.cursor.selected()) {
            Some(row) => Selection::Pinned(Pin::of(row)),
            None => Selection::Nothing,
        }
    }

    /// The selected problem, if there is one in `rows`.
    pub(crate) fn selected_row<'a>(&self, rows: &'a [ErrorRow]) -> Option<&'a ErrorRow> {
        let Selection::Pinned(pin) = self.selection else {
            return None;
        };
        rows.iter().find(|row| row.id == pin.id())
    }

    /// Where `[copy]` is, to be drawn and clicked; set when the view is laid out.
    pub(crate) fn set_copy_button(&mut self, button: Option<Rect>) {
        self.copy_button = button;
    }

    pub(crate) fn copy_button(&self) -> Option<Rect> {
        self.copy_button
    }

    /// Where `[excerpt]` is, to be drawn and clicked; set when the view is laid out.
    pub(crate) fn set_excerpt_button(&mut self, button: Option<Rect>) {
        self.excerpt_button = button;
    }

    pub(crate) fn excerpt_button(&self) -> Option<Rect> {
        self.excerpt_button
    }

    /// Whether a screen cell is on `[excerpt]`.
    pub(crate) fn on_excerpt_button(&self, column: u16, row: u16) -> bool {
        self.excerpt_button
            .is_some_and(|button| button.contains(ratatui::layout::Position::new(column, row)))
    }

    /// Whether a screen cell is on `[copy]`.
    pub(crate) fn on_copy_button(&self, column: u16, row: u16) -> bool {
        self.copy_button
            .is_some_and(|button| button.contains(ratatui::layout::Position::new(column, row)))
    }

    /// Moves the selection, keeping it among `count` rows.
    pub(crate) fn apply(&mut self, command: ErrorsCommand, count: usize) {
        let page = usize::from(self.body.height).saturating_sub(1).max(1);
        match step_of(command) {
            Some(step) => self.cursor.step(step, count, page),
            None => self.cursor.select(self.cursor.selected(), count),
        }
        self.follow_selection = true;
    }

    /// Scrolls by `rows` (negative is up) without moving the selection.
    pub(crate) fn scroll_by(&mut self, rows: isize, count: usize) {
        self.follow_selection = false;
        self.cursor
            .scroll_by(rows, count, usize::from(self.body.height));
    }

    /// Selects the row at screen row `row`, if there is one. Returns whether it did.
    pub(crate) fn select_at(&mut self, column: u16, row: u16, count: usize) -> bool {
        let inside = self
            .body
            .contains(ratatui::layout::Position::new(column, row));
        let offset = usize::from(row.saturating_sub(self.body.y));
        if !inside || !self.cursor.select_row(offset, count) {
            return false;
        }
        self.follow_selection = true;
        true
    }

    /// Takes where it is drawn and keeps the selection and the scroll sensible
    /// for `count` rows.
    pub(crate) fn prepare(&mut self, area: Rect, body: Rect, count: usize) {
        self.area = area;
        self.body = body;
        self.cursor.clamp(count, usize::from(body.height));
        if self.follow_selection {
            self.cursor.reveal(usize::from(body.height));
        }
    }
}
