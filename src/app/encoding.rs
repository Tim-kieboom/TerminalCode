//! Encodings and line endings: "File: Reopen with Encoding...", "File: Save with Encoding...",
//! "Edit: Convert Line Endings", and the question asked when a file is not UTF-8. A file keeps
//! the encoding it was read in and is never converted without being asked.

use std::path::{Path, PathBuf};

use crossterm::event::{KeyEvent, MouseButton, MouseEvent, MouseEventKind};

use super::App;
use crate::buffer::{Encoding, FileError, LineEnding};
use crate::components::popups::action_list::{ActionList, Command, Entry};
use crate::components::workspace::SaveOutcome;

/// What the encoding chosen from the list is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Purpose {
    /// Read the file of the tab again as it.
    Reopen,
    /// Save the file of the tab as it.
    SaveAs,
    /// The file at the path is not UTF-8: open it as it.
    OpenAs(PathBuf),
}

/// A row of the open list and what choosing it does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Choice {
    Encoding(Encoding),
    /// Only for a file that is not UTF-8: open it as Windows-1252, locked.
    ReadOnlyFallback(PathBuf),
    /// Show the list of all encodings.
    List(Purpose),
    Cancel,
}

/// What the open list is for, and what its rows do.
#[derive(Debug)]
pub(super) struct Pick {
    purpose: Option<Purpose>,
    choices: Vec<Choice>,
}

/// The encoding a file that is not UTF-8 is opened read-only as, because it is the one most of
/// those files are in.
const FALLBACK: Encoding = Encoding::WINDOWS_1252;

impl App {
    /// A file could not be opened. One that is not UTF-8 asks what to do; anything else says why.
    pub(super) fn open_failed(&mut self, path: &Path, error: &FileError) {
        if !matches!(error, FileError::NotUtf8 { .. }) {
            self.state.notify_error(error.to_string());
            return;
        }
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let fallback = Choice::ReadOnlyFallback(path.to_path_buf());
        let rows = [
            (fallback, format!("Open as {}, read-only", FALLBACK.label())),
            (
                Choice::List(Purpose::OpenAs(path.to_path_buf())),
                "Open with an encoding...".to_owned(),
            ),
            (Choice::Cancel, "Cancel".to_owned()),
        ];
        let title = format!("{name} is not UTF-8");
        self.show_choices(&title, rows.into_iter().collect(), None, 0);
    }

    /// "File: Reopen with Encoding..." and "File: Save with Encoding...": the list of encodings,
    /// the one the file has now selected.
    pub(super) fn ask_encoding(&mut self, purpose: Purpose) {
        let Some(current) = self.state.workspace().active_encoding() else {
            return;
        };
        self.show_encodings(purpose, Some(current));
    }

    fn show_encodings(&mut self, purpose: Purpose, current: Option<Encoding>) {
        let title = match purpose {
            Purpose::Reopen => "Reopen with encoding",
            Purpose::SaveAs => "Save with encoding",
            Purpose::OpenAs(_) => "Open with encoding",
        };
        let all = Encoding::all();
        let selected = current
            .and_then(|current| all.iter().position(|each| *each == current))
            .unwrap_or(0);
        let rows = all
            .into_iter()
            .map(|encoding| {
                let mark = match Some(encoding) == current {
                    true => "● ",
                    false => "  ",
                };
                (
                    Choice::Encoding(encoding),
                    format!("{mark}{}", encoding.label()),
                )
            })
            .collect();
        self.show_choices(title, rows, Some(purpose), selected);
    }

    fn show_choices(
        &mut self,
        title: &str,
        rows: Vec<(Choice, String)>,
        purpose: Option<Purpose>,
        selected: usize,
    ) {
        let (choices, titles): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let entries = titles
            .into_iter()
            .map(|title| Entry {
                title,
                kind: String::new(),
                disabled: None,
            })
            .collect();
        self.encoding_pick = Some(Pick { purpose, choices });
        self.state
            .open_encoding_picker(ActionList::titled(entries, title, selected));
        self.needs_redraw = true;
    }

