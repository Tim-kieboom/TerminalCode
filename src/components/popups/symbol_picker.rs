//! The symbol picker: "Go to Symbol in File" and "Go to Symbol in Project".
//!
//! A query line over a list, like the palette. In a file the symbols come at once and are
//! narrowed here with a fuzzy match on the name (the nesting is shown by indenting, the symbol
//! the cursor is in is selected first). In the project the server does the matching: what it
//! answered to the query is shown as it came, and a new answer replaces it.

use std::time::Instant;

use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::components::text::fit;
use crate::components::text_field::{Caret, TextField};
use crate::lsp::Location;
use crate::ui::fuzzy;
use crate::ui::theme::Theme;

const WIDTH: u16 = 84;
const MAX_ROWS: u16 = 14;
/// Each level of nesting moves the name this many cells to the right.
const INDENT: usize = 2;
/// Rows kept for a project answer; a server may name thousands.
const MAX_ITEMS: usize = 500;

/// What the picker searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    /// The symbols of the open file: all there from the start, narrowed here.
    File,
    /// The symbols of the project: asked of the server for each query.
    Project,
}

/// One symbol: what to show and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub(crate) name: String,
    /// `function`, `struct`...
    pub(crate) kind: &'static str,
    /// The container, and in the project the file and line: shown dim after the kind.
    pub(crate) detail: String,
    pub(crate) depth: usize,
    pub(crate) location: Location,
}

#[derive(Debug)]
pub(crate) struct SymbolPicker {
    scope: Scope,
    items: Vec<Item>,
    field: TextField,
    /// Indices into `items` that are shown, best first.
    matches: Vec<usize>,
    selected: usize,
    /// Whether an answer is still to come (shown when there is nothing to show).
    waiting: bool,
    /// When the query last changed and has not been sent yet (the project scope).
    typed: Option<Instant>,
    /// The item to select while the query is empty (the symbol the cursor is in).
    home: usize,
}

impl SymbolPicker {
    /// A picker over the symbols of the file, the one at `home` (an index into `items`)
    /// selected.
    pub(crate) fn file(items: Vec<Item>, home: usize) -> Self {
        let mut picker = Self {
            scope: Scope::File,
            items,
            field: TextField::default(),
            matches: Vec::new(),
            selected: 0,
            waiting: false,
            typed: None,
            home,
        };
        picker.refilter();
        picker
    }

    /// A picker over the project with nothing asked yet.
    pub(crate) fn project() -> Self {
        Self {
            scope: Scope::Project,
            items: Vec::new(),
            field: TextField::default(),
            matches: Vec::new(),
            selected: 0,
            waiting: false,
            typed: None,
            home: 0,
        }
    }

    pub(crate) fn scope(&self) -> Scope {
        self.scope
    }

    pub(crate) fn query(&self) -> &str {
        self.field.text()
    }

    /// The items shown, best first.
    pub(crate) fn visible(&self) -> impl Iterator<Item = &Item> {
        self.matches.iter().map(|&index| &self.items[index])
    }

    pub(crate) fn selected_item(&self) -> Option<&Item> {
        self.matches
            .get(self.selected)
            .map(|&index| &self.items[index])
    }

    #[cfg(test)]
    pub(crate) fn selected(&self) -> usize {
        self.selected
    }

    /// The server's answer to the query of the project: replaces what is shown. The selection
    /// goes to the first.
    pub(crate) fn set_items(&mut self, mut items: Vec<Item>) {
        items.truncate(MAX_ITEMS);
        self.matches = (0..items.len()).collect();
        self.items = items;
        self.selected = 0;
        self.waiting = false;
    }

    /// Says whether an answer is on its way.
    pub(crate) fn set_waiting(&mut self, waiting: bool) {
        self.waiting = waiting;
    }

    /// Since when the query has changed without being sent (the project scope), if it has.
    pub(crate) fn typed_at(&self) -> Option<Instant> {
        self.typed
    }

    /// The query was sent: it is no longer waiting to be.
    pub(crate) fn sent(&mut self) {
        self.typed = None;
        self.waiting = true;
    }

    pub(crate) fn insert(&mut self, c: char) {
        self.field.insert(c);
        self.changed();
    }

    pub(crate) fn backspace(&mut self) {
        if self.field.backspace() {
            self.changed();
        }
    }

    pub(crate) fn delete(&mut self) {
        if self.field.delete() {
            self.changed();
        }
    }

    pub(crate) fn clear_query(&mut self) {
        self.field.clear();
        self.changed();
    }

    pub(crate) fn move_caret(&mut self, caret: Caret) {
        self.field.move_caret(caret);
    }

    /// A click at a screen cell: puts the text cursor there when it is on the query.
    pub(crate) fn click_text(&mut self, column: u16, row: u16) -> bool {
        self.field.click_at(column, row)
    }

