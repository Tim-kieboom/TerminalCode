//! Making, and renaming, files and folders from the explorer.

use crossterm::event::KeyEvent;
use std::path::{Path, PathBuf};

use crate::app::App;
use crate::app::open::expand_path;
use crate::app::state::Focus;
use crate::buffer::Position;
use crate::components::explorer::{ExplorerCommand, NodeKind};
use crate::components::popups::name_prompt::{self, NamePrompt, Purpose};
use crate::files::entries::{self, EntryError, EntryKind};
use crate::ids::DocumentId;

impl App {
    /// Asks for the name of a new entry in the folder the explorer has
    /// selected (or holds the selected file), or in the project root.
    pub(in crate::app) fn create_entry(&mut self, kind: EntryKind) {
        let explorer = self.state.explorer();
        let dir = match explorer.selected_row() {
            Some(row) if row.kind == NodeKind::Dir => Some(row.path.clone()),
            Some(row) => row.path.parent().map(PathBuf::from),
            None => None,
        };
        let Some(dir) = dir.or_else(|| explorer.root_path().map(PathBuf::from)) else {
            self.state.notify("there is no project to add files to");
            return;
        };
        self.state.open_name_prompt(NamePrompt::new(kind, dir));
    }

    /// Asks for a new name for the explorer's selected file or folder.
    pub(in crate::app) fn rename_selected(&mut self) {
        let Some(path) = self
            .state
            .explorer()
            .selected_row()
            .map(|row| row.path.clone())
        else {
            return;
        };
        if self.state.explorer().root_path() == Some(path.as_path()) {
            self.state
                .notify("the project folder cannot be renamed here");
            return;
        }
        self.state.open_name_prompt(NamePrompt::rename(path));
    }

    /// Asks where to move the explorer's selected file or folder to.
    pub(in crate::app) fn move_selected(&mut self) {
        let Some(path) = self
            .state
            .explorer()
            .selected_row()
            .map(|row| row.path.clone())
        else {
            return;
        };
        let root = self.state.explorer().root_path().map(PathBuf::from);
        match root {
            Some(root) if root != path => {
                self.open_path_prompt(NamePrompt::move_from(path, root));
            }
            _ => self.state.notify("the project folder cannot be moved here"),
        }
    }

    pub(in crate::app) fn handle_name_key(&mut self, key: KeyEvent) {
        let Some(command) = name_prompt::Command::from_key(key) else {
            return;
        };
        let Some(mut prompt) = self.state.take_name_prompt() else {
            return;
        };
        self.needs_redraw = true;
        if prompt.browsing() {
            return self.handle_browse_command(prompt, command);
        }
        // What changes the name changes the folder the list is of, or what it is matched against.
        let edits = matches!(
            command,
            name_prompt::Command::Insert(_)
                | name_prompt::Command::Backspace
                | name_prompt::Command::Delete
                | name_prompt::Command::ClearName
                | name_prompt::Command::Complete
        );
        match command {
            name_prompt::Command::Insert(c) => prompt.insert(c),
            name_prompt::Command::Backspace => prompt.backspace(),
            name_prompt::Command::Delete => prompt.delete(),
            name_prompt::Command::Complete => prompt.complete(),
            name_prompt::Command::Up => prompt.select_previous(),
            name_prompt::Command::Down => prompt.select_next(),
            name_prompt::Command::PageUp => prompt.select_page(false),
            name_prompt::Command::PageDown => prompt.select_page(true),
            name_prompt::Command::Browse => self.start_browsing(&mut prompt),
            name_prompt::Command::SystemDialog => self.open_system_dialog(&mut prompt),
            name_prompt::Command::Left => prompt.move_left(),
            name_prompt::Command::Right => prompt.move_right(),
            name_prompt::Command::Home => prompt.move_home(),
            name_prompt::Command::End => prompt.move_end(),
            name_prompt::Command::WordLeft => prompt.move_word_left(),
            name_prompt::Command::WordRight => prompt.move_word_right(),
            name_prompt::Command::ClearName => prompt.clear(),
            name_prompt::Command::Cancel => return,
            name_prompt::Command::Submit => return self.finish_name(prompt, false),
            name_prompt::Command::SubmitTyped => return self.finish_name(prompt, true),
        }
        if edits {
            self.sync_path_prompt(&mut prompt);
        }
        self.state.open_name_prompt(prompt);
    }

