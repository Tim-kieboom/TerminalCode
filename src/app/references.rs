//! Find references: `shift+f12` asks the server where the word at the cursor is used, the
//! declaration included. The places come in a list grouped by file (the box of the
//! definitions, with another name); `enter` or a click goes to one and records the jump.
//! The list is kept after it closes, so `f4` and `shift+f4` step through the places the way
//! they step through the results of a project search (the newer of the two lists is stepped).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::App;
use super::definition::line_text;
use crate::components::popups::definition_list::{DefinitionList, Entry, short_path};
use crate::files::paths::canonical;
use crate::lsp::uri::uri_to_path;
use crate::lsp::{Location, PendingReferences, ServerKey, to_lsp};

/// How long an answer is waited for before it is given up on.
const PATIENCE: Duration = Duration::from_secs(10);

/// What find references waits for, and the list it gave last.
#[derive(Default)]
pub(super) struct Referencing {
    pending: Option<Pending>,
    last: Option<Stepping>,
}

impl std::fmt::Debug for Referencing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Referencing")
            .field("pending", &self.pending.is_some())
            .field("places", &self.last.as_ref().map(|last| last.places.len()))
            .finish()
    }
}

impl Referencing {
    /// Forgets the list `f4` steps through (a newer one has taken its place).
    pub(super) fn forget_list(&mut self) {
        self.last = None;
    }

    /// The user went to `place` from the list: `f4` goes on from there.
    pub(super) fn went_to(&mut self, place: &Location) {
        let Some(last) = self.last.as_mut() else {
            return;
        };
        if let Some(index) = last.places.iter().position(|each| each == place) {
            last.index = index;
            last.visited = true;
        }
    }
}

struct Pending {
    request: PendingReferences,
    key: ServerKey,
    sent: Instant,
}

/// The places of the last answer, for `f4`.
struct Stepping {
    key: ServerKey,
    places: Vec<Location>,
    index: usize,
    /// Whether the place at `index` was gone to (else a step forward goes to it).
    visited: bool,
}

impl App {
    /// `shift+f12`: where the word at the cursor is used.
    pub(super) fn find_references(&mut self) {
        let Some((document, byte)) = self.word_near_cursor() else {
            self.state.notify("no word at the cursor to look up");
            return;
        };
        let Some((key, uri)) = self.references_target(document) else {
            self.state
                .notify("the language server of this file does not find references");
            return;
        };
        // The server has to know the text as it is before it is asked about it.
        self.lsp_sync();
        let text = self.state.editor().buffer().snapshot();
        let position = to_lsp(&text, byte);
        let request = self
            .lsp
            .manager
            .as_ref()
            .and_then(|manager| manager.request_references(&key, &uri, position));
        match request {
            Some(request) => {
                self.lsp.referencing.pending = Some(Pending {
                    request,
                    key,
                    sent: Instant::now(),
                });
            }
            None => self
                .state
                .notify("the language server did not take the request"),
        }
    }

    /// The server that serves `document` and how it names it, when it answers references.
    fn references_target(&self, document: crate::ids::DocumentId) -> Option<(ServerKey, String)> {
        let (_, target) = self.lsp.targets.get(&document)?;
        let target = target.as_ref()?;
        let offered = self.lsp.manager.as_ref()?.offers_references(&target.key);
        offered.then(|| (target.key.clone(), target.uri.clone()))
    }

    /// The answer to the request in flight, if it has come.
    pub(super) fn references_answer(&mut self) {
        let Some(pending) = self.lsp.referencing.pending.as_mut() else {
            return;
        };
        let Some(result) = pending.request.try_take() else {
            return;
        };
        let Some(pending) = self.lsp.referencing.pending.take() else {
            return;
        };
        match result {
            Err(error) => self.state.notify_error(error.to_string()),
            Ok(found) if found.is_empty() => self.state.notify("no references found"),
            Ok(found) => self.show_references(found, pending.key),
        }
        self.needs_redraw = true;
    }

    /// Gives up on a request that was never answered.
    pub(super) fn references_forget_stale(&mut self) {
        let stale = self
            .lsp
            .referencing
            .pending
            .as_ref()
            .is_some_and(|pending| pending.sent.elapsed() > PATIENCE);
        if stale {
            self.lsp.referencing.pending = None;
            self.state
                .notify("the language server did not say where it is used");
        }
    }

    /// The list of places, grouped by file (files in path order, lines in order), kept for `f4`.
    fn show_references(&mut self, mut found: Vec<Location>, key: ServerKey) {
        let project = canonical(&self.project_root());
        found.sort_by_key(|place| (place_path(place), place.start.line, place.start.character));
        let entries = found
            .iter()
            .map(|location| {
                let path = place_path(location);
                let line = location.start.line as usize;
                Entry {
                    place: format!("{}:{}", short_path(&canonical(&path), &project), line + 1),
                    text: line_text(&path, line),
                    location: location.clone(),
                }
            })
            .collect();
        self.lsp.referencing.last = Some(Stepping {
            key: key.clone(),
            places: found,
            index: 0,
            visited: false,
        });
        self.state
            .open_definition_list(DefinitionList::titled(entries, key, "References"));
    }

    /// `f4` and `shift+f4` while the last list is one of references: goes to the next or
    /// the previous place. Whether it was one (else the search results are stepped).
    pub(super) fn step_reference(&mut self, step: isize) -> bool {
        let Some(last) = self.lsp.referencing.last.as_mut() else {
            return false;
        };
        let len = last.places.len() as isize;
        let from = match (last.visited, step > 0) {
            (false, true) => last.index as isize - 1,
            _ => last.index as isize,
        };
        last.index = (from + step).rem_euclid(len) as usize;
        last.visited = true;
        let (place, key, index) = (
            last.places[last.index].clone(),
            last.key.clone(),
            last.index,
        );
        self.go_to_location(&place, &key);
        self.state
            .notify(format!("reference {} of {len}", index + 1));
        true
    }
}

fn place_path(place: &Location) -> PathBuf {
    uri_to_path(&place.uri).unwrap_or_else(|| PathBuf::from(&place.uri))
}
