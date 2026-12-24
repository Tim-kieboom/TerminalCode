//! Drawing one editor: a bordered frame with a line-number gutter and the
//! text. Works from a document and a view of it, so several panes can show
//! the same document.

use std::ops::Range;

use ratatui::Frame;
use ratatui::layout::{Position as ScreenPosition, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::buffer::{Buffer, Position, Selection};
use crate::components::editor::display::{LineNumbers, RenderWhitespace};
use crate::components::editor::matching;
use crate::components::editor::text_layout::{self, Cell, digits, display_column, visible_cells};
use crate::components::editor::wrap::{self as wraps, Layout, Slot};
use crate::components::editor::{EditorRef, Row, ViewState, display_name};
use crate::components::popups::find::Find;
use crate::components::text::fit;
use crate::git::HunkKind;
use crate::lsp::{Diagnostic, Severity};
use crate::syntax::Span as SyntaxSpan;
use crate::ui::cursor::{dim_cell, extra_cell as extra_cursor_cell};
use crate::ui::pane_frame::PaneFrame;
use crate::ui::theme::Theme;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Smallest line-number column, in digits.
/// What stands in the gutter of the line the program is stopped on.
const STOP_ARROW: &str = "▶";

/// What stands in the gutter of a line with a breakpoint, and the color of it.
fn breakpoint_mark(kind: crate::breakpoints::Kind) -> (&'static str, &'static str) {
    match kind {
        crate::breakpoints::Kind::Set => ("●", "editor.diagnostic.error"),
        crate::breakpoints::Kind::Hollow => ("○", "editor.diagnostic.error"),
        crate::breakpoints::Kind::Moved => ("●", "tab.inactive"),
    }
}

/// What stands in the gutter of a line the server has code actions for.
const ACTION_MARK: &str = "●";
const SPACE_MARK: &str = "·";
const TAB_MARK: &str = "→";
const RULER: &str = "│";
const MIN_GUTTER_DIGITS: usize = 3;

/// Records where the text will be drawn inside `area`, keeps the scroll inside
/// the text and, if the cursor, the text or the area changed, scrolls so the
/// cursor stays visible.
pub(crate) fn prepare(buffer: &Buffer, view: &mut ViewState, area: Rect, frame: &PaneFrame) {
    let geometry = Geometry::new(frame.inner(area), buffer.len_lines(), view);
    view.set_viewport(geometry.text);
    view.set_gutter(geometry.gutter);
    view.clamp_scroll(buffer.len_lines());
    if view.take_view_change(buffer.version()) {
        keep_cursor_visible(buffer, view, &geometry);
    }
    view.normalize_top(buffer);
    view.sync_aligned_start(buffer);
}

/// Like [`prepare`] for the side of a diff that follows the other one: it only notes where
/// its text goes, the rows being the ones the other side is at (`start`).
pub(crate) fn prepare_following(
    buffer: &Buffer,
    view: &mut ViewState,
    area: Rect,
    frame: &PaneFrame,
    (start, sub): (usize, usize),
) {
    let geometry = Geometry::new(frame.inner(area), buffer.len_lines(), view);
    view.set_viewport(geometry.text);
    view.set_gutter(geometry.gutter);
    view.set_aligned_start(start, sub);
}

/// How many cells the text of an editor in `area` gets.
pub(crate) fn text_width(
    buffer: &Buffer,
    view: &ViewState,
    area: Rect,
    frame: &PaneFrame,
) -> usize {
    let geometry = Geometry::new(frame.inner(area), buffer.len_lines(), view);
    usize::from(geometry.text.width)
}

/// What one editor shows besides its frame.
pub(crate) struct Content<'a> {
    pub(crate) editor: EditorRef<'a>,
    /// The syntax colors of the text.
    pub(crate) syntax: &'a [SyntaxSpan],
    /// Only the focused editor gets the terminal cursor and the highlighted
    /// border.
    pub(crate) focused: bool,
    /// Whether typing goes to this editor: it gets the terminal cursor. Any
    /// other editor marks its cursor with a dimmed block.
    pub(crate) live: bool,
    pub(crate) find: Option<&'a Find>,
    /// What a language server says is wrong, in the order of the text.
    pub(crate) diagnostics: &'a [Diagnostic],
    /// Which lines differ from git's index.
    pub(crate) git: &'a crate::git::Lines,
    /// The line the server has code actions for, which gets a mark in the gutter.
    pub(crate) action_line: Option<usize>,
    /// Where the thing at the cursor is used, in the order of the text.
    pub(crate) occurrences: &'a [(Position, Position)],
    /// The breakpoints of the document, which get a mark in the gutter.
    pub(crate) breakpoints: &'a [crate::breakpoints::Shown],
    /// The line the program is stopped on (in the debugger): an arrow and a colored line.
    pub(crate) stop_line: Option<usize>,
    /// What stands in the frame's title, when it is not the name of the file.
    pub(crate) title: Option<&'a str>,
    /// Whether the cursor is drawn: not for the side of a diff that cannot be typed in.
    pub(crate) cursor: bool,
}

