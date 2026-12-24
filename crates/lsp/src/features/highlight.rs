//! Asking a server where else in the file the thing at a position is used
//! (`textDocument/documentHighlight`), which knows the scopes that a search for the word
//! does not.

use serde_json::{Value, json};

use crate::position::LspPosition;
use crate::{Connection, LspError, PendingReply};

const METHOD: &str = "textDocument/documentHighlight";

/// Whether the capabilities of a server say it answers `textDocument/documentHighlight`.
pub fn offered(capabilities: &Value) -> bool {
    match capabilities.get("documentHighlightProvider") {
        Some(Value::Bool(offered)) => *offered,
        Some(Value::Object(_)) => true,
        _ => false,
    }
}

/// A highlight request that was sent and has not been answered yet.
pub struct PendingHighlights(PendingReply);

impl PendingHighlights {
    /// The places if the answer has come, without waiting: `None` while it has not.
    pub fn try_take(&mut self) -> Option<Result<Vec<(LspPosition, LspPosition)>, LspError>> {
        let answer = self.0.try_take()?;
        Some(answer.and_then(|value| parse_highlights(&value)))
    }
}

/// Asks the server where the thing at `position` of the document `uri` is used in it.
pub fn request(
    connection: &Connection,
    uri: &str,
    position: LspPosition,
) -> Result<PendingHighlights, LspError> {
    let params = json!({
        "textDocument": { "uri": uri },
        "position": { "line": position.line, "character": position.character },
    });
    connection.request(METHOD, params).map(PendingHighlights)
}

/// Reads the answer as the start and end of each place; `null` is none. An entry without a
/// readable range is left out.
pub fn parse_highlights(result: &Value) -> Result<Vec<(LspPosition, LspPosition)>, LspError> {
    match result {
        Value::Null => Ok(Vec::new()),
        Value::Array(places) => Ok(places
            .iter()
            .filter_map(|place| {
                let range = place.get("range")?;
                Some((position(range.get("start")?)?, position(range.get("end")?)?))
            })
            .collect()),
        _ => Err(LspError::Unexpected {
            method: METHOD.to_owned(),
            detail: "it is neither a list nor null".to_owned(),
        }),
    }
}

fn position(value: &Value) -> Option<LspPosition> {
    Some(LspPosition {
        line: u32::try_from(value.get("line")?.as_u64()?).ok()?,
        character: u32::try_from(value.get("character")?.as_u64()?).ok()?,
    })
}
