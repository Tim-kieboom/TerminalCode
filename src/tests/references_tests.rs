//! Find references, from `shift+f12` to the place gone to and `f4` stepping through the list,
//! against a fake server that names the places a test gives it.

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use crossterm::event::KeyCode;
use serde_json::{Value, json};

use super::completion_tests::{Answer, Rig};
use crate::buffer::Position;
use crate::lsp::Message;

fn provider() -> Value {
    json!({ "textDocumentSync": 2, "referencesProvider": true })
}

fn place(folder: &str, name: &str, line: u32) -> Value {
    json!({
        "uri": format!("{folder}/{name}"),
        "range": {
            "start": { "line": line, "character": 0 },
            "end": { "line": line, "character": 4 },
        },
    })
}

/// Names these places of files next to the one that was asked about (in this order).
fn places(wanted: &'static [(&'static str, u32)]) -> Answer {
    Arc::new(move |params| {
        let uri = params["textDocument"]["uri"].as_str().unwrap();
        let (folder, _) = uri.rsplit_once('/').unwrap();
        Value::Array(
            wanted
                .iter()
                .map(|(name, line)| place(folder, name, *line))
                .collect(),
        )
    })
}

const SOURCE: &str = "fn main() {\n    let value = other(1);\n}\n";

/// The places, given out of order: the list has to sort them by file and line.
const THREE: &[(&str, u32)] = &[("util.rs", 9), ("lib.rs", 4), ("main.rs", 1)];

fn rig(answer: Answer) -> Rig {
    rig_with(provider(), answer)
}

fn rig_with(capabilities: Value, answer: Answer) -> Rig {
    let mut rig = Rig::start(capabilities, SOURCE, answer);
    let lib: String = (1..=20).map(|n| format!("line {n}\n")).collect();
    fs::write(rig._dir.path().join("src/lib.rs"), lib).unwrap();
    let util: String = (1..=20).map(|n| format!("    util {n}\n")).collect();
    fs::write(rig._dir.path().join("src/util.rs"), util).unwrap();
    rig.screen();
    rig
}

impl Rig {
    fn shift_f12_on_value(&mut self) {
        self.app
            .state_mut()
            .edit(|editor| editor.go_to(Position::new(1, 10)));
        self.screen();
        self.app.handle_input(crossterm::event::Event::Key(
            crossterm::event::KeyEvent::new(KeyCode::F(12), crossterm::event::KeyModifiers::SHIFT),
        ));
    }

    fn reference_requests(&self) -> Vec<Value> {
        let mut found = Vec::new();
        while let Ok(message) = self.received.recv_timeout(Duration::from_millis(150)) {
            if let Message::Request { method, params, .. } = message
                && method == "textDocument/references"
            {
                found.push(params);
            }
        }
        found
    }

    fn open_list(&mut self) {
        self.shift_f12_on_value();
        self.pump_until(|app| app.state().definition_list().is_some());
    }

    fn step(&mut self, code: KeyCode, modifiers: crossterm::event::KeyModifiers) {
        self.app.handle_input(crossterm::event::Event::Key(
            crossterm::event::KeyEvent::new(code, modifiers),
        ));
    }

    /// `f4` (forward) or `shift+f4`.
    fn f4(&mut self, forward: bool) {
        let modifiers = match forward {
            true => crossterm::event::KeyModifiers::NONE,
            false => crossterm::event::KeyModifiers::SHIFT,
        };
        self.step(KeyCode::F(4), modifiers);
    }
}

#[test]
fn the_request_names_the_word_and_asks_for_the_declaration_too() {
    let mut rig = rig(places(THREE));

    rig.open_list();

    let requests = rig.reference_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0]["position"],
        json!({ "line": 1, "character": 10 })
    );
    assert_eq!(
        requests[0]["context"],
        json!({ "includeDeclaration": true })
    );
}

#[test]
fn the_places_are_listed_by_file_and_line_in_a_box_called_references() {
    let mut rig = rig(places(THREE));

    rig.open_list();

    let screen = rig.screen();
    assert!(screen.contains("References (3)"), "{screen}");
    let list = rig.app.state().definition_list().unwrap();
    let rows: Vec<_> = list
        .entries()
        .iter()
        .map(|entry| entry.place.as_str())
        .collect();
    assert_eq!(rows, ["src/lib.rs:5", "src/main.rs:2", "src/util.rs:10"]);
    assert_eq!(list.entries()[2].text, "util 10");
    assert_eq!(
        rig.name(),
        "main.rs",
        "the cursor stays until one is chosen"
    );
}

#[test]
fn enter_goes_to_the_place_and_back_returns() {
    let mut rig = rig(places(THREE));
    rig.open_list();

    rig.press(KeyCode::Down);
    rig.press(KeyCode::Down);
    rig.press(KeyCode::Enter);

    assert!(!rig.list_open());
    assert_eq!(rig.name(), "util.rs");
    assert_eq!(rig.head(), Position::new(9, 0));
    rig.step(KeyCode::Char(','), crossterm::event::KeyModifiers::ALT);
    assert_eq!(rig.name(), "main.rs");
    assert_eq!(rig.head(), Position::new(1, 10));
}