/// Draws the editor into `area` inside `pane_frame`.
pub(crate) fn draw(
    frame: &mut Frame,
    theme: &Theme,
    content: Content<'_>,
    area: Rect,
    pane_frame: &PaneFrame,
) {
    let Content {
        editor,
        syntax,
        focused,
        live,
        find,
        diagnostics,
        git,
        action_line,
        occurrences,
        breakpoints,
        stop_line,
        title,
        cursor,
    } = content;
    let (buffer, view) = (editor.buffer(), editor.view());
    let name = title.map_or_else(|| display_name(buffer), str::to_owned);
    let block = pane_frame.block(theme, pane_frame.title_text(&name), focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let geometry = Geometry::new(inner, buffer.len_lines(), view);
    let overlays = Overlays {
        syntax,
        find,
        diagnostics,
        git,
        action_line,
        occurrences,
        breakpoints,
        stop_line,
        brackets: cursor
            .then(|| matching::at_cursor(buffer, view, usize::from(geometry.text.height)))
            .flatten(),
    };
    draw_lines(frame, theme, buffer, view, &overlays, &geometry);
    draw_rulers(frame, theme, view, geometry.text);
    if !cursor {
        return;
    }
    for selection in view.selections().iter() {
        if std::ptr::eq(selection, view.selections().primary()) {
            continue;
        }
        if let Some(cell) = cell_of(
            buffer,
            view,
            &geometry,
            selection.head(),
            view.affinity_at(selection.head()),
        ) {
            extra_cursor_cell(frame, theme, cell);
        }
    }
    match (cursor_cell(buffer, view, &geometry), live) {
        (Some(cell), true) => frame.set_cursor_position(cell),
        (Some(cell), false) => dim_cell(frame, theme, cell),
        (None, _) => {}
    }
}

fn keep_cursor_visible(buffer: &Buffer, view: &mut ViewState, geometry: &Geometry) {
    let head = view.selections().primary().head();
    if view.is_wrapping() {
        let end_of_previous = view.affinity_at(head);
        wraps::scroll_to_show(
            buffer,
            view,
            head,
            end_of_previous,
            usize::from(geometry.text.height),
            usize::from(geometry.text.width),
        );
        return;
    }
    let Ok(text) = buffer.line_content(head.line) else {
        return;
    };
    let column = display_column(&text, head.column, view.tab_width());
    view.scroll_to_show(
        head.line,
        column,
        usize::from(geometry.text.height),
        usize::from(geometry.text.width),
    );
}

/// Where the line numbers and the text go inside the editor pane.
struct Geometry {
    gutter: Rect,
    text: Rect,
}
impl Geometry {
    fn new(inner: Rect, line_count: usize, view: &ViewState) -> Self {
        let number_width = match view.display().line_numbers {
            LineNumbers::Off => 0,
            LineNumbers::On | LineNumbers::Relative => digits(line_count).max(MIN_GUTTER_DIGITS),
        };
        // The column of the marks stays when there are no numbers.
        let gutter_width = (number_width + 1) as u16;
        let gutter_width = gutter_width.min(inner.width);
        Self {
            gutter: Rect {
                width: gutter_width,
                ..inner
            },
            text: Rect {
                x: inner.x + gutter_width,
                width: inner.width - gutter_width,
                ..inner
            },
        }
    }
}

/// What is drawn over the text of an editor: colors, matches, diagnostics.
struct Overlays<'a> {
    syntax: &'a [SyntaxSpan],
    find: Option<&'a Find>,
    diagnostics: &'a [Diagnostic],
    git: &'a crate::git::Lines,
    action_line: Option<usize>,
    occurrences: &'a [(Position, Position)],
    breakpoints: &'a [crate::breakpoints::Shown],
    stop_line: Option<usize>,
    /// The bracket next to the cursor and its match, drawn in a style of their own.
    brackets: Option<matching::Matched>,
}

