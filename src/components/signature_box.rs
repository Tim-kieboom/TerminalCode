//! The signature of the call the cursor is in, in a small box above the cursor with the
//! parameter being typed marked, and what the server documents it as below when there is room.
//! It never takes the keyboard: it follows the cursor while it stays in the call and goes away
//! with `esc` or when the cursor leaves the call.

use std::ops::Range;

use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::components::text::wrap_text;
use crate::ids::DocumentId;
use crate::lsp::Signature;
use crate::ui::theme::Theme;

/// The widest the box gets, and the narrowest when the screen allows.
const WIDEST: u16 = 100;
const NARROWEST: u16 = 20;
/// How many lines of documentation show at most.
const MOST_DOC_LINES: usize = 6;

/// A run of a row of the signature: some text, and whether it is the parameter being typed.
type Run = (String, bool);

#[derive(Debug)]
pub(crate) struct SignatureBox {
    signature: Signature,
    /// The document the call is in, so that another tab takes the box away.
    document: DocumentId,
}

impl SignatureBox {
    pub(crate) fn new(signature: Signature, document: DocumentId) -> Self {
        Self {
            signature,
            document,
        }
    }

    pub(crate) fn document(&self) -> DocumentId {
        self.document
    }

    #[cfg(test)]
    pub(crate) fn signature(&self) -> &Signature {
        &self.signature
    }

    /// Where the box goes and what it says, for a cursor at `cursor` on `screen`: above the
    /// cursor's line, below it when the signature does not fit above; the side of `avoid` (the
    /// list of suggestions) is left alone. A signature that fits on neither side is cut to the
    /// rows around the active parameter; the documentation shows only as far as it fits.
    fn layout(
        &self,
        screen: Rect,
        cursor: Position,
        avoid: Option<Rect>,
    ) -> Option<(Rect, Vec<Vec<Run>>, Vec<String>)> {
        let signature = &self.signature;
        let longest = signature
            .label
            .lines()
            .chain(signature.documentation.lines())
            .map(UnicodeWidthStr::width)
            .max()
            .unwrap_or(0);
        let width = u16::try_from(longest + 4)
            .unwrap_or(u16::MAX)
            .clamp(NARROWEST, WIDEST)
            .min(screen.width);
        let text_width = usize::from(width.saturating_sub(4));
        if text_width == 0 {
            return None;
        }
        let mut rows = label_rows(&signature.label, signature.active_range(), text_width);
        let docs = wrap_text(&signature.documentation, text_width);

        let mut above = usize::from(cursor.y.saturating_sub(screen.y));
        let mut below = usize::from(screen.bottom().saturating_sub(cursor.y + 1));
        match avoid {
            Some(list) if list.y > cursor.y => below = 0,
            Some(_) => above = 0,
            None => {}
        }
        // The border takes two rows; a rule and the documentation come after the signature.
        let needed = rows.len() + 2;
        let (at_top, room) = match (above >= needed, below >= needed) {
            (true, _) => (true, above),
            (false, true) => (false, below),
            (false, false) if above >= below => (true, above),
            (false, false) => (false, below),
        };
        if room < needed {
            keep_active(&mut rows, room.checked_sub(2).filter(|&n| n > 0)?);
        }
        let spare = room.saturating_sub(2 + rows.len());
        let doc_rows = match spare {
            0 | 1 => 0,
            n => docs.len().min(MOST_DOC_LINES).min(n - 1),
        };
        let mut docs = docs;
        if doc_rows < docs.len() && doc_rows > 0 {
            docs.truncate(doc_rows);
            if let Some(last) = docs.last_mut() {
                last.push('…');
            }
        }
        docs.truncate(doc_rows);

        let body = rows.len() + if doc_rows > 0 { 1 + doc_rows } else { 0 };
        let height = u16::try_from(body + 2).ok()?;
        let y = match at_top {
            true => cursor.y.saturating_sub(height),
            false => cursor.y + 1,
        };
        let x = cursor
            .x
            .min(screen.right().saturating_sub(width))
            .max(screen.x);
        Some((
            Rect {
                x,
                y,
                width,
                height,
            },
            rows,
            docs,
        ))
    }

