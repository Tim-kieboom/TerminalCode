//! What a language server says about the call the cursor is in: its signature with the
//! parameter being typed marked, in a box ([`SignatureBox`]) above the cursor. It is asked for
//! when a trigger character of the server is typed inside a call (`(` and `,`) and with
//! `ctrl+shift+space`; while the box is open it is asked again each time the text or the cursor
//! moves, so the mark follows the parameter. It goes away with `esc`, and when the cursor leaves
//! the call (a `)` closes it, a click outside it, an edit that takes the `(` away).

use std::time::{Duration, Instant};

use ropey::Rope;

use super::App;
use super::state::{Focus, Popup};
use crate::components::signature_box::SignatureBox;
use crate::ids::DocumentId;
use crate::lsp::{PendingSignature, ServerKey, SignatureCause, to_lsp};

/// How long an answer is waited for before it is given up on.
const PATIENCE: Duration = Duration::from_secs(10);
/// How far back from the cursor the `(` of the call is looked for.
const MOST_CHARS_BACK: usize = 20_000;

/// What the box of the signature waits for.
#[derive(Default)]
pub(super) struct Signaturing {
    /// Text was typed since the last frame.
    typed: bool,
    pending: Option<Pending>,
    /// What the server was last asked about, so that it is asked again only when it changed.
    asked: Option<Asked>,
}

impl std::fmt::Debug for Signaturing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signaturing")
            .field("pending", &self.pending.is_some())
            .finish()
    }
}

#[derive(PartialEq, Eq)]
struct Asked {
    document: DocumentId,
    version: u64,
    cursor: usize,
}

struct Pending {
    request: PendingSignature,
    document: DocumentId,
    /// Asked for with the key: the user is told when there is nothing to show.
    invoked: bool,
    sent: Instant,
}

impl App {
    /// A key typed text: the next frame looks at whether it was a trigger character.
    pub(super) fn signature_typed(&mut self) {
        self.lsp.signaturing.typed = true;
    }

    /// What the loop does before each frame: takes the box away when the cursor is out of the
    /// call, asks again when the text or the cursor moved, and asks when a trigger character
    /// was typed in a call.
    pub(crate) fn signature_step(&mut self) {
        let typed = std::mem::take(&mut self.lsp.signaturing.typed);
        let too_old = self
            .lsp
            .signaturing
            .pending
            .as_ref()
            .is_some_and(|pending| pending.sent.elapsed() > PATIENCE);
        if too_old {
            self.lsp.signaturing.pending = None;
        }
        let open = self.state.signature_box().map(SignatureBox::document);
        let Some(document) = self.signature_document() else {
            self.close_signature();
            return;
        };
        let (text, cursor) = self.cursor_in_text();
        let Some(cursor) = cursor else {
            self.close_signature();
            return;
        };
        let in_call = enclosing_call(&text, cursor).is_some();
        if !in_call || open.is_some_and(|shown| shown != document) {
            self.close_signature();
            return;
        }
        let cause = match open {
            Some(_) => {
                let version = self.state.workspace().document_version(document);
                let seen = version.map(|version| Asked {
                    document,
                    version,
                    cursor,
                });
                let changed = seen.is_some() && seen != self.lsp.signaturing.asked;
                // A trigger does not wait for the answer in flight: that one may be about
                // another call.
                let waiting = self.lsp.signaturing.pending.is_some();
                changed
                    .then(|| self.cause_of(&text, cursor, typed))
                    .filter(|cause| !waiting || matches!(cause, SignatureCause::Typed(_)))
            }
            None => {
                let character = typed.then(|| char_before(&text, cursor)).flatten();
                let wanted = character.filter(|&c| self.signature_triggers_on(document, c));
                wanted.map(SignatureCause::Typed)
            }
        };
        if let Some(cause) = cause {
            self.ask_signature(document, &text, cursor, cause, false);
        }
    }

    /// Why the box is asked again: a trigger character that was just typed, or only that
    /// something moved.
    fn cause_of(&self, text: &Rope, cursor: usize, typed: bool) -> SignatureCause {
        let Some(document) = self.state.workspace().active_document_id() else {
            return SignatureCause::Moved;
        };
        typed
            .then(|| char_before(text, cursor))
            .flatten()
            .filter(|&c| self.signature_triggers_on(document, c))
            .map_or(SignatureCause::Moved, SignatureCause::Typed)
    }

    /// `ctrl+shift+space`: the signature of the call the cursor is in.
    pub(super) fn show_signature_help(&mut self) {
        let Some(document) = self.signature_document() else {
            return;
        };
        let (text, cursor) = self.cursor_in_text();
        let Some(cursor) = cursor else {
            return;
        };
        if self.signature_target(document).is_none() {
            self.state
                .notify("there is no language server with signature help for this file");
            return;
        }
        if enclosing_call(&text, cursor).is_none() {
            self.state.notify("the cursor is not inside a call");
            return;
        }
        // The server has to know the text as it is before it is asked about it.
        self.lsp_sync();
        self.ask_signature(document, &text, cursor, SignatureCause::Invoked, true);
    }

    /// The document being typed in, when the editor has the keyboard.
    fn signature_document(&self) -> Option<DocumentId> {
        let free = self.state.focus() == Focus::Editor
            && matches!(self.state.popup(), Popup::None)
            && self.state.workspace().has_tabs();
        free.then(|| self.state.workspace().active_document_id())
            .flatten()
    }