fn draw_lines(
    frame: &mut Frame,
    theme: &Theme,
    buffer: &Buffer,
    view: &ViewState,
    overlays: &Overlays<'_>,
    geometry: &Geometry,
) {
    let drawer = LineDrawer {
        theme,
        buffer,
        view,
        overlays,
        geometry,
    };
    let mut numbers = Vec::new();
    let mut texts = Vec::new();
    let changed_slot = match view.diff_side() {
        Some(crate::git::Side::Old) => "diff.removed",
        _ => "diff.added",
    };
    if view.is_wrapping() {
        let layout = Layout::new(buffer, view);
        for slot in layout.slots(usize::from(geometry.text.height)) {
            if slot.filler {
                let filler = theme.style("diff.filler");
                numbers.push(Line::from(" ").style(filler));
                texts.push(Line::default().style(filler));
                continue;
            }
            let (number, text) = match slot.rows.is_wrapped() {
                true => (
                    drawer.gutter_row(&slot),
                    drawer.wrapped_row(&slot).unwrap_or_default(),
                ),
                false => (
                    drawer.gutter(slot.line),
                    drawer.text(slot.line).unwrap_or_default(),
                ),
            };
            if slot.changed {
                let style = theme.style(changed_slot);
                numbers.push(number.style(style));
                texts.push(text.style(style));
            } else {
                numbers.push(number);
                texts.push(text);
            }
        }
        frame.render_widget(Paragraph::new(numbers), geometry.gutter);
        frame.render_widget(Paragraph::new(texts), geometry.text);
        return;
    }
    for offset in 0..usize::from(geometry.text.height) {
        let (number, text) = match view.row_at(offset, buffer.len_lines()) {
            Row::End => break,
            Row::Filler => {
                let filler = theme.style("diff.filler");
                (Line::from(" ").style(filler), Line::default().style(filler))
            }
            Row::Line(line) => {
                let number = drawer.gutter(line);
                let text = drawer.text(line).unwrap_or_default();
                match view.row_is_changed(offset) {
                    true => {
                        let style = theme.style(changed_slot);
                        (number.style(style), text.style(style))
                    }
                    false => (number, text),
                }
            }
        };
        numbers.push(number);
        texts.push(text);
    }

    frame.render_widget(Paragraph::new(numbers), geometry.gutter);
    frame.render_widget(Paragraph::new(texts), geometry.text);
}

/// A faint line after each column of the `rulers` setting, only where nothing else is drawn.
fn draw_rulers(frame: &mut Frame, theme: &Theme, view: &ViewState, text: Rect) {
    let style = dim_style(theme, "editor.ruler");
    let left = view.scroll().left;
    for &column in view.display().rulers.iter() {
        let Some(offset) = usize::from(column).checked_sub(left) else {
            continue;
        };
        if offset >= usize::from(text.width) {
            continue;
        }
        let x = text.x + offset as u16;
        let buffer = frame.buffer_mut();
        for y in text.top()..text.bottom() {
            // The second cell of a wide character belongs to it.
            let is_covered = x > text.x && buffer[(x - 1, y)].symbol().width() > 1;
            let cell = &mut buffer[(x, y)];
            if !is_covered && cell.symbol() == " " {
                cell.set_symbol(RULER).set_style(style);
            }
        }
    }
}

/// How a place the thing at the cursor is used is drawn: the theme's `editor.occurrence`,
/// else underlined.
fn occurrence_style(theme: &Theme) -> Style {
    match theme.contains("editor.occurrence") {
        true => theme.style("editor.occurrence"),
        false => Style::new().add_modifier(Modifier::UNDERLINED),
    }
}

