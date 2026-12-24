//! Document highlights: what a server offers and the answer read as places.

use serde_json::{Value, json};

use crate::highlight::{offered, parse_highlights};
use crate::{LspError, LspPosition};

#[test]
fn a_server_says_whether_it_highlights() {
    assert!(offered(&json!({ "documentHighlightProvider": true })));
    assert!(offered(&json!({ "documentHighlightProvider": {} })));
    assert!(!offered(&json!({ "documentHighlightProvider": false })));
    assert!(!offered(&json!({})));
}

#[test]
fn each_place_is_read_with_its_start_and_end() {
    let answer = json!([
        { "range": { "start": { "line": 0, "character": 4 }, "end": { "line": 0, "character": 5 } }, "kind": 3 },
        { "range": { "start": { "line": 2, "character": 1 }, "end": { "line": 2, "character": 2 } } },
        { "kind": 1 },
    ]);
    let at = |line, character| LspPosition { line, character };

    assert_eq!(
        parse_highlights(&answer).unwrap(),
        [(at(0, 4), at(0, 5)), (at(2, 1), at(2, 2))]
    );
}

#[test]
fn null_is_no_places_and_anything_else_is_an_error() {
    assert!(parse_highlights(&Value::Null).unwrap().is_empty());
    let Err(LspError::Unexpected { method, .. }) = parse_highlights(&json!("x")) else {
        panic!("a string was read as highlights");
    };
    assert_eq!(method, "textDocument/documentHighlight");
}
