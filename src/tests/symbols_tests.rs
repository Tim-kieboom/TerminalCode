//! Go to symbol, from `alt+o` and `alt+t` to the place gone to, against a fake server that
//! names the symbols a test gives it.

use std::fs;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use serde_json::{Value, json};

use super::completion_tests::{Answer, Rig};
use crate::buffer::Position;
use crate::lsp::Message;

fn provider() -> Value {
    json!({
        "textDocumentSync": 2,
        "documentSymbolProvider": true,
        "workspaceSymbolProvider": true,
    })
}

fn range(from: (u32, u32), to: (u32, u32)) -> Value {
    json!({
        "start": { "line": from.0, "character": from.1 },
        "end": { "line": to.0, "character": to.1 },
    })
}

const SOURCE: &str = "struct Shape;\nimpl Shape {\n    fn area(&self) {}\n    fn perimeter(&self) {}\n}\nfn main() {}\n";

/// The outline of [`SOURCE`] as a tree.
fn outline() -> Value {
    json!([
        {
            "name": "Shape", "kind": 23,
            "range": range((0, 0), (0, 13)), "selectionRange": range((0, 7), (0, 12)),
        },
        {
            "name": "impl Shape", "kind": 5,
            "range": range((1, 0), (4, 1)), "selectionRange": range((1, 0), (1, 10)),
            "children": [
                {
                    "name": "area", "kind": 6,
                    "range": range((2, 4), (2, 21)), "selectionRange": range((2, 7), (2, 11)),
                },
                {
                    "name": "perimeter", "kind": 6,
                    "range": range((3, 4), (3, 25)), "selectionRange": range((3, 7), (3, 16)),
                },
            ],
        },
        {
            "name": "main", "kind": 12,
            "range": range((5, 0), (5, 12)), "selectionRange": range((5, 3), (5, 7)),
        },
    ])
}

/// Answers `textDocument/documentSymbol` with the outline and `workspace/symbol` with one
/// symbol per query, named after it, in `lib.rs` under the project root `root` (filled in once
/// the project exists).
fn answers(root: Arc<Mutex<String>>) -> Answer {
    Arc::new(
        move |params| match params.get("query").and_then(Value::as_str) {
            None => outline(),
            Some(query) => json!([{
                "name": format!("found_{query}"), "kind": 12, "containerName": "util",
                "location": {
                    "uri": crate::lsp::uri::file_uri(
                    &std::path::Path::new(&*root.lock().unwrap()).join("src").join("lib.rs"),
                ),
                    "range": range((6, 3), (6, 9)),
                },
            }]),
        },
    )
}

fn rig_with(capabilities: Value) -> Rig {
    let root = Arc::new(Mutex::new(String::new()));
    let mut rig = Rig::start(capabilities, SOURCE, answers(Arc::clone(&root)));
    *root.lock().unwrap() = rig._dir.path().display().to_string();
    let lib: String = (1..=20).map(|n| format!("line {n}\n")).collect();
    fs::write(rig._dir.path().join("src/lib.rs"), lib).unwrap();
    rig.screen();
    rig
}

fn rig() -> Rig {
    rig_with(provider())
}

impl Rig {
    fn open_file_symbols(&mut self) {
        self.alt('o');
        self.pump_until(|app| app.state().symbol_picker().is_some());
    }

    fn picker_rows(&self) -> Vec<String> {
        let picker = self.app.state().symbol_picker().unwrap();
        picker.visible().map(|item| item.name.clone()).collect()
    }

    /// Lets the pause after the typing pass, as the loop does when its deadline comes.
    fn let_the_typing_pause(&mut self) {
        let due = self
            .app
            .symbols_deadline()
            .expect("a query waits to be sent");
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        self.app.symbols_due();
    }

    /// The deadline of the typing, when there is one and it has come.
    fn let_the_typing_pause_if_due(&mut self) {
        if self
            .app
            .symbols_deadline()
            .is_some_and(|due| due <= Instant::now())
        {
            self.app.symbols_due();
        }
    }