/// The style of `slot`, or that of the line numbers when the theme has no such slot.
fn dim_style(theme: &Theme, slot: &str) -> Style {
    match theme.contains(slot) {
        true => theme.style(slot),
        false => theme.style("editor.line_number"),
    }
}

/// What it takes to draw the lines of one editor, one line at a time.
struct LineDrawer<'a> {
    theme: &'a Theme,
    buffer: &'a Buffer,
    view: &'a ViewState,
    overlays: &'a Overlays<'a>,
    geometry: &'a Geometry,
}

impl LineDrawer<'_> {
    /// The gutter of `line`: its number, and the mark after it.
    fn gutter(&self, line: usize) -> Line<'static> {
        let head_line = self.view.selections().primary().head().line;
        let number_slot = match line == head_line {
            true => "editor.line_number.current",
            false => "editor.line_number",
        };
        let number_style = self.theme.style(number_slot);
        let width = usize::from(self.geometry.gutter.width).saturating_sub(1);
        let number = match self.view.display().line_numbers {
            LineNumbers::Off => String::new(),
            LineNumbers::Relative if line != head_line => {
                format!("{:>width$}", line.abs_diff(head_line))
            }
            LineNumbers::On | LineNumbers::Relative => format!("{:>width$}", line + 1),
        };
        Line::from(vec![
            Span::styled(number, number_style),
            self.gutter_mark(line, number_style),
        ])
    }

    /// The column after the number. What is there, first that applies: the arrow of the
    /// debugger (it is where the program is); a breakpoint (red when set, a ring when the
    /// adapter cannot place it, dim when what it was set on is not on the line any more); the
    /// mark of the code actions (the cursor's line shows it instead of the bar of git); a bar
    /// in the color of what git says about the line, when it differs from the index.
    fn gutter_mark(&self, line: usize, number_style: Style) -> Span<'static> {
        let theme = self.theme;
        let overlays = self.overlays;
        if overlays.stop_line == Some(line) {
            return Span::styled(STOP_ARROW, theme.style("debug.arrow"));
        }
        if let Some(point) = overlays.breakpoints.iter().find(|point| point.line == line) {
            let (mark, slot) = breakpoint_mark(point.kind);
            return Span::styled(mark, theme.style(slot));
        }
        if overlays.action_line == Some(line) {
            return Span::styled(ACTION_MARK, theme.style("editor.diagnostic.warning"));
        }
        match overlays.git.mark_at(line) {
            Some(kind) => Span::styled(change_bar(kind), theme.style(change_slot(kind))),
            None => Span::styled(" ", number_style),
        }
    }

    /// The text of `line`: the code with its colors, selections and matches, then what the
    /// server says about it. `None` when the line cannot be read.
    fn text(&self, line: usize) -> Option<Line<'static>> {
        let buffer = self.buffer;
        let scroll = self.view.scroll();
        let line_start = buffer.line_start_byte(line);
        let next_start = buffer.line_start_byte(line + 1);
        let content = buffer.line_content(line).ok()?;
        let here: Vec<&Diagnostic> = self
            .overlays
            .diagnostics
            .iter()
            .filter(|diagnostic| touches_line(diagnostic, line_start, next_start))
            .collect();

        let selected = self.selected_columns_on(line);
        let cells = visible_cells(
            &content,
            scroll.left,
            usize::from(self.geometry.text.width),
            self.view.tab_width(),
        );
        let mut spans = self.code_spans(line, &content, &here, &selected, cells);
        let spacer = selected.iter().any(|(_, continues)| *continues);
        if spacer {
            spans.push(Span::styled(" ", self.theme.style("editor.selection")));
        }
        let tab_width = self.view.tab_width();
        let line_width = display_column(&content, usize::MAX, tab_width);
        spans.extend(self.inline_diagnostic(
            &here,
            line_start..next_start,
            line_width.checked_sub(scroll.left),
            usize::from(spacer),
        ));
        let row = Line::from(spans);
        Some(match self.overlays.stop_line == Some(line) {
            true => row.style(self.theme.style("debug.stopped")),
            false => row,
        })
    }

    /// The gutter of a row of a wrapped line: the whole gutter for its first row; for the
    /// rows after it no number, only the bar of git, so the bar spans all the rows.
    fn gutter_row(&self, slot: &Slot) -> Line<'static> {
        if slot.row == 0 {
            return self.gutter(slot.line);
        }
        let width = usize::from(self.geometry.gutter.width).saturating_sub(1);
        let number_style = self.theme.style("editor.line_number");
        let mark = match self.overlays.git.mark_at(slot.line) {
            Some(kind) => Span::styled(change_bar(kind), self.theme.style(change_slot(kind))),
            None => Span::styled(" ", number_style),
        };
        Line::from(vec![Span::styled(" ".repeat(width), number_style), mark])
    }

    /// One row of a wrapped line: its cells after the indentation of the rows that continue
    /// a line, and, on the last row, the selection's line break and what the server says.
    fn wrapped_row(&self, slot: &Slot) -> Option<Line<'static>> {
        let buffer = self.buffer;
        let line_start = buffer.line_start_byte(slot.line);
        let next_start = buffer.line_start_byte(slot.line + 1);
        let content = buffer.line_content(slot.line).ok()?;
        let here: Vec<&Diagnostic> = self
            .overlays
            .diagnostics
            .iter()
            .filter(|diagnostic| touches_line(diagnostic, line_start, next_start))
            .collect();
        let selected = self.selected_columns_on(slot.line);
        let tab_width = self.view.tab_width();
        let cells = wraps::row_cells(&content, &slot.rows, slot.row, tab_width);
        let mut spans = Vec::new();
        let indent = slot.rows.indent_of(slot.row);
        if indent > 0 {
            spans.push(Span::raw(" ".repeat(indent)));
        }
        spans.extend(self.code_spans(slot.line, &content, &here, &selected, cells));
        if slot.rows.is_last(slot.row) {
            let spacer = selected.iter().any(|(_, continues)| *continues);
            if spacer {
                spans.push(Span::styled(" ", self.theme.style("editor.selection")));
            }
            let end = wraps::display_in_row(&content, &slot.rows, slot.row, slot.end(), tab_width);
            spans.extend(self.inline_diagnostic(
                &here,
                line_start..next_start,
                Some(end),
                usize::from(spacer),
            ));
        }
        let row = Line::from(spans);
        Some(match self.overlays.stop_line == Some(slot.line) {
            true => row.style(self.theme.style("debug.stopped")),
            false => row,
        })
    }

    /// The selected columns of `line`, and for each whether it goes on past the line's end.
    fn selected_columns_on(&self, line: usize) -> Vec<(Range<usize>, bool)> {
        let line_len = self.buffer.line_len(line).unwrap_or(0);
        self.view
            .selections()
            .iter()
            .filter_map(|selection| selected_columns(selection, line, line_len))
            .collect()
    }

    /// The visible cells of `content`, each with the style of its syntax, selection, search
    /// match and diagnostic underline.
    fn code_spans(
        &self,
        line: usize,
        content: &str,
        here: &[&Diagnostic],
        selected: &[(Range<usize>, bool)],
        cells: Vec<Cell>,
    ) -> Vec<Span<'static>> {
        let theme = self.theme;
        let line_start = self.buffer.line_start_byte(line);
        let underlines = Underlines::new(theme, here, line_start, content);
        let colors = LineColors::new(self.overlays.syntax, line_start, content);
        let selection_style = theme.style("editor.selection");
        let match_style = theme.style("editor.match");
        let bracket_style = theme.style("editor.bracket");
        let bracket_columns: Vec<usize> = self
            .overlays
            .brackets
            .iter()
            .flat_map(|matched| [matched.bracket, matched.other])
            .filter(|position| position.line == line)
            .map(|position| position.column)
            .collect();
        let found = self
            .overlays
            .find
            .map_or(&[][..], |find| find.matches_on_line(line));
        let used_style = occurrence_style(theme);
        let used: Vec<Range<usize>> = self
            .overlays
            .occurrences
            .iter()
            .filter(|(start, end)| start.line == line && end.line == line)
            .map(|(start, end)| start.column..end.column)
            .collect();
        let marks = Whitespace::new(self.view.display().whitespace, content, &cells);
        let mark_style = dim_style(theme, "editor.whitespace");
        cells
            .into_iter()
            .map(|cell| {
                let base = colors.style_of(cell.grapheme);
                let is_selected = selected
                    .iter()
                    .any(|(range, _)| range.contains(&cell.grapheme));
                let is_match = found
                    .iter()
                    .any(|m| (m.start..m.end).contains(&cell.grapheme));
                let style = if bracket_columns.contains(&cell.grapheme) {
                    base.patch(bracket_style)
                } else if is_selected {
                    base.patch(selection_style)
                } else if is_match {
                    base.patch(match_style)
                } else if used.iter().any(|range| range.contains(&cell.grapheme)) {
                    base.patch(used_style)
                } else {
                    base
                };
                let (text, style) = match marks.of(&cell) {
                    Some(mark) => (mark, style.patch(mark_style)),
                    None => (cell.text, style),
                };
                Span::styled(text, underlines.apply(cell.grapheme, style))
            })
            .collect()
    }

    /// What the server says about the line, after the code, in the color of its severity.
    /// `code_end` is where the code ends in the window: a line that ends left of it has
    /// scrolled away together with what is said about it. `spacer` is 1 when a space was
    /// added for a selection that goes on past the end of the line.
    fn inline_diagnostic(
        &self,
        here: &[&Diagnostic],
        line_bytes: Range<usize>,
        code_end: Option<usize>,
        spacer: usize,
    ) -> Vec<Span<'static>> {
        let Some((severity, message)) = inline_message(here, line_bytes.start, line_bytes.end)
        else {
            return Vec::new();
        };
        let Some(end) = code_end else {
            return Vec::new();
        };
        let start = end + spacer + INLINE_GAP;
        let room = usize::from(self.geometry.text.width).saturating_sub(start);
        if room < INLINE_MIN_WIDTH {
            return Vec::new();
        }
        vec![
            Span::raw(" ".repeat(INLINE_GAP)),
            Span::styled(fit(&message, room), self.theme.style(slot_of(severity))),
        ]
    }
}

