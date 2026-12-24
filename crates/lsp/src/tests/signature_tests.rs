//! Signature help: what a server offers, the request, and the answer read as a signature.

use serde_json::{Value, json};

use crate::position::LspPosition;
use crate::signature::{Cause, Provider, parse_signature_help, request};
use crate::test_support::{PATIENCE, connect};
use crate::{LspError, Signature};

fn signature(answer: Value) -> Option<Signature> {
    parse_signature_help(&answer).unwrap()
}

#[test]
fn a_server_says_when_it_wants_to_be_asked() {
    let caps = json!({
        "signatureHelpProvider": { "triggerCharacters": ["(", "<"], "retriggerCharacters": [","] },
    });
    let provider = Provider::from_capabilities(&caps).unwrap();

    assert!(provider.triggers_on('('));
    assert!(provider.triggers_on(','));
    assert!(!provider.triggers_on(')'));
    assert!(Provider::from_capabilities(&json!({})).is_none());
    assert!(Provider::from_capabilities(&json!({ "signatureHelpProvider": false })).is_none());
}

#[test]
fn a_trigger_that_is_longer_than_one_character_is_not_one() {
    let caps = json!({ "signatureHelpProvider": { "triggerCharacters": ["(", "::"] } });

    assert_eq!(Provider::from_capabilities(&caps).unwrap().triggers, ['(']);
}

#[test]
fn nothing_to_help_with_is_none() {
    assert_eq!(signature(Value::Null), None);
    assert_eq!(signature(json!({ "signatures": [] })), None);
}

#[test]
fn parameters_given_as_offsets_are_found_in_the_label() {
    let answer = json!({
        "signatures": [{
            "label": "fn area(&self, scale: f32)",
            "parameters": [{ "label": [8, 13] }, { "label": [15, 25] }],
        }],
        "activeParameter": 1,
    });

    let found = signature(answer).unwrap();

    assert_eq!(&found.label[found.active_range().unwrap()], "scale: f32");
    assert_eq!(&found.label[found.parameters[0].clone()], "&self");
}

#[test]
fn offsets_count_utf16_units_not_bytes() {
    // The first character takes two units and four bytes.
    let answer = json!({
        "signatures": [{ "label": "𝒜(a, b)", "parameters": [{ "label": [3, 4] }, { "label": [6, 7] }] }],
        "activeParameter": 1,
    });

    let found = signature(answer).unwrap();

    assert_eq!(&found.label[found.active_range().unwrap()], "b");
}

#[test]
fn parameters_given_as_text_are_found_in_the_label() {
    let answer = json!({
        "signatures": [{ "label": "f(a: u8, b: u8)", "parameters": [{ "label": "a: u8" }, { "label": "b: u8" }] }],
        "activeParameter": 1,
    });

    let found = signature(answer).unwrap();

    assert_eq!(&found.label[found.active_range().unwrap()], "b: u8");
}

#[test]
fn the_active_parameter_is_the_signatures_own_then_the_answers_then_the_first() {
    let own = json!({
        "signatures": [{ "label": "f(a, b)", "activeParameter": 1, "parameters": [{ "label": "a" }, { "label": "b" }] }],
        "activeParameter": 0,
    });
    let shared = json!({
        "signatures": [{ "label": "f(a, b)", "parameters": [{ "label": "a" }, { "label": "b" }] }],
        "activeParameter": 1,
    });
    let neither = json!({
        "signatures": [{ "label": "f(a, b)", "parameters": [{ "label": "a" }, { "label": "b" }] }],
    });

    assert_eq!(signature(own).unwrap().active, Some(1));
    assert_eq!(signature(shared).unwrap().active, Some(1));
    assert_eq!(signature(neither).unwrap().active, Some(0));
}

#[test]
fn a_null_active_parameter_means_none_is_active() {
    let answer = json!({
        "signatures": [{ "label": "f(a)", "parameters": [{ "label": "a" }] }],
        "activeParameter": null,
    });

    let found = signature(answer).unwrap();

    assert_eq!(found.active, None);
    assert_eq!(found.active_range(), None);
}

#[test]
fn an_active_parameter_past_the_list_marks_nothing() {
    let answer = json!({
        "signatures": [{ "label": "f(a)", "parameters": [{ "label": "a" }] }],
        "activeParameter": 3,
    });

    assert_eq!(signature(answer).unwrap().active_range(), None);
}

