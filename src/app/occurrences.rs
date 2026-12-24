//! The other places the thing under the cursor is used, marked in the text. When the cursor
//! has rested on a word for a moment, the language server is asked
//! (`textDocument/documentHighlight`); the marks stay while the cursor is on one of them, and
//! go when it leaves or the text changes.

use std::time::{Duration, Instant};

use super::App;
use super::state::{Focus, Popup};
use crate::buffer::Position;
use crate::ids::DocumentId;
use crate::lsp::{PendingHighlights, ServerKey, from_lsp, to_lsp};

/// How long the cursor rests on a word before the server is asked.
const REST: Duration = Duration::from_millis(200);
/// The most places that are marked.
const MOST: usize = 1000;

/// Where the cursor is, and the text it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spot {
    document: DocumentId,
    version: u64,
    cursor: usize,
}

struct Waiting {
    spot: Spot,
    since: Instant,
    asked: bool,
}

/// What the marks wait for.
#[derive(Default)]
pub(super) struct Occurrences {
    waiting: Option<Waiting>,
    asked: Option<(Spot, PendingHighlights)>,
}

/// The places marked in one document, as it was at one version.
#[derive(Debug, Clone)]
pub(crate) struct Marks {
    pub(crate) document: DocumentId,
    pub(crate) version: u64,
    /// The start and end of each place, in the order of the text.
    pub(crate) places: Vec<(Position, Position)>,
}

impl App {
    /// Whether no question about a word is on its way.
    #[cfg(test)]
    pub(crate) fn occurrences_quiet(&self) -> bool {
        self.lsp.occurrences.asked.is_none()
    }

    /// Where the cursor is, when it is on a word a server could be asked about.
    fn occurrence_spot(&self) -> Option<Spot> {
        if self.state.focus() != Focus::Editor || !matches!(self.state.popup(), Popup::None) {
            return None;
        }
        let document = self.state.workspace().active_document_id()?;
        let version = self.state.workspace().document_version(document)?;
        self.occurrence_target(document)?;
        let editor = self.state.editor();
        let primary = editor.selections().primary();
        if !primary.is_empty() {
            return None;
        }
        let cursor = editor.buffer().position_to_byte(primary.head()).ok()?;
        Some(Spot {
            document,
            version,
            cursor,
        })
    }

    fn occurrence_target(&self, document: DocumentId) -> Option<(ServerKey, String)> {
        let (_, target) = self.lsp.targets.get(&document)?;
        let target = target.as_ref()?;
        let offered = self.lsp.manager.as_ref()?.offers_highlights(&target.key);
        offered.then(|| (target.key.clone(), target.uri.clone()))
    }

    /// Looks at where the cursor is, once for each frame: a move off the marked places takes
    /// the marks away and the wait starts again.
    pub(crate) fn occurrences_watch(&mut self) {
        let spot = self.occurrence_spot();
        if spot.is_some() && self.lsp.occurrences.waiting.as_ref().map(|w| w.spot) == spot {
            return;
        }
        // On another of the marked places the marks still hold.
        if let Some(spot) = spot
            && self.on_a_mark(spot)
        {
            self.lsp.occurrences.waiting = Some(Waiting {
                spot,
                since: Instant::now(),
                asked: true,
            });
            return;
        }
        self.lsp.occurrences.asked = None;
        if self.state.occurrence_marks().is_some() {
            self.state.set_occurrence_marks(None);
            self.needs_redraw = true;
        }
        self.lsp.occurrences.waiting = spot.map(|spot| Waiting {
            spot,
            since: Instant::now(),
            asked: false,
        });
    }

    fn on_a_mark(&self, spot: Spot) -> bool {
        let Some(marks) = self.state.occurrence_marks() else {
            return false;
        };
        let head = self.state.editor().selections().primary().head();
        marks.document == spot.document
            && marks.version == spot.version
            && marks
                .places
                .iter()
                .any(|&(start, end)| start <= head && head <= end)
    }

    /// When the cursor has rested long enough to ask, if it is waiting.
    pub(crate) fn occurrences_deadline(&self) -> Option<Instant> {
        let waiting = self.lsp.occurrences.waiting.as_ref()?;
        (!waiting.asked).then(|| waiting.since + REST)
    }

    /// The cursor has rested: asks where the word at it is used.
    pub(crate) fn occurrences_due(&mut self) {
        let Some(waiting) = self.lsp.occurrences.waiting.as_mut() else {
            return;
        };
        if waiting.asked || waiting.since.elapsed() < REST {
            return;
        }
        waiting.asked = true;
        let spot = waiting.spot;
        let Some((key, uri)) = self.occurrence_target(spot.document) else {
            return;
        };
        let text = self.state.editor().buffer().snapshot();
        // On a word, or just after one (where the cursor is left after typing it).
        let on_word = |byte| super::hover::word_around(&text, byte).is_some();
        let byte = match (on_word(spot.cursor), spot.cursor.checked_sub(1)) {
            (true, _) => spot.cursor,
            (false, Some(before)) if on_word(before) => before,
            _ => return,
        };
        // The server has to know the text as it is before it is asked about it.
        self.lsp_sync();
        let request = self
            .lsp
            .manager
            .as_ref()
            .and_then(|manager| manager.request_highlights(&key, &uri, to_lsp(&text, byte)));
        self.lsp.occurrences.asked = request.map(|request| (spot, request));
    }

    /// The server's answer: marks the places when the cursor is still where it was asked from.
    pub(super) fn occurrences_answer(&mut self) {
        let Some((spot, mut request)) = self.lsp.occurrences.asked.take() else {
            return;
        };
        let Some(result) = request.try_take() else {
            self.lsp.occurrences.asked = Some((spot, request));
            return;
        };
        if self.occurrence_spot() != Some(spot) {
            return;
        }
        let buffer = self.state.editor().buffer();
        let text = buffer.snapshot();
        let mut places: Vec<(Position, Position)> = result
            .unwrap_or_default()
            .into_iter()
            .take(MOST)
            .filter_map(|(start, end)| {
                let start = buffer.byte_to_position(from_lsp(&text, start)).ok()?;
                let end = buffer.byte_to_position(from_lsp(&text, end)).ok()?;
                Some((start, end))
            })
            .collect();
        places.sort();
        let marks = (!places.is_empty()).then_some(Marks {
            document: spot.document,
            version: spot.version,
            places,
        });
        self.state.set_occurrence_marks(marks);
        self.needs_redraw = true;
    }
}