    fn symbol_requests(&self, method: &str) -> Vec<Value> {
        let mut found = Vec::new();
        while let Ok(message) = self.received.recv_timeout(Duration::from_millis(150)) {
            if let Message::Request {
                method: asked,
                params,
                ..
            } = message
                && asked == method
            {
                found.push(params);
            }
        }
        found
    }
}

#[test]
fn alt_o_lists_the_outline_nested_and_selects_the_symbol_the_cursor_is_in() {
    let mut rig = rig();
    rig.app
        .state_mut()
        .edit(|editor| editor.go_to(Position::new(3, 10)));

    rig.open_file_symbols();

    assert_eq!(
        rig.picker_rows(),
        ["Shape", "impl Shape", "area", "perimeter", "main"]
    );
    let picker = rig.app.state().symbol_picker().unwrap();
    assert_eq!(picker.selected_item().unwrap().name, "perimeter");
    let screen = rig.screen();
    assert!(screen.contains("Go to Symbol in File"), "{screen}");
    assert!(screen.contains("function"), "{screen}");
}

#[test]
fn enter_goes_to_the_name_of_the_symbol_and_back_returns() {
    let mut rig = rig();
    rig.app
        .state_mut()
        .edit(|editor| editor.go_to(Position::new(5, 11)));
    rig.open_file_symbols();

    rig.type_text("area");
    rig.press(KeyCode::Enter);

    assert!(rig.app.state().symbol_picker().is_none());
    assert_eq!(rig.head(), Position::new(2, 7));
    rig.app.handle_input(Event::Key(KeyEvent::new(
        KeyCode::Char(','),
        KeyModifiers::ALT,
    )));
    assert_eq!(rig.head(), Position::new(5, 11), "the jump was recorded");
}

#[test]
fn typing_narrows_the_list_and_esc_closes_it_where_it_was() {
    let mut rig = rig();
    rig.open_file_symbols();

    rig.type_text("per");
    assert_eq!(rig.picker_rows(), ["perimeter"]);
    rig.press(KeyCode::Esc);

    assert!(rig.app.state().symbol_picker().is_none());
    assert_eq!(rig.head(), Position::new(6, 0));
}

#[test]
fn a_server_without_document_symbols_is_not_asked_and_the_user_is_told() {
    let mut rig = rig_with(json!({ "textDocumentSync": 2, "workspaceSymbolProvider": true }));

    rig.alt('o');

    assert!(rig.app.state().symbol_picker().is_none());
    assert!(
        rig.told().contains("does not list its symbols"),
        "{}",
        rig.told()
    );
    assert!(
        rig.symbol_requests("textDocument/documentSymbol")
            .is_empty()
    );
}

#[test]
fn a_file_without_symbols_says_so_instead_of_opening_an_empty_list() {
    let mut rig = Rig::start(provider(), SOURCE, Arc::new(|_| Value::Null));
    rig.screen();

    rig.alt('o');
    rig.pump_until(|app| {
        let told = app.state().notifications().texts().join("|");
        told.contains("no symbols in this file")
    });

    assert!(rig.app.state().symbol_picker().is_none());
}

#[test]
fn alt_t_asks_nothing_until_something_is_typed_then_once_after_the_pause() {
    let mut rig = rig();

    rig.alt('t');
    assert!(rig.app.state().symbol_picker().is_some());
    assert!(
        rig.app.symbols_deadline().is_none(),
        "nothing waits to be sent"
    );
    rig.type_text("ab");
    rig.let_the_typing_pause();
    rig.pump_until(|app| {
        app.state()
            .symbol_picker()
            .is_some_and(|picker| picker.visible().count() == 1)
    });

    let asked = rig.symbol_requests("workspace/symbol");
    assert_eq!(asked.len(), 1, "one query for the two letters: {asked:?}");
    assert_eq!(asked[0]["query"], json!("ab"));
    assert_eq!(rig.picker_rows(), ["found_ab"]);
    let screen = rig.screen();
    assert!(screen.contains("util"), "the container is shown: {screen}");
    assert!(
        screen.contains("src/lib.rs:7"),
        "the file and line: {screen}"
    );
}

