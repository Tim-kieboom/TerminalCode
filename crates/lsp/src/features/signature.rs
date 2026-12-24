//! Asking a server for the signature of the call the cursor is in
//! (`textDocument/signatureHelp`): the text of the signature, which parameter is the one being
//! typed, and what the documentation says.

use std::ops::Range;

use serde_json::{Value, json};

use crate::docs::plain_text;
use crate::position::LspPosition;
use crate::{Connection, LspError, PendingReply};

const METHOD: &str = "textDocument/signatureHelp";

/// What a server says about asking for signatures, from its `signatureHelpProvider`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Provider {
    /// Characters that start the question by themselves (`(`).
    pub triggers: Vec<char>,
    /// Characters that ask again while the box is open (`,`).
    pub retriggers: Vec<char>,
}

impl Provider {
    /// `None` for a server that does not offer signature help.
    pub fn from_capabilities(capabilities: &Value) -> Option<Self> {
        let provider = capabilities.get("signatureHelpProvider")?;
        match provider {
            Value::Object(_) => Some(Self {
                triggers: characters(provider.get("triggerCharacters")),
                retriggers: characters(provider.get("retriggerCharacters")),
            }),
            _ => None,
        }
    }

    /// Whether typing `character` asks for a signature, or asks again for the one on show.
    pub fn triggers_on(&self, character: char) -> bool {
        self.triggers.contains(&character) || self.retriggers.contains(&character)
    }
}

/// The characters of a list of one-character strings; anything longer is not a trigger.
fn characters(list: Option<&Value>) -> Vec<char> {
    list.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|text| {
            let mut chars = text.chars();
            chars.next().filter(|_| chars.next().is_none())
        })
        .collect()
}

/// The signature a server picked for the call, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    /// For example `fn area(&self, scale: f32) -> f32`.
    pub label: String,
    /// The byte range of each parameter in `label`.
    pub parameters: Vec<Range<usize>>,
    /// The parameter being typed: a number past the list means none of them.
    pub active: Option<usize>,
    /// What the signature and the parameter being typed are documented as, as plain text.
    pub documentation: String,
    /// How many signatures the call has (overloads) and which of them this is.
    pub count: usize,
    pub index: usize,
}

impl Signature {
    /// The byte range of the parameter being typed.
    pub fn active_range(&self) -> Option<Range<usize>> {
        self.parameters.get(self.active?).cloned()
    }
}

/// A signature help request that was sent and has not been answered yet.
pub struct PendingSignature(PendingReply);

impl PendingSignature {
    /// The signature if the answer has come, without waiting: `None` while it has not;
    /// `Some(Ok(None))` when there is no call to help with.
    pub fn try_take(&mut self) -> Option<Result<Option<Signature>, LspError>> {
        let answer = self.0.try_take()?;
        Some(answer.and_then(|value| parse_signature_help(&value)))
    }
}

/// How the question came about; the protocol's `triggerKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// Asked for with a key.
    Invoked,
    /// A trigger character was typed.
    Typed(char),
    /// The box is open and the text or the cursor moved.
    Moved,
}

impl Cause {
    fn context(self, open: bool) -> Value {
        match self {
            Self::Invoked => json!({ "triggerKind": 1, "isRetrigger": open }),
            Self::Typed(character) => json!({
                "triggerKind": 2,
                "triggerCharacter": character.to_string(),
                "isRetrigger": open,
            }),
            Self::Moved => json!({ "triggerKind": 3, "isRetrigger": open }),
        }
    }
}

/// Asks the server for the signature of the call at `position` of the document `uri`; `open`
/// when a box is on show for the call.
pub fn request(
    connection: &Connection,
    uri: &str,
    position: LspPosition,
    cause: Cause,
    open: bool,
) -> Result<PendingSignature, LspError> {
    let params = json!({
        "textDocument": { "uri": uri },
        "position": { "line": position.line, "character": position.character },
        "context": cause.context(open),
    });
    connection.request(METHOD, params).map(PendingSignature)
}