    /// `ctrl+b`: the tree of the folder that is typed (or of the one the prompt is in) in the
    /// place of the list. Prompts with no browser do nothing.
    fn start_browsing(&mut self, prompt: &mut NamePrompt) {
        if !prompt.can_browse() {
            return;
        }
        let typed = expand_path(prompt.typed_folder(), prompt.dir());
        let root = match typed.is_dir() {
            true => typed,
            false => prompt.dir().to_path_buf(),
        };
        if let Err(error) = prompt.start_browsing(&root) {
            self.state.notify_error(error.to_string());
        }
    }

    /// A key while the tree is shown: the arrows walk it, `enter` chooses, `ctrl+b` goes back to
    /// the list (the name is where the tree ended), `.` shows or hides the dot folders.
    fn handle_browse_command(&mut self, mut prompt: NamePrompt, command: name_prompt::Command) {
        use name_prompt::Command;
        let walk = match command {
            Command::Up => Some(ExplorerCommand::Up),
            Command::Down => Some(ExplorerCommand::Down),
            Command::PageUp => Some(ExplorerCommand::PageUp),
            Command::PageDown => Some(ExplorerCommand::PageDown),
            Command::Home => Some(ExplorerCommand::First),
            Command::End => Some(ExplorerCommand::Last),
            Command::Left => Some(ExplorerCommand::Collapse),
            Command::Right => Some(ExplorerCommand::Expand),
            Command::Insert('.') => Some(ExplorerCommand::ToggleHidden),
            _ => None,
        };
        let result = match (command, walk) {
            (Command::Cancel, _) => return,
            (Command::Browse, _) => {
                prompt.stop_browsing();
                self.sync_path_prompt(&mut prompt);
                Ok(false)
            }
            (Command::SystemDialog, _) => {
                self.open_system_dialog(&mut prompt);
                Ok(false)
            }
            (Command::SubmitTyped, _) => return self.finish_name(prompt, true),
            (Command::Submit, _) => prompt.browse_enter(),
            (_, Some(walk)) => prompt.browse_do(walk).map(|()| false),
            _ => Ok(false),
        };
        match result {
            Ok(true) => self.finish_name(prompt, true),
            Ok(false) => self.state.open_name_prompt(prompt),
            Err(error) => {
                self.state.notify_error(error.to_string());
                self.state.open_name_prompt(prompt);
            }
        }
    }

    /// `enter`: with a list under the name the highlighted entry is taken first (a folder is
    /// gone into, and the prompt stays); `typed` leaves the list out. Then the name is used,
    /// and the prompt stays when that did not work.
    pub(in crate::app) fn finish_name(&mut self, mut prompt: NamePrompt, typed: bool) {
        if !typed && prompt.has_list() && !prompt.enter() {
            self.sync_path_prompt(&mut prompt);
            self.state.open_name_prompt(prompt);
            return;
        }
        if let Err(error) = self.submit_name(&prompt) {
            self.state.notify_error(error.to_string());
            self.state.open_name_prompt(prompt);
        }
    }

