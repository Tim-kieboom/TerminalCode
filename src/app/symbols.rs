//! Go to symbol: `alt+o` lists the symbols of the open file (the language server's outline) and
//! `alt+t` searches those of the project. Both are a query over a list (the symbol picker);
//! `enter` or a click goes to the symbol and records the jump. In a file the list comes in one
//! answer and is narrowed here; in the project each query is sent to the server after a short
//! pause in the typing, and an answer to a query that has been replaced is dropped.

use std::time::{Duration, Instant};

use crossterm::event::KeyEvent;

use super::App;
use crate::components::popups::palette::Command;
use crate::components::popups::symbol_picker::{Item, Scope, SymbolPicker};
use crate::components::text::short_path;
use crate::files::paths::canonical;
use crate::ids::DocumentId;
use crate::lsp::uri::uri_to_path;
use crate::lsp::{
    Location, LspPosition, Manager, PendingSymbols, ServerKey, Symbol, kind_label, to_lsp,
};

/// How long an answer is waited for before it is given up on.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long the typing has to stop before the query is sent.
const PAUSE: Duration = Duration::from_millis(150);

/// What go to symbol waits for.
#[derive(Default)]
pub(super) struct Symbolling {
    /// The symbols of the file, asked for and not yet answered.
    document: Option<Pending<DocumentId>>,
    /// The answer to the last query of the project picker, which is the only one wanted.
    project: Option<Pending<()>>,
    /// The server the open picker asks, and names the places it gives.
    key: Option<ServerKey>,
}

impl std::fmt::Debug for Symbolling {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Symbolling")
            .field("document", &self.document.is_some())
            .field("project", &self.project.is_some())
            .finish()
    }
}

struct Pending<T> {
    request: PendingSymbols,
    sent: Instant,
    /// What the answer is for: the document asked about.
    what: T,
    cursor: LspPosition,
}

impl App {
    /// `alt+o`: the symbols of the open file.
    pub(super) fn go_to_symbol_in_file(&mut self) {
        let Some(document) = self.state.workspace().active_document_id() else {
            return;
        };
        let Some((key, uri)) = self.symbols_target(document, Manager::offers_document_symbols)
        else {
            self.state
                .notify("the language server of this file does not list its symbols");
            return;
        };
        // The server has to know the text as it is before it is asked about it.
        self.lsp_sync();
        let editor = self.state.editor();
        let head = editor.selections().primary().head();
        let Ok(byte) = editor.buffer().position_to_byte(head) else {
            return;
        };
        let cursor = to_lsp(&editor.buffer().snapshot(), byte);
        let request = self
            .lsp
            .manager
            .as_ref()
            .and_then(|manager| manager.request_document_symbols(&key, &uri));
        match request {
            Some(request) => {
                self.lsp.symbolling.key = Some(key);
                self.lsp.symbolling.document = Some(Pending {
                    request,
                    sent: Instant::now(),
                    what: document,
                    cursor,
                });
            }
            None => self
                .state
                .notify("the language server did not take the request"),
        }
    }

    /// `alt+t`: opens the search over the symbols of the project; nothing is asked until
    /// something is typed.
    pub(super) fn go_to_symbol_in_project(&mut self) {
        let Some(document) = self.state.workspace().active_document_id() else {
            return;
        };
        let Some((key, _)) = self.symbols_target(document, Manager::offers_workspace_symbols)
        else {
            self.state
                .notify("the language server of this file does not search the project's symbols");
            return;
        };
        self.lsp.symbolling.key = Some(key);
        self.lsp.symbolling.project = None;
        self.state.open_symbol_picker(SymbolPicker::project());
        self.needs_redraw = true;
    }

    /// The server that serves `document` and how it names it, when it `offers` the request.
    fn symbols_target(
        &self,
        document: DocumentId,
        offers: fn(&Manager, &ServerKey) -> bool,
    ) -> Option<(ServerKey, String)> {
        let (_, target) = self.lsp.targets.get(&document)?;
        let target = target.as_ref()?;
        let offered = offers(self.lsp.manager.as_ref()?, &target.key);
        offered.then(|| (target.key.clone(), target.uri.clone()))
    }

    /// The answers that have come: the symbols of the file open the picker; those of the
    /// project replace what the picker shows.
    pub(super) fn symbols_answer(&mut self) {
        self.document_symbols_answer();
        self.project_symbols_answer();
    }

    fn document_symbols_answer(&mut self) {
        let Some(pending) = self.lsp.symbolling.document.as_mut() else {
            return;
        };
        let Some(result) = pending.request.try_take() else {
            return;
        };
        let Some(pending) = self.lsp.symbolling.document.take() else {
            return;
        };
        self.needs_redraw = true;
        // The user went to another file while the server was thinking.
        if self.state.workspace().active_document_id() != Some(pending.what) {
            return;
        }
        match result {
            Err(error) => self.state.notify_error(error.to_string()),
            Ok(symbols) if symbols.is_empty() => self.state.notify("no symbols in this file"),
            Ok(symbols) => {
                let home = symbols
                    .iter()
                    .rposition(|symbol| symbol.spans(pending.cursor));
                let items = symbols.iter().map(|symbol| item(symbol, None)).collect();
                self.state
                    .open_symbol_picker(SymbolPicker::file(items, home.unwrap_or(0)));
            }
        }
    }