/// The marks on the spaces and tabs among the cells of one line.
struct Whitespace<'a> {
    mode: RenderWhitespace,
    /// The graphemes from `first` on, for a line that is not all ASCII.
    graphemes: Vec<&'a str>,
    first: usize,
    content: &'a str,
    /// The grapheme where the spaces and tabs at the end of the line start.
    trailing_from: usize,
}

impl<'a> Whitespace<'a> {
    fn new(mode: RenderWhitespace, content: &'a str, cells: &[Cell]) -> Self {
        let mut found = Self {
            mode,
            graphemes: Vec::new(),
            first: cells.first().map_or(0, |cell| cell.grapheme),
            content,
            trailing_from: 0,
        };
        if mode == RenderWhitespace::None {
            return found;
        }
        let is_ascii = content.is_ascii();
        if !is_ascii {
            let count = cells
                .last()
                .map_or(0, |cell| cell.grapheme + 1 - found.first);
            found.graphemes = content
                .graphemes(true)
                .skip(found.first)
                .take(count)
                .collect();
        }
        if mode == RenderWhitespace::Trailing {
            let kept = content.trim_end_matches([' ', '\t']);
            found.trailing_from = match is_ascii {
                true => kept.len(),
                false => kept.graphemes(true).count(),
            };
        }
        found
    }

