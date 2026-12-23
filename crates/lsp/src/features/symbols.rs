//! Asking a server for the symbols of a document (`textDocument/documentSymbol`) or of the
//! project (`workspace/symbol`), and reading the answers. A server answers a document with
//! a tree (`DocumentSymbol`) or a flat list (`SymbolInformation`); the tree is flattened here,
//! each symbol with how deep it sits. A project answer is a flat list.

use serde_json::{Value, json};

use super::definition::position;
use crate::position::LspPosition;
use crate::{Connection, LspError, PendingReply};

const DOCUMENT: &str = "textDocument/documentSymbol";
const WORKSPACE: &str = "workspace/symbol";

/// A named thing in a document: a function, a type, a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    /// The protocol's `SymbolKind` number (1 is a file, 12 a function), see [`kind_label`].
    pub kind: u32,
    /// What it sits in (the impl, the module), as the server names it; the tree of a document
    /// gives it through `depth` instead.
    pub container: Option<String>,
    /// How many symbols of the same answer contain this one (0 at the top).
    pub depth: usize,
    pub uri: String,
    /// The range of the name: where to go.
    pub start: LspPosition,
    pub end: LspPosition,
    /// The range of the whole thing (a function with its body), to tell which symbol the
    /// cursor is in. The range of the name when the server gave no other.
    pub span_start: LspPosition,
    pub span_end: LspPosition,
}

impl Symbol {
    /// Whether the whole thing includes `at`.
    pub fn spans(&self, at: LspPosition) -> bool {
        let key = |p: LspPosition| (p.line, p.character);
        key(self.span_start) <= key(at) && key(at) <= key(self.span_end)
    }
}

/// A short word for a `SymbolKind`, to show beside the name.
pub fn kind_label(kind: u32) -> &'static str {
    match kind {
        1 => "file",
        2 => "module",
        3 => "namespace",
        4 => "package",
        5 => "class",
        6 => "method",
        7 => "property",
        8 => "field",
        9 => "constructor",
        10 => "enum",
        11 => "interface",
        12 => "function",
        13 => "variable",
        14 => "constant",
        15 => "string",
        16 => "number",
        17 => "boolean",
        18 => "array",
        19 => "object",
        20 => "key",
        21 => "null",
        22 => "variant",
        23 => "struct",
        24 => "event",
        25 => "operator",
        26 => "type parameter",
        _ => "symbol",
    }
}

fn offered_by(capabilities: &Value, provider: &str) -> bool {
    match capabilities.get(provider) {
        Some(Value::Bool(offered)) => *offered,
        Some(Value::Object(_)) => true,
        _ => false,
    }
}

/// Whether the capabilities of a server say it answers `textDocument/documentSymbol`.
pub fn document_offered(capabilities: &Value) -> bool {
    offered_by(capabilities, "documentSymbolProvider")
}

/// Whether the capabilities of a server say it answers `workspace/symbol`.
pub fn workspace_offered(capabilities: &Value) -> bool {
    offered_by(capabilities, "workspaceSymbolProvider")
}

/// A symbols request that was sent and has not been answered yet.
pub struct PendingSymbols {
    reply: PendingReply,
    /// The document asked about, which the tree of its answer does not name itself.
    document: Option<String>,
}

impl PendingSymbols {
    /// The symbols if the answer has come, without waiting: `None` while it has not.
    pub fn try_take(&mut self) -> Option<Result<Vec<Symbol>, LspError>> {
        let answer = self.reply.try_take()?;
        Some(answer.and_then(|value| match &self.document {
            Some(uri) => parse_document_symbols(&value, uri),
            None => parse_workspace_symbols(&value),
        }))
    }
}

/// Asks the server for the symbols of the document `uri`.
pub fn request_document(connection: &Connection, uri: &str) -> Result<PendingSymbols, LspError> {
    let params = json!({ "textDocument": { "uri": uri } });
    Ok(PendingSymbols {
        reply: connection.request(DOCUMENT, params)?,
        document: Some(uri.to_owned()),
    })
}

/// Asks the server for the symbols of the project that match `query` (as it likes to match).
pub fn request_workspace(connection: &Connection, query: &str) -> Result<PendingSymbols, LspError> {
    let params = json!({ "query": query });
    Ok(PendingSymbols {
        reply: connection.request(WORKSPACE, params)?,
        document: None,
    })
}

/// Reads the answer to `textDocument/documentSymbol` for the document `uri`: nothing (`null`),
/// a tree of `DocumentSymbol` (flattened, a symbol before what it contains) or a list of
/// `SymbolInformation`. An item that is not usable is left out.
pub fn parse_document_symbols(result: &Value, uri: &str) -> Result<Vec<Symbol>, LspError> {
    let Some(items) = list_of(DOCUMENT, result)? else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for item in items {
        match item.get("location") {
            Some(_) => found.extend(information(item)),
            None => tree(item, uri, 0, &mut found),
        }
    }
    Ok(found)
}

/// Reads the answer to `workspace/symbol`: nothing (`null`) or a list of `SymbolInformation`
/// or `WorkspaceSymbol` (whose location may lack a range, which is then the start of the file).
pub fn parse_workspace_symbols(result: &Value) -> Result<Vec<Symbol>, LspError> {
    let Some(items) = list_of(WORKSPACE, result)? else {
        return Ok(Vec::new());
    };
    Ok(items.iter().filter_map(information).collect())
}

fn list_of<'a>(method: &str, result: &'a Value) -> Result<Option<&'a Vec<Value>>, LspError> {
    match result {
        Value::Null => Ok(None),
        Value::Array(items) => Ok(Some(items)),
        _ => Err(LspError::Unexpected {
            method: method.to_owned(),
            detail: "it is neither a list of symbols nor null".to_owned(),
        }),
    }
}

/// A `DocumentSymbol` and what is in it.
fn tree(item: &Value, uri: &str, depth: usize, into: &mut Vec<Symbol>) {
    let (Some(name), Some(kind), Some(span)) = (
        item.get("name").and_then(Value::as_str),
        item.get("kind").and_then(Value::as_u64),
        item.get("range").and_then(range),
    ) else {
        return;
    };
    let name_range = item.get("selectionRange").and_then(range).unwrap_or(span);
    into.push(Symbol {
        name: name.to_owned(),
        kind: u32::try_from(kind).unwrap_or(0),
        container: None,
        depth,
        uri: uri.to_owned(),
        start: name_range.0,
        end: name_range.1,
        span_start: span.0,
        span_end: span.1,
    });
    let children = item.get("children").and_then(Value::as_array);
    for child in children.into_iter().flatten() {
        tree(child, uri, depth + 1, into);
    }
}

/// A `SymbolInformation` or a `WorkspaceSymbol`.
fn information(item: &Value) -> Option<Symbol> {
    let name = item.get("name")?.as_str()?;
    let kind = u32::try_from(item.get("kind")?.as_u64()?).ok()?;
    let location = item.get("location")?;
    let uri = location.get("uri")?.as_str()?;
    let (start, end) = location.get("range").and_then(range).unwrap_or_default();
    Some(Symbol {
        name: name.to_owned(),
        kind,
        container: item
            .get("containerName")
            .and_then(Value::as_str)
            .filter(|container| !container.is_empty())
            .map(str::to_owned),
        depth: 0,
        uri: uri.to_owned(),
        start,
        end,
        span_start: start,
        span_end: end,
    })
}

fn range(value: &Value) -> Option<(LspPosition, LspPosition)> {
    Some((position(value.get("start")?)?, position(value.get("end")?)?))
}