    /// The text of the document in front and the byte the cursor is at.
    fn cursor_in_text(&self) -> (Rope, Option<usize>) {
        let editor = self.state.editor();
        let head = editor.selections().primary().head();
        let cursor = editor.buffer().position_to_byte(head).ok();
        (editor.buffer().snapshot(), cursor)
    }

    /// The server that serves `document` and how it names it, when it runs and offers
    /// signature help.
    fn signature_target(&self, document: DocumentId) -> Option<(ServerKey, String)> {
        let (_, target) = self.lsp.targets.get(&document)?;
        let target = target.as_ref()?;
        let provider = self.lsp.manager.as_ref()?.signature_provider(&target.key)?;
        let _ = provider;
        Some((target.key.clone(), target.uri.clone()))
    }

    /// Whether typing `character` asks the server of `document` for a signature.
    fn signature_triggers_on(&self, document: DocumentId, character: char) -> bool {
        let Some((_, Some(target))) = self.lsp.targets.get(&document) else {
            return false;
        };
        self.lsp
            .manager
            .as_ref()
            .and_then(|manager| manager.signature_provider(&target.key))
            .is_some_and(|provider| provider.triggers_on(character))
    }

    /// Sends the request, forgetting one that has not been answered.
    fn ask_signature(
        &mut self,
        document: DocumentId,
        text: &Rope,
        cursor: usize,
        cause: SignatureCause,
        invoked: bool,
    ) {
        let Some((key, uri)) = self.signature_target(document) else {
            return;
        };
        let Some(version) = self.state.workspace().document_version(document) else {
            return;
        };
        let open = self.state.signature_box().is_some();
        let position = to_lsp(text, cursor);
        let Some(request) =
            self.lsp.manager.as_ref().and_then(|manager| {
                manager.request_signature_help(&key, &uri, position, cause, open)
            })
        else {
            return;
        };
        self.lsp.signaturing.asked = Some(Asked {
            document,
            version,
            cursor,
        });
        self.lsp.signaturing.pending = Some(Pending {
            request,
            document,
            invoked,
            sent: Instant::now(),
        });
    }

    /// The answer to the request in flight, if it has come: shown while the cursor is in a
    /// call of the document in front, taken away when the server has nothing for it.
    pub(super) fn signature_answer(&mut self) {
        let Some(pending) = self.lsp.signaturing.pending.as_mut() else {
            return;
        };
        let Some(result) = pending.request.try_take() else {
            return;
        };
        let Some(pending) = self.lsp.signaturing.pending.take() else {
            return;
        };
        if self.state.workspace().active_document_id() != Some(pending.document) {
            return;
        }
        match result {
            Ok(Some(signature)) => {
                self.state
                    .set_signature_box(Some(SignatureBox::new(signature, pending.document)));
            }
            _ => {
                if pending.invoked {
                    self.state
                        .notify("the language server has no signature for this call");
                }
                self.close_signature();
            }
        }
        self.needs_redraw = true;
    }

    /// Takes the box and the question away. Whether a box was there.
    pub(super) fn close_signature(&mut self) -> bool {
        self.lsp.signaturing.pending = None;
        self.lsp.signaturing.asked = None;
        let had = self.state.signature_box().is_some();
        if had {
            self.state.set_signature_box(None);
            self.needs_redraw = true;
        }
        had
    }

    /// Whether no question about a signature is waiting for its answer.
    #[cfg(test)]
    pub(crate) fn lsp_pending_signature_is_none(&self) -> bool {
        self.lsp.signaturing.pending.is_none()
    }

    /// `esc` takes the box away and does nothing else; any other key goes on to its work, and
    /// the box follows the cursor. Whether the key was used up.
    pub(super) fn handle_signature_key(&mut self, key: crossterm::event::KeyEvent) -> bool {
        use crossterm::event::{KeyCode, KeyEventKind};

        let wanted = key.code == KeyCode::Esc
            && key.kind == KeyEventKind::Press
            && self.state.signature_box().is_some()
            && self.state.completion_box().is_none();
        wanted && self.close_signature()
    }
}

/// The character before `cursor`.
fn char_before(text: &Rope, cursor: usize) -> Option<char> {
    let before = text.byte_to_char(cursor).checked_sub(1)?;
    text.get_char(before)
}

/// The byte of the `(` of the call that holds `cursor`: the nearest one before it that is not
/// closed. A `{` or a `;` before it that is not closed means the cursor is in a block, not in
/// the arguments; what is inside a closed pair of braces (a closure's body, a struct literal)
/// is skipped. Strings and comments are not told apart, which can only make the box stay
/// where it was not wanted, never ask about the wrong call.
pub(crate) fn enclosing_call(text: &Rope, cursor: usize) -> Option<usize> {
    let end = text.byte_to_char(cursor.min(text.len_bytes()));
    let mut closed = 0usize;
    let mut brackets = 0usize;
    let mut braces = 0usize;
    for at in (end.saturating_sub(MOST_CHARS_BACK)..end).rev() {
        let character = text.get_char(at)?;
        if braces > 0 {
            match character {
                '}' => braces += 1,
                '{' => braces -= 1,
                _ => {}
            }
            continue;
        }
        match character {
            '}' => braces += 1,
            ')' => closed += 1,
            ']' => brackets += 1,
            '[' => brackets = brackets.saturating_sub(1),
            '(' if closed > 0 => closed -= 1,
            '(' if brackets == 0 => return Some(text.char_to_byte(at)),
            '(' => {}
            '{' | ';' if closed == 0 && brackets == 0 => return None,
            _ => {}
        }
    }
    None
}