#[test]
fn the_active_signature_is_the_one_shown_and_the_overloads_are_counted() {
    let answer = json!({
        "signatures": [{ "label": "f(a)" }, { "label": "f(a, b)" }],
        "activeSignature": 1,
    });

    let found = signature(answer).unwrap();

    assert_eq!(found.label, "f(a, b)");
    assert_eq!((found.index, found.count), (1, 2));
}

#[test]
fn an_active_signature_past_the_list_is_the_first() {
    let answer = json!({ "signatures": [{ "label": "f(a)" }], "activeSignature": 5 });

    assert_eq!(signature(answer).unwrap().label, "f(a)");
}

#[test]
fn the_documentation_of_the_signature_and_of_the_active_parameter_are_read_as_plain_text() {
    let answer = json!({
        "signatures": [{
            "label": "f(a, b)",
            "documentation": { "kind": "markdown", "value": "Does **the** thing." },
            "parameters": [
                { "label": "a", "documentation": "first" },
                { "label": "b", "documentation": { "kind": "markdown", "value": "the `second`" } },
            ],
        }],
        "activeParameter": 1,
    });

    assert_eq!(
        signature(answer).unwrap().documentation,
        "Does the thing.\n\nthe second"
    );
}

#[test]
fn a_parameter_that_cannot_be_found_gives_a_signature_without_marks() {
    let answer = json!({
        "signatures": [{ "label": "f(a)", "parameters": [{ "label": "zzz" }] }],
    });

    let found = signature(answer).unwrap();

    assert_eq!(found.label, "f(a)");
    assert!(found.parameters.is_empty());
}

#[test]
fn an_answer_that_is_not_signature_help_is_an_error_naming_the_method() {
    for answer in [json!("text"), json!({ "signatures": 1 }), json!({})] {
        let Err(LspError::Unexpected { method, .. }) = parse_signature_help(&answer) else {
            panic!("{answer} was read as signature help");
        };
        assert_eq!(method, "textDocument/signatureHelp");
    }
}

#[test]
fn the_request_says_why_it_was_asked_and_the_answer_comes_back_read() {
    let rig = connect(|server| {
        server.start_up();
        let (id, params) = server.expect_request("textDocument/signatureHelp");
        assert_eq!(params["textDocument"], json!({ "uri": "file:///p/a.rs" }));
        assert_eq!(params["position"], json!({ "line": 1, "character": 4 }));
        assert_eq!(
            params["context"],
            json!({ "triggerKind": 2, "triggerCharacter": ",", "isRetrigger": true })
        );
        server.respond(id, json!({ "signatures": [{ "label": "f(a, b)" }] }));
    });
    crate::initialize(
        &rig.connection,
        std::path::Path::new(super::handshake_tests::root_for_tests()),
        &Value::Null,
        PATIENCE,
    )
    .unwrap();

    let mut pending = request(
        &rig.connection,
        "file:///p/a.rs",
        LspPosition {
            line: 1,
            character: 4,
        },
        Cause::Typed(','),
        true,
    )
    .unwrap();
    let deadline = std::time::Instant::now() + PATIENCE;
    let answer = loop {
        if let Some(answer) = pending.try_take() {
            break answer;
        }
        assert!(std::time::Instant::now() < deadline, "no answer");
        std::thread::sleep(std::time::Duration::from_millis(2));
    };

    assert_eq!(answer.unwrap().unwrap().label, "f(a, b)");
    rig.server.finish();
}

#[test]
fn a_parameter_given_as_text_is_looked_for_after_the_one_before_it() {
    let marked = |label: &str, active: usize| {
        let found = signature(json!({
            "signatures": [{
                "label": label,
                "parameters": [{ "label": "a" }, { "label": "b" }],
            }],
            "activeParameter": active,
        }))
        .unwrap();
        found.active_range().unwrap()
    };

    // Not the `a` of `max`, nor the `b` that ends `ab`.
    assert_eq!(marked("max(a, b)", 0), 4..5);
    assert_eq!(marked("max(a, b)", 1), 7..8);
    assert_eq!(marked("f(a, ab, b)", 1), 6..7);
}
