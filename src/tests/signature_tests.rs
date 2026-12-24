//! Signature help, from typing `(` and `,` or `ctrl+shift+space` to the box above the cursor,
//! against a fake server that answers the way the test says.

use std::sync::Arc;
use std::time::Duration;

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ropey::Rope;
use serde_json::{Value, json};

use super::completion_tests::{Answer, Rig};
use crate::app::enclosing_call;
use crate::lsp::Message;

// Blank lines first, so that there is room above the cursor for the documentation too.
const SOURCE: &str = "\n\n\n\n\n\n\nfn area(a: u8, b: u8) {}\nfn main() {\n    area";
const LABEL: &str = "fn area(a: u8, b: u8)";

fn provider() -> Value {
    json!({
        "textDocumentSync": 2,
        "signatureHelpProvider": { "triggerCharacters": ["("], "retriggerCharacters": [","] },
    })
}

/// The signature of `area`, with the second parameter active once a `,` was typed.
fn answer() -> Answer {
    Arc::new(|params| {
        let comma = params["context"]["triggerCharacter"] == ",";
        json!({
            "signatures": [{
                "label": LABEL,
                "documentation": "Adds up the area.",
                "parameters": [{ "label": [8, 13] }, { "label": [15, 20] }],
            }],
            "activeParameter": usize::from(comma),
        })
    })
}

fn rig_with(capabilities: Value, answer: Answer) -> Rig {
    let mut rig = Rig::start(capabilities, SOURCE, answer);
    rig.screen();
    rig
}

fn rig() -> Rig {
    rig_with(provider(), answer())
}

impl Rig {
    /// Types `text` a key at a time with a frame after each, as the loop does.
    fn type_in_call(&mut self, text: &str) {
        for c in text.chars() {
            self.press(KeyCode::Char(c));
            self.frame();
            self.app.signature_step();
        }
    }

    fn ctrl_shift_space(&mut self) {
        self.app.handle_input(Event::Key(KeyEvent::new(
            KeyCode::Char(' '),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        )));
    }

    fn wait_for_signature(&mut self) {
        self.pump_until(|app| app.state().signature_box().is_some());
    }

    /// The text of the signature on show, and the part of it that is marked.
    fn signature(&self) -> Option<(String, String)> {
        let shown = self.app.state().signature_box()?.signature();
        let marked = shown
            .active_range()
            .map(|range| shown.label[range].to_owned())
            .unwrap_or_default();
        Some((shown.label.clone(), marked))
    }

    fn told_about_calls(&self) -> String {
        self.app.state().notifications().texts().join("|")
    }

    fn signature_requests(&self) -> Vec<Value> {
        let mut found = Vec::new();
        while let Ok(message) = self.received.recv_timeout(Duration::from_millis(150)) {
            if let Message::Request { method, params, .. } = message
                && method == "textDocument/signatureHelp"
            {
                found.push(params);
            }
        }
        found
    }
}

#[test]
fn typing_the_opening_bracket_shows_the_signature_with_the_first_parameter_marked() {
    let mut rig = rig();

    rig.type_in_call("(");
    rig.wait_for_signature();

    assert_eq!(
        rig.signature(),
        Some((LABEL.to_owned(), "a: u8".to_owned()))
    );
    let screen = rig.screen();
    assert!(screen.contains(LABEL), "{screen}");
    assert!(screen.contains("Adds up the area."), "{screen}");
}

#[test]
fn the_request_names_the_bracket_as_what_was_typed() {
    let mut rig = rig();

    rig.type_in_call("(");
    rig.wait_for_signature();

    let asked = rig.signature_requests();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["context"]["triggerKind"], 2);
    assert_eq!(asked[0]["context"]["triggerCharacter"], "(");
    assert_eq!(asked[0]["context"]["isRetrigger"], false);
}