    fn project_symbols_answer(&mut self) {
        let Some(pending) = self.lsp.symbolling.project.as_mut() else {
            return;
        };
        let Some(result) = pending.request.try_take() else {
            return;
        };
        self.lsp.symbolling.project = None;
        self.needs_redraw = true;
        let project = canonical(&self.project_root());
        let Some(picker) = self.state.symbol_picker_mut() else {
            return;
        };
        match result {
            Err(error) => {
                picker.set_waiting(false);
                self.state.notify_error(error.to_string());
            }
            Ok(symbols) => picker.set_items(
                symbols
                    .iter()
                    .map(|symbol| item(symbol, Some(&project)))
                    .collect(),
            ),
        }
    }

    /// Gives up on an answer that never came.
    pub(super) fn symbols_tick(&mut self) {
        let stale = |sent: Instant| sent.elapsed() > PATIENCE;
        if self
            .lsp
            .symbolling
            .document
            .as_ref()
            .is_some_and(|p| stale(p.sent))
        {
            self.lsp.symbolling.document = None;
            self.state
                .notify("the language server did not list the symbols");
        }
        if self
            .lsp
            .symbolling
            .project
            .as_ref()
            .is_some_and(|p| stale(p.sent))
        {
            self.lsp.symbolling.project = None;
            if let Some(picker) = self.state.symbol_picker_mut() {
                picker.set_waiting(false);
            }
            self.needs_redraw = true;
        }
        if self.state.symbol_picker_mut().is_none() {
            // The picker is closed: nothing is wanted any more.
            self.lsp.symbolling.project = None;
        }
    }

    /// When the typing in the project picker has paused long enough for the query to be sent.
    pub(crate) fn symbols_deadline(&self) -> Option<Instant> {
        let picker = self.state.symbol_picker()?;
        match picker.scope() {
            Scope::Project => picker.typed_at().map(|at| at + PAUSE),
            Scope::File => None,
        }
    }

    /// The pause is over: sends what was typed.
    pub(crate) fn symbols_due(&mut self) {
        self.send_project_query();
    }

    fn send_project_query(&mut self) {
        let Some(picker) = self.state.symbol_picker_mut() else {
            return;
        };
        let query = picker.query().to_owned();
        picker.sent();
        let Some(key) = self.lsp.symbolling.key.clone() else {
            return;
        };
        let request = self
            .lsp
            .manager
            .as_ref()
            .and_then(|manager| manager.request_workspace_symbols(&key, &query));
        match request {
            // Replacing the one in flight drops its answer: it is for an older query.
            Some(request) => {
                self.lsp.symbolling.project = Some(Pending {
                    request,
                    sent: Instant::now(),
                    what: (),
                    cursor: LspPosition::default(),
                })
            }
            None => {
                if let Some(picker) = self.state.symbol_picker_mut() {
                    picker.set_waiting(false);
                }
                self.state
                    .notify("the language server did not take the request");
            }
        }
        self.needs_redraw = true;
    }

    /// A key while the symbol picker is open.
    pub(super) fn handle_symbol_key(&mut self, key: KeyEvent) {
        let Some(command) = Command::from_key(key) else {
            return;
        };
        let Some(mut picker) = self.state.take_symbol_picker() else {
            return;
        };
        let mut keep_open = true;
        let mut chosen = None;
        match command {
            Command::Insert(c) => picker.insert(c),
            Command::Backspace => picker.backspace(),
            Command::Delete => picker.delete(),
            Command::Caret(caret) => picker.move_caret(caret),
            Command::ClearQuery => picker.clear_query(),
            Command::Previous => picker.select_previous(),
            Command::Next => picker.select_next(),
            Command::Cancel => keep_open = false,
            Command::Run => {
                chosen = picker.selected_item().map(|item| item.location.clone());
                keep_open = chosen.is_none();
            }
        }
        if keep_open {
            self.state.open_symbol_picker(picker);
        }
        self.needs_redraw = true;
        let (Some(place), Some(key)) = (chosen, self.lsp.symbolling.key.clone()) else {
            return;
        };
        self.lsp.symbolling.project = None;
        self.go_to_location(&place, &key);
    }
}

/// A symbol as the picker shows it. In the project (`project` is its root) the file and line
/// are part of the detail; in a file the line is the position in the list.
fn item(symbol: &Symbol, project: Option<&std::path::Path>) -> Item {
    let mut detail = symbol.container.clone().unwrap_or_default();
    if let Some(root) = project {
        let path = uri_to_path(&symbol.uri).unwrap_or_else(|| symbol.uri.clone().into());
        // The root is in its canonical form; so is the path, unless it is already under it.
        let shown = match path.starts_with(root) {
            true => short_path(&path, root),
            false => short_path(&canonical(&path), root),
        };
        let place = format!("{shown}:{}", symbol.start.line + 1);
        detail = match detail.is_empty() {
            true => place,
            false => format!("{detail}  {place}"),
        };
    }
    Item {
        name: symbol.name.clone(),
        kind: kind_label(symbol.kind),
        detail,
        depth: symbol.depth,
        location: Location {
            uri: symbol.uri.clone(),
            start: symbol.start,
            end: symbol.end,
        },
    }
}