    /// What to draw for `cell` instead of its blanks, when it gets a mark.
    fn of(&self, cell: &Cell) -> Option<String> {
        if self.mode == RenderWhitespace::None {
            return None;
        }
        let grapheme = match self.graphemes.is_empty() {
            true => self.content.get(cell.grapheme..cell.grapheme + 1)?,
            false => self.graphemes.get(cell.grapheme - self.first)?,
        };
        let is_wanted = match self.mode {
            RenderWhitespace::None => false,
            RenderWhitespace::Tabs => grapheme == "\t",
            RenderWhitespace::Trailing => cell.grapheme >= self.trailing_from,
            RenderWhitespace::All => true,
        };
        if !is_wanted {
            return None;
        }
        match grapheme {
            " " => Some(SPACE_MARK.to_owned()),
            "\t" => Some(format!(
                "{TAB_MARK}{}",
                " ".repeat(cell.text.len().saturating_sub(1))
            )),
            _ => None,
        }
    }
}

/// What stands in the gutter for a line that differs from the index; a removal
/// is drawn on the line after the removed ones, as a line above its text.
fn change_bar(kind: HunkKind) -> &'static str {
    match kind {
        HunkKind::Added | HunkKind::Modified => "▎",
        HunkKind::Removed => "▔",
    }
}