#[test]
fn a_comma_asks_again_and_the_mark_moves_to_the_next_parameter() {
    let mut rig = rig();
    rig.type_in_call("(1");
    rig.wait_for_signature();

    rig.type_in_call(",");
    rig.pump_until(|app| {
        app.state()
            .signature_box()
            .is_some_and(|shown| shown.signature().active == Some(1))
    });

    assert_eq!(rig.signature().unwrap().1, "b: u8");
    let asked = rig.signature_requests();
    let last = asked.last().unwrap();
    assert_eq!(last["context"]["triggerCharacter"], ",");
    assert_eq!(last["context"]["isRetrigger"], true);
}

#[test]
fn the_closing_bracket_takes_the_box_away() {
    let mut rig = rig();
    rig.type_in_call("(1, 2");
    rig.wait_for_signature();

    rig.type_in_call(")");

    assert!(rig.app.state().signature_box().is_none());
}

#[test]
fn esc_takes_the_box_away_and_typing_on_does_not_bring_it_back() {
    let mut rig = rig();
    rig.type_in_call("(");
    rig.wait_for_signature();

    rig.press(KeyCode::Esc);
    rig.type_in_call("1");

    assert!(rig.app.state().signature_box().is_none());
    assert!(rig.text().ends_with("area(1)") || rig.text().ends_with("area(1"));
}

#[test]
fn esc_with_no_box_is_left_for_whatever_else_it_does() {
    let mut rig = rig();

    rig.press(KeyCode::Esc);

    assert!(rig.app.state().signature_box().is_none());
}

#[test]
fn moving_the_cursor_out_of_the_call_takes_the_box_away() {
    let mut rig = rig();
    rig.type_in_call("(1, 2");
    rig.wait_for_signature();

    rig.app
        .state_mut()
        .edit(|editor| editor.go_to(crate::buffer::Position::new(0, 0)));
    rig.frame();
    rig.app.signature_step();

    assert!(rig.app.state().signature_box().is_none());
}

#[test]
fn the_key_shows_the_signature_of_the_call_the_cursor_is_in() {
    let mut rig = rig();
    rig.type_in_call("(1, ");
    rig.pump_until(|app| app.state().signature_box().is_some());
    rig.press(KeyCode::Esc);
    assert!(rig.app.state().signature_box().is_none());

    rig.ctrl_shift_space();
    rig.wait_for_signature();

    assert_eq!(rig.signature().unwrap().0, LABEL);
    let asked = rig.signature_requests();
    assert_eq!(asked.last().unwrap()["context"]["triggerKind"], 1);
}

#[test]
fn the_key_outside_a_call_says_so_and_asks_nothing() {
    let mut rig = rig();

    rig.ctrl_shift_space();

    assert!(
        rig.told_about_calls().contains("not inside a call"),
        "{}",
        rig.told_about_calls()
    );
    assert!(rig.signature_requests().is_empty());
}

#[test]
fn a_server_without_signature_help_is_not_asked_and_the_user_is_told() {
    let mut rig = rig_with(json!({ "textDocumentSync": 2 }), answer());

    rig.type_in_call("(");
    rig.ctrl_shift_space();

    assert!(rig.app.state().signature_box().is_none());
    assert!(
        rig.told_about_calls()
            .contains("no language server with signature help"),
        "{}",
        rig.told_about_calls()
    );
    assert!(rig.signature_requests().is_empty());
}

#[test]
fn a_call_the_server_knows_nothing_about_shows_no_box_and_the_key_says_so() {
    let mut rig = rig_with(provider(), Arc::new(|_| Value::Null));

    rig.type_in_call("(");
    rig.app.signature_step();
    rig.pump_until(|app| app.lsp_pending_signature_is_none());
    assert!(rig.app.state().signature_box().is_none());
    assert_eq!(rig.told_about_calls(), "");

    rig.ctrl_shift_space();
    rig.pump_until(|app| {
        app.state()
            .notifications()
            .texts()
            .join("|")
            .contains("no signature for this call")
    });
}

