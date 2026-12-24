//! A client for language servers (LSP): the framing of messages on a byte
//! stream, JSON-RPC requests and answers, and the handshake that starts a
//! session. Nothing here knows about one language or one server; see
//! "LSP client" in `docs/design.md`.
//!
//! Positions in this protocol are UTF-16 code units; the client offers nothing
//! else (see [`handshake::client_capabilities`]).

pub use code_action::{
    CodeAction, Command, ContextDiagnostic, PendingActionResolve, PendingActions, PendingCommand,
    parse_code_action, parse_code_actions,
};
pub use completion::{
    CompletionItem, CompletionList, Kind, PendingCompletion, PendingResolve, Provider, TextEdit,
    Trigger, parse_completion,
};
pub use completion_state::{Accepted, ByteEdit, Completion, Refresh, byte_edits};
pub use config::{ConfigError, LanguageServers, ServerConfig, ServerKey, root_for};
pub use connection::{Connection, Incoming, PendingReply};
pub use definition::{Location, PendingDefinition, parse_definition};
pub use diagnostics::{
    ClosedDiagnostics, Diagnostic, Diagnostics, Published, RawDiagnostic, Severity, parse_published,
};
pub use diff::{ByteChange, change_between};
pub use error::LspError;
pub use formatting::{PendingFormat, parse_formatting};
pub use handshake::{Server, initialize, shutdown};
pub use highlight::{PendingHighlights, parse_highlights};
pub use hover::{PendingHover, parse_hover};
pub use language::language_id_of;
pub use launch::{LaunchSpec, Launcher, ProcessLauncher, Session, StartError};
pub use manager::{ApplyEditRequest, Manager, ServerNotification};
pub use message::{Id, Message, RpcError};
pub use position::{LspPosition, from_lsp, to_lsp};
pub use references::{PendingReferences, parse_references};
pub use rename::{
    FileEdits, FileRename, PendingPrepare, PendingRename, Prepared, RenameEdit, WorkspaceEdit,
    parse_prepare, parse_workspace_edit,
};
pub use server_log::LogSink;
pub use signature::{
    Cause as SignatureCause, PendingSignature, Provider as SignatureProvider, Signature,
    parse_signature_help,
};
pub use supervisor::{Effect, Notice, Supervisor};
pub use symbols::{
    PendingSymbols, Symbol, kind_label, parse_document_symbols, parse_workspace_symbols,
};
pub use sync::{DocSnapshot, DocumentSync, Outgoing, language_id};

mod features;
mod protocol;
mod session;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests;

// The files of each group are named from here, so `crate::hover` and the like
// keep working from inside the client.
use features::{
    code_action, completion, completion_state, definition, diagnostics, docs, formatting,
    highlight, hover, references, rename, signature, snippet, symbols,
};
pub use protocol::uri;
use protocol::{connection, error, framing, handshake, message, position, replies};
use session::{
    cargo, config, diff, language, launch, manager, progress, server_log, supervisor, sync,
};