fn change_slot(kind: HunkKind) -> &'static str {
    match kind {
        HunkKind::Added => "git.added",
        HunkKind::Modified => "git.modified",
        HunkKind::Removed => "git.deleted",
    }
}

/// Grapheme columns of `line` covered by `selection`, and whether the
/// selection continues past the end of the line (so the line break shows as
/// selected).
fn selected_columns(
    selection: &Selection,
    line: usize,
    line_len: usize,
) -> Option<(Range<usize>, bool)> {
    let (start, end) = (selection.start(), selection.end());
    if selection.is_empty() || line < start.line || line > end.line {
        return None;
    }
    let from = if line == start.line { start.column } else { 0 };
    let to = if line == end.line {
        end.column
    } else {
        line_len
    };
    Some((from..to, line < end.line))
}

/// The screen cell of the primary cursor, when it is in view.
fn cursor_cell(buffer: &Buffer, view: &ViewState, geometry: &Geometry) -> Option<ScreenPosition> {
    let head = view.selections().primary().head();
    cell_of(buffer, view, geometry, head, view.affinity_at(head))
}

/// The screen cell of `head`, when it is in view.
fn cell_of(
    buffer: &Buffer,
    view: &ViewState,
    geometry: &Geometry,
    head: Position,
    end_of_previous: bool,
) -> Option<ScreenPosition> {
    if view.is_wrapping() {
        let height = usize::from(geometry.text.height);
        let (row, col) = Layout::new(buffer, view).cell_of(head, end_of_previous, height)?;
        if col >= usize::from(geometry.text.width) {
            return None;
        }
        return Some(ScreenPosition::new(
            geometry.text.x + col as u16,
            geometry.text.y + row as u16,
        ));
    }
    let scroll = view.scroll();
    let Ok(content) = buffer.line_content(head.line) else {
        return None;
    };
    let column = text_layout::display_column(&content, head.column, view.tab_width());

    let (Some(row), Some(col)) = (
        view.offset_of_line(head.line),
        column.checked_sub(scroll.left),
    ) else {
        return None;
    };
    if row >= usize::from(geometry.text.height) || col >= usize::from(geometry.text.width) {
        return None;
    }
    Some(ScreenPosition::new(
        geometry.text.x + col as u16,
        geometry.text.y + row as u16,
    ))
}

/// The syntax colors of one line, by grapheme column.
struct LineColors<'a> {
    /// The spans that touch the line.
    spans: &'a [SyntaxSpan],
    /// Byte offset of the line in the text, and of each grapheme in the line.
    line_start: usize,
    grapheme_starts: Vec<usize>,
    /// The length of the line when it is all ASCII, where a grapheme is a byte
    /// and `grapheme_starts` is not needed.
    ascii_len: Option<usize>,
}

impl<'a> LineColors<'a> {
    fn new(spans: &'a [SyntaxSpan], line_start: usize, content: &str) -> Self {
        let line_end = line_start + content.len();
        let first = spans.partition_point(|span| span.range.end <= line_start);
        let touching = &spans[first..];
        let count = touching.partition_point(|span| span.range.start < line_end);
        let spans = &touching[..count];
        let grapheme_starts = if spans.is_empty() || content.is_ascii() {
            Vec::new()
        } else {
            content.grapheme_indices(true).map(|(at, _)| at).collect()
        };
        Self {
            spans,
            line_start,
            grapheme_starts,
            ascii_len: content.is_ascii().then_some(content.len()),
        }
    }