    /// The rows as drawn on a screen of `width` by `height` with the cursor at `cursor`, as
    /// plain text.
    #[cfg(test)]
    pub(crate) fn drawn_rows(&self, width: u16, height: u16, cursor: Position) -> Vec<String> {
        let screen = Rect::new(0, 0, width, height);
        let Some((_, rows, docs)) = self.layout(screen, cursor, None) else {
            return Vec::new();
        };
        rows.into_iter()
            .map(|row| row.into_iter().map(|(text, _)| text).collect())
            .chain(docs)
            .collect()
    }

    /// Draws the box by the cursor, clear of `avoid`.
    pub(crate) fn render(
        &self,
        frame: &mut Frame,
        theme: &Theme,
        cursor: Position,
        avoid: Option<Rect>,
    ) {
        let screen = frame.area();
        let Some((area, rows, docs)) = self.layout(screen, cursor, avoid) else {
            return;
        };
        let signature = &self.signature;
        let mut block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(theme.style("pane.border"));
        if signature.count > 1 {
            let label = format!(" {}/{} ", signature.index + 1, signature.count);
            block = block.title_bottom(Line::from(label).right_aligned());
        }
        let inner = block.inner(area);
        crate::ui::backdrop::clear(frame, theme, area);
        frame.render_widget(block, area);
        let body = Rect {
            x: inner.x + 1,
            width: inner.width.saturating_sub(2),
            ..inner
        };
        let marked = Modifier::BOLD | Modifier::UNDERLINED;
        let mut lines: Vec<Line> = rows
            .into_iter()
            .map(|row| {
                Line::from(
                    row.into_iter()
                        .map(|(text, active)| match active {
                            true => {
                                Span::styled(text, theme.style("hover.text").add_modifier(marked))
                            }
                            false => Span::raw(text),
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        if !docs.is_empty() {
            let rule = "─".repeat(usize::from(body.width));
            lines.push(Line::from(Span::styled(rule, theme.style("pane.border"))));
            lines.extend(docs.into_iter().map(Line::from));
        }
        frame.render_widget(Paragraph::new(lines).style(theme.style("hover.text")), body);
    }
}

/// Cuts `rows` to `most` of them: the first ones, unless the active parameter is further
/// down, then those that end with it (or start with it, when it is longer than that).
fn keep_active(rows: &mut Vec<Vec<Run>>, most: usize) {
    let active = |row: &Vec<Run>| row.iter().any(|(_, active)| *active);
    let first = rows.iter().position(active).unwrap_or(0);
    let last = rows.iter().rposition(active).unwrap_or(0);
    let start = (last + 1).saturating_sub(most).min(first);
    rows.drain(..start);
    rows.truncate(most);
}

/// The label broken into rows of at most `width` columns, in runs that say which part is the
/// `active` parameter (a byte range of the label).
fn label_rows(label: &str, active: Option<Range<usize>>, width: usize) -> Vec<Vec<Run>> {
    let mut rows: Vec<Vec<Run>> = vec![Vec::new()];
    let mut used = 0;
    for (byte, character) in label.char_indices() {
        let columns = character.width().unwrap_or(0);
        if used + columns > width && used > 0 {
            rows.push(Vec::new());
            used = 0;
        }
        used += columns;
        let marked = active.as_ref().is_some_and(|range| range.contains(&byte));
        let row = rows.last_mut().expect("there is always a row");
        match row.last_mut() {
            Some((text, same)) if *same == marked => text.push(character),
            _ => row.push((character.to_string(), marked)),
        }
    }
    rows
}

#[cfg(test)]
mod tests;