#[test]
fn choosing_a_symbol_of_the_project_opens_its_file_at_the_name() {
    let mut rig = rig();
    rig.alt('t');
    rig.type_text("x");
    rig.let_the_typing_pause();
    rig.pump_until(|app| {
        app.state()
            .symbol_picker()
            .is_some_and(|picker| picker.visible().count() == 1)
    });

    rig.press(KeyCode::Enter);

    assert!(rig.app.state().symbol_picker().is_none());
    assert_eq!(rig.name(), "lib.rs");
    assert_eq!(rig.head(), Position::new(6, 3));
}

#[test]
fn a_server_without_project_symbols_is_not_asked_and_the_user_is_told() {
    let mut rig = rig_with(json!({ "textDocumentSync": 2, "documentSymbolProvider": true }));

    rig.alt('t');

    assert!(rig.app.state().symbol_picker().is_none());
    assert!(
        rig.told().contains("does not search the project's symbols"),
        "{}",
        rig.told()
    );
}

#[test]
fn closing_the_picker_forgets_the_query_that_was_waiting() {
    let mut rig = rig();
    rig.alt('t');
    rig.type_text("q");

    rig.press(KeyCode::Esc);

    assert!(rig.app.symbols_deadline().is_none());
    assert!(rig.symbol_requests("workspace/symbol").is_empty());
}

#[cfg(unix)]
#[test]
#[ignore = "needs rust-analyzer on the PATH; run by hand"]
fn real_rust_analyzer_lists_the_outline_and_searches_the_project() {
    let source = "struct Shape;\n\nfn helper(n: u32) {}\n\nfn main() {\n    helper(1);\n}\n";
    let mut rig = Rig::real(source);
    rig.go_to_text("helper(1)", 2);

    // The server may still be loading and say nothing at first: ask until it answers.
    let deadline = Instant::now() + Duration::from_secs(120);
    while rig.app.state().symbol_picker().is_none() {
        assert!(
            Instant::now() < deadline,
            "the outline never arrived; status {:?}, told {}",
            rig.app.state().lsp_status(),
            rig.told()
        );
        rig.screen();
        rig.alt('o');
        let tried = Instant::now() + Duration::from_secs(6);
        while Instant::now() < tried && rig.app.state().symbol_picker().is_none() {
            while let Ok(event) = rig.events.try_recv() {
                rig.app.handle_event(event);
            }
            rig.app.lsp_sync();
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    assert_eq!(rig.picker_rows(), ["Shape", "helper", "main"]);
    rig.press(KeyCode::Esc);

    rig.alt('t');
    // Until the server has indexed the project it answers with nothing: type the query again,
    // as a user would, until it does. (It searches types only unless told otherwise, so the
    // query names the struct, not the function.)
    let deadline = Instant::now() + Duration::from_secs(120);
    while !rig.picker_rows().iter().any(|name| name == "Shape") {
        assert!(
            Instant::now() < deadline,
            "no project symbol; told {}",
            rig.told()
        );
        rig.app.handle_input(Event::Key(KeyEvent::new(
            KeyCode::Char('u'),
            KeyModifiers::CONTROL,
        )));
        rig.type_text("Shape");
        let tried = Instant::now() + Duration::from_secs(5);
        while Instant::now() < tried && !rig.picker_rows().iter().any(|name| name == "Shape") {
            rig.let_the_typing_pause_if_due();
            while let Ok(event) = rig.events.try_recv() {
                rig.app.handle_event(event);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    rig.press(KeyCode::Enter);
    assert_eq!(rig.head(), Position::new(0, 7));
}
