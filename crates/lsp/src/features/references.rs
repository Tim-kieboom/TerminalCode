//! Asking a server where the thing at a position is used (`textDocument/references`),
//! the declaration included. The answer is a list of places, read as the answer
//! to a definition request is.

use serde_json::{Value, json};

use super::definition::{Location, parse_locations};
use crate::position::LspPosition;
use crate::{Connection, LspError, PendingReply};

const METHOD: &str = "textDocument/references";

/// Whether the capabilities of a server say it answers `textDocument/references`.
pub fn offered(capabilities: &Value) -> bool {
    match capabilities.get("referencesProvider") {
        Some(Value::Bool(offered)) => *offered,
        Some(Value::Object(_)) => true,
        _ => false,
    }
}

/// A references request that was sent and has not been answered yet.
pub struct PendingReferences(PendingReply);

impl PendingReferences {
    /// The places if the answer has come, without waiting: `None` while it has
    /// not; an empty list when the server has none.
    pub fn try_take(&mut self) -> Option<Result<Vec<Location>, LspError>> {
        let answer = self.0.try_take()?;
        Some(answer.and_then(|value| parse_references(&value)))
    }
}

/// Asks the server where the thing at `position` of the document `uri` is used,
/// where it is declared included.
pub fn request(
    connection: &Connection,
    uri: &str,
    position: LspPosition,
) -> Result<PendingReferences, LspError> {
    let params = json!({
        "textDocument": { "uri": uri },
        "position": { "line": position.line, "character": position.character },
        "context": { "includeDeclaration": true },
    });
    connection.request(METHOD, params).map(PendingReferences)
}

/// Reads the answer to `textDocument/references`: nothing (`null`) or a list of
/// places; one that is not usable is left out, the same place twice is one.
pub fn parse_references(result: &Value) -> Result<Vec<Location>, LspError> {
    parse_locations(METHOD, result)
}
