use serde_json::{Value, json};

use crate::LspError;
use crate::position::LspPosition;
use crate::symbols::{
    document_offered, kind_label, parse_document_symbols, parse_workspace_symbols,
    request_document, request_workspace, workspace_offered,
};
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
fn nothing_is_no_symbols_and_a_tree_is_flattened_with_its_depth() {
    assert_eq!(
        parse_document_symbols(&Value::Null, "file:///p/a.rs").unwrap(),
        []
    );

    let found = parse_document_symbols(
        &json!([
            {
                "name": "Shape", "kind": 23,
                "range": range((0, 0), (9, 1)), "selectionRange": range((0, 7), (0, 12)),
                "children": [
                    {
                        "name": "area", "kind": 6,
                        "range": range((2, 4), (4, 5)), "selectionRange": range((2, 7), (2, 11)),
                    },
                    { "name": "no range", "kind": 6 },
                ],
            },
            { "name": "main", "kind": 12, "range": range((11, 0), (13, 1)) },
        ]),
        "file:///p/a.rs",
    )
    .unwrap();

    let shown: Vec<_> = found
        .iter()
        .map(|symbol| (symbol.name.as_str(), symbol.depth, symbol.start))
        .collect();
    assert_eq!(
        shown,
        [
            ("Shape", 0, at(0, 7)),
            ("area", 1, at(2, 7)),
            ("main", 0, at(11, 0))
        ]
    );
    assert!(found.iter().all(|symbol| symbol.uri == "file:///p/a.rs"));
}

#[test]
fn a_symbol_spans_the_cursor_inside_its_whole_range_and_not_only_its_name() {
    let found = parse_document_symbols(
        &json!([{
            "name": "area", "kind": 6,
            "range": range((2, 4), (4, 5)), "selectionRange": range((2, 7), (2, 11)),
        }]),
        "file:///p/a.rs",
    )
    .unwrap();

    assert!(found[0].spans(at(3, 0)));
    assert!(found[0].spans(at(4, 5)));
    assert!(!found[0].spans(at(5, 0)));
    assert!(!found[0].spans(at(2, 3)));
}

#[test]
fn a_flat_list_keeps_its_container_and_its_own_file() {
    let found = parse_document_symbols(
        &json!([{
            "name": "area", "kind": 6, "containerName": "Shape",
            "location": { "uri": "file:///p/a.rs", "range": range((2, 7), (2, 11)) },
        }]),
        "file:///p/a.rs",
    )
    .unwrap();

    assert_eq!(found[0].container.as_deref(), Some("Shape"));
    assert_eq!(found[0].start, at(2, 7));
    assert_eq!(found[0].depth, 0);
}

#[test]
fn a_project_answer_reads_symbols_of_other_files_and_a_location_without_a_range() {
    let found = parse_workspace_symbols(&json!([
        {
            "name": "Shape", "kind": 23, "containerName": "",
            "location": { "uri": "file:///p/shape.rs", "range": range((0, 7), (0, 12)) },
        },
        { "name": "Other", "kind": 23, "location": { "uri": "file:///p/other.rs" } },
        { "name": "broken", "kind": 12 },
    ]))
    .unwrap();

    let shown: Vec<_> = found
        .iter()
        .map(|symbol| (symbol.name.as_str(), symbol.uri.as_str(), symbol.start))
        .collect();
    assert_eq!(
        shown,
        [
            ("Shape", "file:///p/shape.rs", at(0, 7)),
            ("Other", "file:///p/other.rs", at(0, 0)),
        ]
    );
    assert_eq!(found[0].container, None, "an empty container is none");
}

#[test]
fn an_answer_that_is_not_a_list_names_its_method() {
    let Err(LspError::Unexpected { method, .. }) = parse_workspace_symbols(&json!("a")) else {
        panic!("a string was read as symbols");
    };
    assert_eq!(method, "workspace/symbol");

    let Err(LspError::Unexpected { method, .. }) =
        parse_document_symbols(&json!({}), "file:///p/a.rs")
    else {
        panic!("an object was read as symbols");
    };
    assert_eq!(method, "textDocument/documentSymbol");
}

#[test]
fn a_server_says_which_symbol_requests_it_answers() {
    assert!(document_offered(&json!({ "documentSymbolProvider": true })));
    assert!(document_offered(
        &json!({ "documentSymbolProvider": { "label": "x" } })
    ));
    assert!(!document_offered(
        &json!({ "workspaceSymbolProvider": true })
    ));
    assert!(workspace_offered(
        &json!({ "workspaceSymbolProvider": true })
    ));
    assert!(!workspace_offered(
        &json!({ "workspaceSymbolProvider": false })
    ));
}

#[test]
fn every_kind_has_a_word() {
    assert_eq!(kind_label(12), "function");
    assert_eq!(kind_label(23), "struct");
    assert_eq!(kind_label(99), "symbol");
}

#[test]
fn the_requests_carry_the_document_and_the_query_and_the_answers_come_back_read() {
    let rig = connect(|server| {
        server.start_up();
        let (id, params) = server.expect_request("textDocument/documentSymbol");
        assert_eq!(params["textDocument"], json!({ "uri": "file:///p/a.rs" }));
        server.respond(
            id,
            json!([{ "name": "main", "kind": 12, "range": range((0, 0), (2, 1)) }]),
        );
        let (id, params) = server.expect_request("workspace/symbol");
        assert_eq!(params["query"], json!("sha"));
        server.respond(
            id,
            json!([{
                "name": "Shape", "kind": 23,
                "location": { "uri": "file:///p/b.rs", "range": range((1, 1), (1, 6)) },
            }]),
        );
    });
    crate::initialize(
        &rig.connection,
        std::path::Path::new(super::handshake_tests::root_for_tests()),
        &Value::Null,
        PATIENCE,
    )
    .unwrap();

    let mut document = request_document(&rig.connection, "file:///p/a.rs").unwrap();
    let mut project = request_workspace(&rig.connection, "sha").unwrap();
    let deadline = std::time::Instant::now() + PATIENCE;
    let (mut in_document, mut in_project) = (None, None);
    while in_document.is_none() || in_project.is_none() {
        in_document = in_document.or_else(|| document.try_take());
        in_project = in_project.or_else(|| project.try_take());
        assert!(std::time::Instant::now() < deadline, "no answer");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    assert_eq!(in_document.unwrap().unwrap()[0].name, "main");
    assert_eq!(in_project.unwrap().unwrap()[0].uri, "file:///p/b.rs");
    rig.server.finish();
}