    fn style_of(&self, grapheme: usize) -> Style {
        let offset = match self.ascii_len {
            Some(len) if grapheme < len => grapheme,
            Some(_) => return Style::default(),
            None => match self.grapheme_starts.get(grapheme) {
                Some(offset) => *offset,
                None => return Style::default(),
            },
        };
        let byte = self.line_start + offset;
        self.spans
            .iter()
            .find(|span| span.range.contains(&byte))
            .map_or_else(Style::default, |span| span.style)
    }
}

/// The theme slot of a severity.
pub(crate) fn slot_of(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "editor.diagnostic.error",
        Severity::Warning => "editor.diagnostic.warning",
        Severity::Information => "editor.diagnostic.info",
        Severity::Hint => "editor.diagnostic.hint",
    }
}

/// Whether `diagnostic` is about some of the line that starts at byte `start`
/// and is followed by the next line at `next`. A range ending where the line
/// starts is about the line before, and a point counts on the line it is on.
fn touches_line(diagnostic: &Diagnostic, start: usize, next: usize) -> bool {
    let range = &diagnostic.range;
    match range.is_empty() {
        true => range.start >= start && range.start < next.max(start + 1),
        false => range.start < next && range.end > start,
    }
}

/// The lines under the text of one line, by grapheme column.
struct Underlines {
    /// Grapheme ranges and the color of the line under each, the worst last so
    /// that it wins where two meet.
    ranges: Vec<(Range<usize>, Color)>,
}

impl Underlines {
    fn new(theme: &Theme, diagnostics: &[&Diagnostic], line_start: usize, content: &str) -> Self {
        if diagnostics.is_empty() {
            return Self { ranges: Vec::new() };
        }
        let starts: Vec<usize> = content.grapheme_indices(true).map(|(at, _)| at).collect();
        let mut ordered: Vec<&&Diagnostic> = diagnostics.iter().collect();
        // Worst last, so that it is drawn over a milder one.
        ordered.sort_by_key(|diagnostic| std::cmp::Reverse(diagnostic.severity));

        let ranges = ordered
            .into_iter()
            .filter_map(|diagnostic| {
                let style = theme.style(slot_of(diagnostic.severity));
                let color = style.underline_color.or(style.fg)?;
                let from = diagnostic.range.start.saturating_sub(line_start);
                let to = diagnostic.range.end.saturating_sub(line_start);
                let first = starts.partition_point(|at| *at < from);
                // A point is drawn under the character it is at.
                let last = match diagnostic.range.is_empty() {
                    true => first + 1,
                    false => starts.partition_point(|at| *at < to),
                };
                let end = last.min(starts.len());
                (first < end).then_some((first..end, color))
            })
            .collect();
        Self { ranges }
    }

    /// `style` with the line under it when a diagnostic is about the grapheme.
    fn apply(&self, grapheme: usize, style: Style) -> Style {
        match self
            .ranges
            .iter()
            .rev()
            .find(|(range, _)| range.contains(&grapheme))
        {
            Some((_, color)) => style
                .add_modifier(ratatui::style::Modifier::UNDERLINED)
                .underline_color(*color),
            None => style,
        }
    }
}

/// How many columns of space are kept between the end of the code and the
/// message of a diagnostic after it.
const INLINE_GAP: usize = 2;
/// The narrowest room worth putting a message in; with less it is left out.
const INLINE_MIN_WIDTH: usize = 8;

/// What is said after the code of a line about the diagnostics that start on
/// it: the first line of the worst one's message, with how many others there
/// are. A diagnostic over several lines is said once, on the line it starts on.
fn inline_message(
    diagnostics: &[&Diagnostic],
    line_start: usize,
    next_start: usize,
) -> Option<(Severity, String)> {
    let starting: Vec<&&Diagnostic> = diagnostics
        .iter()
        .filter(|diagnostic| {
            (line_start..next_start.max(line_start + 1)).contains(&diagnostic.range.start)
        })
        .collect();
    let worst = starting
        .iter()
        .min_by_key(|diagnostic| (diagnostic.severity, diagnostic.range.start))?;
    let first_line = worst.message.lines().next().unwrap_or_default().trim();
    let more = match starting.len() {
        1 => String::new(),
        others => format!(" (+{})", others - 1),
    };
    Some((worst.severity, format!("{first_line}{more}")))
}