    fn submit_name(&mut self, prompt: &NamePrompt) -> Result<(), EntryError> {
        match prompt.purpose() {
            Purpose::Create(kind) => {
                let path = entries::create(prompt.dir(), prompt.name(), *kind)?;
                self.created(path, *kind);
            }
            Purpose::Rename(from) => {
                // Taken before the move, while the files are still where they were.
                let open = self.state.workspace().documents_with_suffix(from);
                let to = entries::rename(from, prompt.name())?;
                self.renamed(from, &to, open);
            }
            Purpose::Move(from) => {
                let open = self.state.workspace().documents_with_suffix(from);
                let to = entries::move_to(from, prompt.dir(), prompt.name())?;
                self.renamed(from, &to, open);
            }
            Purpose::GoToLine { .. } => {
                let place = name_prompt::parse_place(prompt.name())
                    .ok_or_else(|| EntryError::NotAPlace(prompt.name().trim().to_owned()))?;
                self.go_to_place(place);
            }
            Purpose::OpenCommit => self.open_commit(prompt.name().trim(), true),
            Purpose::RenameSymbol { .. } => self.submit_rename(prompt.name())?,
            Purpose::NewTheme { template } => self.make_theme(template, prompt.name())?,
            Purpose::OpenFile => self.open_typed_file(prompt.dir(), prompt.name())?,
            Purpose::OpenFolder => self.restart_in_typed_folder(prompt.dir(), prompt.name())?,
        }
        Ok(())
    }

    /// A row dropped on a folder: moves it there, as `m` would, and says so.
    pub(in crate::app) fn move_by_drag(&mut self, from: &Path, into: &Path) {
        let open = self.state.workspace().documents_with_suffix(from);
        match entries::move_into(from, into) {
            Ok(to) => {
                self.renamed(from, &to, open);
                let name = from.file_name().unwrap_or_default().to_string_lossy();
                let folder = into.file_name().unwrap_or_default().to_string_lossy();
                self.state.notify(format!("moved {name} into {folder}"));
            }
            Err(error) => self.state.notify_error(error.to_string()),
        }
    }

    /// Shows what was just made; a new file is opened for editing.
    fn created(&mut self, path: PathBuf, kind: EntryKind) {
        if let Err(error) = self.state.explorer_mut().reveal(&path) {
            self.state.notify_error(error.to_string());
        }
        if kind == EntryKind::File {
            self.state.set_focus(Focus::Editor);
            if let Err(error) = self.state.workspace_mut().open_path(&path) {
                self.state.notify_error(error.to_string());
            }
        }
    }

    /// Brings the open tabs and the tree in step with a file or folder that
    /// now has another path. `open` holds the documents that were inside it and
    /// where in it they were.
    ///
    /// The tabs follow before any event about the old path is handled, so such
    /// a late event names no open file and is harmless.
    pub(in crate::app) fn renamed(
        &mut self,
        from: &Path,
        to: &Path,
        open: Vec<(DocumentId, PathBuf)>,
    ) {
        let moves = open
            .into_iter()
            .map(|(id, suffix)| match suffix.as_os_str().is_empty() {
                // Joining nothing would leave a slash after the name.
                true => (id, to.to_path_buf()),
                false => (id, to.join(suffix)),
            })
            .collect();
        self.state.workspace_mut().set_document_paths(moves);

        let was_open = self
            .state
            .explorer()
            .rows()
            .iter()
            .any(|row| row.path == from && row.expanded);
        let explorer = self.state.explorer_mut();
        let result = explorer
            .refresh_paths(&[from.to_path_buf()])
            .and_then(|()| explorer.reveal(to))
            .and_then(|()| match was_open {
                true => explorer.apply(ExplorerCommand::Expand).map(drop),
                false => Ok(()),
            });
        if let Err(error) = result {
            self.state.notify_error(error.to_string());
        }
    }
}

impl App {
    /// Asks for a line to go to in the open file.
    pub(in crate::app) fn open_go_to_line(&mut self) {
        let lines = self.state.editor().buffer().len_lines();
        self.state.set_focus(Focus::Editor);
        self.state.open_name_prompt(NamePrompt::go_to_line(lines));
    }

    /// Puts the cursor on `line` (and `column`), counted from 1 and held to
    /// what the file has.
    fn go_to_place(&mut self, (line, column): (usize, Option<usize>)) {
        self.mark_jump();
        self.state.set_focus(Focus::Editor);
        self.state.edit(|editor| {
            let at = Position::new(line - 1, column.map_or(0, |column| column - 1));
            let at = editor.buffer().clamp_position(at);
            editor.go_to(at);
        });
    }
}
