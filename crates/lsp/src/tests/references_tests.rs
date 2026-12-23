use serde_json::{Value, json};

use crate::LspError;
use crate::position::LspPosition;
use crate::references::{offered, parse_references, request};
use crate::test_support::{PATIENCE, connect};

fn at(line: u32, character: u32) -> LspPosition {
    LspPosition { line, character }
}

fn range(start: (u32, u32), end: (u32, u32)) -> Value {
    json!({
        "start": { "line": start.0, "character": start.1 },
        "end": { "line": end.0, "character": end.1 },
    })
}

#[test]
fn nothing_is_no_places_and_a_list_is_read_in_order() {
    assert_eq!(parse_references(&Value::Null).unwrap(), []);

    let found = parse_references(&json!([
        { "uri": "file:///p/a.rs", "range": range((1, 0), (1, 3)) },
        { "uri": "file:///p/b.rs", "range": range((7, 2), (7, 5)) },
        { "uri": "file:///p/b.rs", "range": range((7, 2), (7, 5)) },
        { "uri": "file:///p/c.rs" },
    ]))
    .unwrap();

    let places: Vec<_> = found
        .iter()
        .map(|place| (place.uri.as_str(), place.start))
        .collect();
    assert_eq!(
        places,
        [("file:///p/a.rs", at(1, 0)), ("file:///p/b.rs", at(7, 2))]
    );
}

#[test]
fn an_answer_that_is_not_a_list_names_the_references_method() {
    let Err(LspError::Unexpected { method, .. }) = parse_references(&json!("a.rs")) else {
        panic!("a string was read as places");
    };

    assert_eq!(method, "textDocument/references");
}

#[test]
fn a_server_says_whether_it_answers_references() {
    assert!(offered(&json!({ "referencesProvider": true })));
    assert!(offered(
        &json!({ "referencesProvider": { "workDoneProgress": true } })
    ));
    assert!(!offered(&json!({ "referencesProvider": false })));
    assert!(!offered(&json!({})));
}

#[test]
fn the_request_asks_for_the_declaration_too_and_the_answer_comes_back_read() {
    let rig = connect(|server| {
        server.start_up();
        let (id, params) = server.expect_request("textDocument/references");
        assert_eq!(params["textDocument"], json!({ "uri": "file:///p/a.rs" }));
        assert_eq!(params["position"], json!({ "line": 2, "character": 7 }));
        assert_eq!(params["context"], json!({ "includeDeclaration": true }));
        server.respond(
            id,
            json!([{ "uri": "file:///p/b.rs", "range": range((1, 1), (1, 4)) }]),
        );
    });
    crate::initialize(
        &rig.connection,
        std::path::Path::new(super::handshake_tests::root_for_tests()),
        &Value::Null,
        PATIENCE,
    )
    .unwrap();

    let mut pending = request(&rig.connection, "file:///p/a.rs", at(2, 7)).unwrap();
    let deadline = std::time::Instant::now() + PATIENCE;
    let answer = loop {
        if let Some(answer) = pending.try_take() {
            break answer;
        }
        assert!(std::time::Instant::now() < deadline, "no answer");
        std::thread::sleep(std::time::Duration::from_millis(2));
    };

    assert_eq!(answer.unwrap()[0].uri, "file:///p/b.rs");
    rig.server.finish();
}