/// Reads the answer to `textDocument/signatureHelp`: `null`, or no signatures, is `None`.
pub fn parse_signature_help(result: &Value) -> Result<Option<Signature>, LspError> {
    let help = match result {
        Value::Null => return Ok(None),
        Value::Object(help) => help,
        _ => return Err(unexpected("it is neither an object nor null")),
    };
    let signatures = help
        .get("signatures")
        .and_then(Value::as_array)
        .ok_or_else(|| unexpected("it has no signatures"))?;
    let index = help
        .get("activeSignature")
        .and_then(Value::as_u64)
        .and_then(|index| usize::try_from(index).ok())
        .filter(|&index| index < signatures.len())
        .unwrap_or(0);
    let Some(chosen) = signatures.get(index) else {
        return Ok(None);
    };
    let label = chosen
        .get("label")
        .and_then(Value::as_str)
        .ok_or_else(|| unexpected("a signature has no label"))?
        .to_owned();
    let parameters: Vec<Value> = chosen
        .get("parameters")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // A label given as text is looked for after the parameter before it, the first one after
    // the `(`: the same text can be part of the name or of an earlier parameter.
    let mut from = label.find('(').map_or(0, |open| open + 1);
    let ranges: Vec<Range<usize>> = parameters
        .iter()
        .map(|parameter| {
            let range = parameter_range(&label, from, parameter.get("label"))?;
            from = range.end;
            Some(range)
        })
        .collect::<Option<_>>()
        .unwrap_or_default();
    // The signature's own number wins over the answer's; no number at all is the first one.
    let active = chosen
        .get("activeParameter")
        .or_else(|| help.get("activeParameter"))
        .map(|number| number.as_u64().and_then(|n| usize::try_from(n).ok()))
        .unwrap_or(Some(0));
    let documentation = documentation_of(chosen, active.and_then(|n| parameters.get(n)));
    Ok(Some(Signature {
        label,
        parameters: ranges,
        active,
        documentation,
        count: signatures.len(),
        index,
    }))
}

fn unexpected(detail: &str) -> LspError {
    LspError::Unexpected {
        method: METHOD.to_owned(),
        detail: detail.to_owned(),
    }
}

/// Where a parameter is in the label: its label is the text itself (looked for from the byte
/// `from`, then anywhere) or `[start, end]` in UTF-16 units of the label.
fn parameter_range(label: &str, from: usize, parameter: Option<&Value>) -> Option<Range<usize>> {
    match parameter? {
        Value::String(text) => {
            let after = label.get(from..).and_then(|rest| rest.find(text.as_str()));
            let start = match after {
                Some(found) => from + found,
                None => label.find(text.as_str())?,
            };
            Some(start..start + text.len())
        }
        Value::Array(bounds) => {
            let start = utf16_to_byte(label, bounds.first()?.as_u64()?)?;
            let end = utf16_to_byte(label, bounds.get(1)?.as_u64()?)?;
            (start <= end).then_some(start..end)
        }
        _ => None,
    }
}

/// The byte of `text` at `units` UTF-16 code units from its start; `None` when that is past
/// the end or in the middle of a character.
fn utf16_to_byte(text: &str, units: u64) -> Option<usize> {
    let mut counted = 0u64;
    for (byte, character) in text.char_indices() {
        if counted == units {
            return Some(byte);
        }
        counted += character.len_utf16() as u64;
        if counted > units {
            return None;
        }
    }
    (counted == units).then_some(text.len())
}

/// The documentation of the signature, then that of the parameter being typed.
fn documentation_of(signature: &Value, parameter: Option<&Value>) -> String {
    let parts = [
        signature.get("documentation"),
        parameter.and_then(|parameter| parameter.get("documentation")),
    ];
    let texts: Vec<String> = parts
        .into_iter()
        .flatten()
        .filter_map(|documentation| match documentation {
            Value::String(text) => Some(plain_text(text)),
            Value::Object(markup) => markup.get("value")?.as_str().map(plain_text),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect();
    texts.join("\n\n")
}