#[test]
fn f4_steps_through_the_places_after_the_list_is_closed_and_goes_round() {
    let mut rig = rig(places(THREE));
    rig.open_list();
    rig.press(KeyCode::Esc);
    assert!(!rig.list_open());

    rig.f4(true);
    assert_eq!(
        (rig.name(), rig.head()),
        ("lib.rs".to_owned(), Position::new(4, 0))
    );
    assert!(rig.told().contains("reference 1 of 3"), "{}", rig.told());
    rig.f4(true);
    assert_eq!(
        (rig.name(), rig.head()),
        ("main.rs".to_owned(), Position::new(1, 0))
    );
    rig.f4(true);
    assert_eq!(rig.name(), "util.rs");
    rig.f4(true);
    assert_eq!(
        rig.name(),
        "lib.rs",
        "after the last it goes round to the first"
    );
    rig.f4(false);
    assert_eq!(rig.name(), "util.rs", "shift+f4 goes back round");
}

#[test]
fn f4_goes_on_from_the_place_chosen_in_the_list() {
    let mut rig = rig(places(THREE));
    rig.open_list();
    rig.press(KeyCode::Down);
    rig.press(KeyCode::Enter);
    assert_eq!(rig.name(), "main.rs");

    rig.f4(true);

    assert_eq!(rig.name(), "util.rs");
}

#[test]
fn no_references_says_so_and_opens_no_list() {
    let mut rig = rig(Arc::new(|_| Value::Null));

    rig.shift_f12_on_value();
    rig.pump_until(|app| {
        app.state()
            .notifications()
            .texts()
            .iter()
            .any(|text| text.contains("no references found"))
    });

    assert!(!rig.list_open());
}

#[test]
fn a_server_that_does_not_find_references_is_not_asked() {
    let mut rig = rig_with(json!({ "textDocumentSync": 2 }), places(THREE));

    rig.shift_f12_on_value();

    assert!(
        rig.told().contains("does not find references"),
        "{}",
        rig.told()
    );
    assert!(rig.reference_requests().is_empty());
}

#[test]
fn a_server_error_is_told_and_opens_no_list() {
    let mut rig = rig(Arc::new(|_| json!({ "__error": "content modified" })));

    rig.shift_f12_on_value();
    rig.pump_until(|app| app.state().notifications().has_errors());

    assert!(!rig.list_open());
}

#[test]
fn away_from_any_word_it_says_so() {
    let mut rig = rig(places(THREE));
    rig.app
        .state_mut()
        .edit(|editor| editor.go_to(Position::new(0, 8)));
    rig.screen();

    rig.step(KeyCode::F(12), crossterm::event::KeyModifiers::SHIFT);

    assert!(
        rig.told().contains("no word at the cursor"),
        "{}",
        rig.told()
    );
}

#[test]
fn the_palette_lists_the_command() {
    let titles: Vec<_> = crate::event::action::Action::palette_actions()
        .iter()
        .filter_map(|action| action.title())
        .collect();

    assert!(titles.contains(&"Navigate: Find References"));
}

/// The real `rust-analyzer`: the places a function is used, the declaration included, listed
/// and stepped through. Run by hand:
/// `cargo test real_rust_analyzer_finds_references -- --ignored --nocapture`.
#[cfg(unix)]
#[test]
#[ignore = "needs rust-analyzer on the PATH; run by hand"]
fn real_rust_analyzer_finds_references_to_a_function_and_f4_steps_through_them() {
    let source = "fn main() {\n    helper(1);\n    helper(2);\n}\n\nfn helper(n: u32) {}\n";
    let mut rig = Rig::real(source);
    rig.go_to_text("helper(1)", 2);

    // The server may still be loading and say nothing at first: ask until it answers.
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    while !rig.list_open() {
        assert!(
            std::time::Instant::now() < deadline,
            "references never arrived; status {:?}, told {}",
            rig.app.state().lsp_status(),
            rig.told()
        );
        rig.screen();
        rig.step(KeyCode::F(12), crossterm::event::KeyModifiers::SHIFT);
        let tried = std::time::Instant::now() + Duration::from_secs(6);
        while std::time::Instant::now() < tried && !rig.list_open() {
            while let Ok(event) = rig.events.try_recv() {
                rig.app.handle_event(event);
            }
            rig.app.lsp_sync();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    let lines: Vec<_> = rig
        .app
        .state()
        .definition_list()
        .unwrap()
        .entries()
        .iter()
        .map(|entry| entry.place.clone())
        .collect();
    assert_eq!(
        lines,
        ["src/main.rs:2", "src/main.rs:3", "src/main.rs:6"],
        "the calls and the declaration"
    );

    rig.press(KeyCode::Esc);
    rig.f4(true);
    assert_eq!(rig.head().line, 1);
    rig.f4(true);
    assert_eq!(rig.head().line, 2);
    rig.f4(true);
    assert_eq!(rig.head().line, 5);
}