#[test]
fn another_tab_takes_the_box_away() {
    let mut rig = rig();
    rig.type_in_call("(");
    rig.wait_for_signature();

    rig.app
        .state_mut()
        .set_focus(crate::app::state::Focus::Explorer);
    rig.frame();
    rig.app.signature_step();

    assert!(rig.app.state().signature_box().is_none());
}

fn call_at(text: &str) -> Option<usize> {
    // The cursor is where the `^` is.
    let cursor = text.find('^').expect("a cursor");
    let text = text.replace('^', "");
    enclosing_call(&Rope::from_str(&text), cursor)
}

#[test]
fn the_call_is_the_nearest_bracket_that_is_not_closed() {
    assert_eq!(call_at("f(a, ^"), Some(1));
    assert_eq!(call_at("f(g(a), ^"), Some(1));
    assert_eq!(call_at("f(g(a^"), Some(3));
    assert_eq!(call_at("f(a, g(b, c)^"), Some(1));
}

#[test]
fn no_call_when_every_bracket_before_the_cursor_is_closed() {
    assert_eq!(call_at("f(a)^"), None);
    assert_eq!(call_at("let x = 1;^"), None);
    assert_eq!(call_at("^"), None);
}

#[test]
fn a_block_or_a_statement_between_the_cursor_and_the_bracket_ends_the_call() {
    assert_eq!(call_at("f(|| { x^"), None);
    assert_eq!(call_at("f(a); g^"), None);
}

#[test]
fn a_list_in_the_arguments_is_part_of_the_call() {
    assert_eq!(call_at("f([1, 2], [3^"), Some(1));
    assert_eq!(call_at("f(v[g(1)], ^"), Some(1));
}

#[test]
fn a_multibyte_text_gives_a_byte_offset() {
    // `é` takes two bytes.
    assert_eq!(call_at("é(a^"), Some(2));
}

#[cfg(unix)]
#[test]
#[ignore = "needs rust-analyzer on the PATH; run by hand"]
fn real_rust_analyzer_gives_the_signature_with_the_second_parameter_marked() {
    use std::time::Instant;

    let source = "fn helper(a: u32, b: &str) {}\n\nfn main() {\n    helper(1, \"x\");\n}\n";
    let mut rig = Rig::real(source);
    rig.go_to_text("\"x\"", 1);

    // The server may still be loading and say nothing at first: ask until it answers.
    let deadline = Instant::now() + Duration::from_secs(120);
    while rig.app.state().signature_box().is_none() {
        assert!(
            Instant::now() < deadline,
            "no signature; status {:?}, told {}",
            rig.app.state().lsp_status(),
            rig.told_about_calls()
        );
        rig.screen();
        rig.ctrl_shift_space();
        let tried = Instant::now() + Duration::from_secs(6);
        while Instant::now() < tried && rig.app.state().signature_box().is_none() {
            while let Ok(event) = rig.events.try_recv() {
                rig.app.handle_event(event);
            }
            rig.app.lsp_sync();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    let (label, marked) = rig.signature().unwrap();
    assert!(label.contains("fn helper(a: u32, b: &str)"), "{label}");
    assert_eq!(marked, "b: &str");
}

#[test]
fn a_closed_block_or_struct_in_an_earlier_argument_is_skipped() {
    assert_eq!(call_at("f(|x| { a; }, ^"), Some(1));
    assert_eq!(call_at("f(P { x: 1 }, ^"), Some(1));
    assert_eq!(call_at("f(|| { g(); { h } }, ^"), Some(1));
    assert_eq!(call_at("fn f() { if x { } g^"), None);
}

#[test]
fn a_trigger_typed_while_the_answer_is_awaited_asks_again() {
    let mut rig = rig();

    // No answer is taken between the two brackets.
    rig.type_in_call("((");

    assert_eq!(rig.signature_requests().len(), 2);
}