    /// A key while the list is open.
    pub(super) fn handle_encoding_key(&mut self, key: KeyEvent) {
        let Some(command) = Command::from_key(key) else {
            return;
        };
        let Some(list) = self.state.encoding_picker_mut() else {
            return;
        };
        match command {
            Command::Previous => list.step(-1),
            Command::Next => list.step(1),
            Command::PageUp => list.page(-1),
            Command::PageDown => list.page(1),
            Command::Go => self.pick_encoding(),
            Command::Pick(number) => {
                if list.select_number(number) {
                    self.pick_encoding();
                }
            }
            Command::Cancel => self.close_encoding_list(),
        }
        self.needs_redraw = true;
    }

    /// The mouse while the list is open: a click on a row picks it, one outside closes it.
    /// Whether the list was open.
    pub(super) fn handle_encoding_mouse(&mut self, event: MouseEvent) -> bool {
        let Some(list) = self.state.encoding_picker_mut() else {
            return false;
        };
        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if list.select_at(event.column, event.row) {
                    self.pick_encoding();
                } else if !list.contains(event.column, event.row) {
                    self.close_encoding_list();
                }
            }
            MouseEventKind::ScrollDown => list.step(1),
            MouseEventKind::ScrollUp => list.step(-1),
            MouseEventKind::Moved if list.select_at(event.column, event.row) => {
                self.needs_redraw = true;
            }
            _ => {}
        }
        true
    }

    fn close_encoding_list(&mut self) {
        self.state.take_encoding_picker();
        self.encoding_pick = None;
    }

    /// The selected row is chosen.
    fn pick_encoding(&mut self) {
        let Some(at) = self.state.encoding_picker_mut().map(|list| list.selected()) else {
            return;
        };
        let Some(pick) = self.encoding_pick.take() else {
            return;
        };
        self.state.take_encoding_picker();
        let Some(choice) = pick.choices.get(at).cloned() else {
            return;
        };
        match (choice, pick.purpose) {
            (Choice::Cancel, _) => {}
            (Choice::List(purpose), _) => self.show_encodings(purpose, None),
            (Choice::ReadOnlyFallback(path), _) => self.open_as(&path, FALLBACK, true),
            (Choice::Encoding(encoding), Some(Purpose::Reopen)) => self.reopen_as(encoding),
            (Choice::Encoding(encoding), Some(Purpose::SaveAs)) => self.save_as_encoding(encoding),
            (Choice::Encoding(encoding), Some(Purpose::OpenAs(path))) => {
                self.open_as(&path, encoding, false);
            }
            (Choice::Encoding(_), None) => {}
        }
    }

    fn open_as(&mut self, path: &Path, encoding: Encoding, read_only: bool) {
        match self
            .state
            .workspace_mut()
            .open_path_as(path, encoding, read_only)
        {
            Ok(()) => {
                let note = match read_only {
                    true => format!("opened as {}, read-only", encoding.label()),
                    false => format!("opened as {}", encoding.label()),
                };
                self.state.notify(note);
            }
            Err(error) => self.state.notify_error(error.to_string()),
        }
    }

    fn reopen_as(&mut self, encoding: Encoding) {
        match self.state.workspace_mut().reopen_active_as(encoding) {
            Ok(()) => self
                .state
                .notify(format!("read again as {}", encoding.label())),
            Err(error) => self.state.notify_error(error.to_string()),
        }
    }

    fn save_as_encoding(&mut self, encoding: Encoding) {
        match self.state.workspace_mut().save_active_as(encoding) {
            Ok(SaveOutcome::Saved) => self.state.notify(format!("saved as {}", encoding.label())),
            Ok(SaveOutcome::NeedsConfirmation(name)) => self.state.notify(format!(
                "{name} changed on disk since it was read: save with this encoding again to overwrite it"
            )),
            Ok(SaveOutcome::FileDeleted(name)) => self.state.notify(format!(
                "{name} was deleted: save with this encoding again to write it anew"
            )),
            Err(error) => self.state.notify_error(error.to_string()),
        }
    }

    /// "Edit: Convert Line Endings to LF / CRLF".
    pub(super) fn convert_line_endings(&mut self, target: LineEnding) {
        match self.state.workspace_mut().convert_line_endings(target) {
            Some(0) => self
                .state
                .notify(format!("every line already ends with {}", target.label())),
            Some(changed) => self
                .state
                .notify(format!("{changed} line breaks are now {}", target.label())),
            None => {}
        }
    }
}