    pub(crate) fn select_previous(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub(crate) fn select_next(&mut self) {
        self.selected = (self.selected + 1).min(self.matches.len().saturating_sub(1));
    }

    /// Selects the item at `index` into [`SymbolPicker::visible`], if there is one.
    pub(crate) fn select(&mut self, index: usize) {
        if index < self.matches.len() {
            self.selected = index;
        }
    }

    fn changed(&mut self) {
        match self.scope {
            Scope::File => self.refilter(),
            Scope::Project => self.typed = Some(Instant::now()),
        }
    }

    /// The file scope: the items that match the query, best first, equal ones in the order of
    /// the file; with no query all of them, and the selection on the symbol the cursor is in.
    fn refilter(&mut self) {
        let query = self.field.text();
        let mut scored: Vec<(i32, usize)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| Some((fuzzy::score(query, &item.name)?, index)))
            .collect();
        scored.sort_by_key(|&(score, index)| (std::cmp::Reverse(score), index));
        self.matches = scored.into_iter().map(|(_, index)| index).collect();
        self.selected = match query.is_empty() {
            true => self.home.min(self.matches.len().saturating_sub(1)),
            false => 0,
        };
    }

    fn title(&self) -> &'static str {
        match self.scope {
            Scope::File => " Go to Symbol in File ",
            Scope::Project => " Go to Symbol in Project ",
        }
    }

    /// What the list says when it has no rows.
    fn nothing(&self) -> &'static str {
        match (self.scope, self.query().is_empty(), self.waiting) {
            (Scope::File, _, _) => " no matching symbol",
            (Scope::Project, true, false) => " type to search the symbols of the project",
            (Scope::Project, _, true) => " searching...",
            (Scope::Project, false, false) => " no symbol found",
        }
    }

    pub(crate) fn render(&self, frame: &mut Frame, theme: &Theme) {
        let area = self.area(frame.area());
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(theme.style("pane.border.focused"))
            .title(Line::styled(self.title(), theme.style("pane.title")));
        let inner = block.inner(area);
        crate::ui::backdrop::clear(frame, theme, area);
        frame.render_widget(block, area);
        if inner.height == 0 {
            return;
        }
        self.field
            .render_input(frame, Rect { height: 1, ..inner }, "> ");
        let list_area = Rect {
            y: inner.y + 1,
            height: inner.height - 1,
            ..inner
        };
        if self.matches.is_empty() {
            let style = theme.style("pane.border");
            frame.render_widget(Paragraph::new(self.nothing()).style(style), list_area);
            return;
        }
        let dim = theme.style("pane.border");
        let rows = self.visible().map(|item| row(item, inner.width, dim));
        let mut state = ListState::default()
            .with_selected(Some(self.selected))
            .with_offset(self.first_row(usize::from(list_area.height)));
        let list = List::new(rows).highlight_style(theme.style("list.selected"));
        frame.render_stateful_widget(list, list_area, &mut state);
    }

    /// The index of the first row shown when `rows` fit.
    fn first_row(&self, rows: usize) -> usize {
        self.selected.saturating_sub(rows.saturating_sub(1))
    }

    fn list_area(&self, screen: Rect) -> Rect {
        let inner = Block::new().borders(Borders::ALL).inner(self.area(screen));
        Rect {
            y: inner.y + 1,
            height: inner.height.saturating_sub(1),
            ..inner
        }
    }

    /// Whether a screen cell is inside the box.
    pub(crate) fn contains(&self, screen: Rect, column: u16, row: u16) -> bool {
        self.area(screen).contains(Position::new(column, row))
    }

    /// The item under a screen cell, as an index into [`SymbolPicker::visible`].
    pub(crate) fn row_at(&self, screen: Rect, column: u16, row: u16) -> Option<usize> {
        let list = self.list_area(screen);
        if !list.contains(Position::new(column, row)) {
            return None;
        }
        let index = self.first_row(usize::from(list.height)) + usize::from(row - list.y);
        (index < self.matches.len()).then_some(index)
    }

    /// The box: horizontally centered, near the top, as tall as its rows need.
    fn area(&self, screen: Rect) -> Rect {
        let width = WIDTH.min(screen.width);
        let rows = (self.matches.len().max(1) as u16).min(MAX_ROWS);
        let height = (rows + 3).min(screen.height);
        Rect {
            x: screen.x + (screen.width - width) / 2,
            y: screen.y + (screen.height / 8).min(screen.height - height),
            width,
            height,
        }
    }
}

/// A row: the name (indented by its depth) on the left, the kind and the detail on the right.
fn row<'a>(item: &Item, width: u16, dim: Style) -> ListItem<'a> {
    let width = usize::from(width);
    let side = match item.detail.is_empty() {
        true => format!("{} ", item.kind),
        false => format!("{}  {} ", item.kind, item.detail),
    };
    let side = fit(&side, width / 2);
    let room = width.saturating_sub(side.width() + 1);
    let name = format!(" {}{}", " ".repeat(item.depth * INDENT), item.name);
    let name = fit(&name, room);
    let gap = width.saturating_sub(name.width() + side.width()).max(1);
    ListItem::new(Line::from(vec![
        Span::raw(name),
        Span::raw(" ".repeat(gap)),
        Span::styled(side, dim),
    ]))
}

#[cfg(test)]
mod tests;
