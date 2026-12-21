pub mod action;
pub mod mouse;
use std::path::PathBuf;

use crate::components::popups::search::Hit;
use crate::ui::PluginViewId;
use crate::ui::view::ViewNode;

/// Non-input events delivered to the app loop (PTY output, file watcher,
/// parse results, plugin messages, ...). Terminal input has its own channel
/// so that it is never queued behind these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Event {
    #[allow(unused)]
    SetPluginView { id: PluginViewId, content: ViewNode },
    /// The terminal is gone or the process was told to end: the editor keeps what is
    /// unsaved and stops (see `app/recovery.rs`).
    Hangup,
    /// Files or directories changed outside the editor.
    FilesChanged(Vec<PathBuf>),
    /// Files the file finder's walk found, as paths from the project root.
    FinderBatch { scan: u64, files: Vec<PathBuf> },
    /// The file finder's walk is over.
    FinderDone { scan: u64, unreadable: usize },
    /// Matching lines the project search found.
    SearchBatch { search: u64, hits: Vec<Hit> },
    /// The project search is over.
    SearchDone {
        search: u64,
        files: usize,
        truncated: bool,
    },
    /// The shell in the terminal pane printed something, or ended.
    TerminalChanged,
    /// The syntax worker found the colors of a document.
    Highlighted(crate::syntax::Output),
    /// The file watcher reported a problem.
    WatchFailed(String),
    /// A language server finished starting, said something, or died.
    LspChanged,
    /// Something a plugin did, or happened to it.
    Plugin(crate::plugins::Notice),
    /// A change to the repository that a plugin asked for is done, or why not.
    PluginGit {
        plugin: Box<str>,
        request: u64,
        result: Result<(), crate::git::ActionError>,
    },
    /// A refresh of what git says is over, and how long it took.
    GitStatus {
        took: std::time::Duration,
        result: Result<crate::git::Status, crate::git::GitError>,
    },
    /// The index text of a document's file, as the hash of each line, to mark the
    /// lines that differ from it.
    GitBase {
        document: crate::ids::DocumentId,
        request: u64,
        result: Result<Option<Vec<u64>>, crate::git::GitError>,
    },
    /// The text of a file in `HEAD`, asked for to show a diff of it (see `app/git_diff.rs`).
    /// `open` is whether the diff is to be shown, or its tab only gets a new base.
    GitHead {
        /// The document of the file; `None` for a file that is gone from the disk.
        document: Option<crate::ids::DocumentId>,
        relative: std::path::PathBuf,
        head: Option<String>,
        open: bool,
        /// The plugin and the request that asked for the diff, to be answered.
        reply: Option<(Box<str>, u64)>,
        result: Result<crate::git::HeadText, crate::git::GitError>,
    },
    /// Every file changed against `HEAD`, compared with it (the changes view, see
    /// `app/git_changes.rs`).
    GitChanges {
        files: Vec<crate::git::changes::ChangedFile>,
    },
    /// A page of the log a plugin asked for, or why git could not give it (see
    /// `app/git_commit.rs`).
    GitLog {
        plugin: Box<str>,
        request: u64,
        result: Result<(Vec<crate::git::commit::LogEntry>, bool), String>,
    },
    /// What a commit changed, or why it cannot be shown (the commit view, see
    /// `app/git_commit.rs`).
    GitCommit {
        result: Result<crate::git::commit::CommitDiff, String>,
        /// Whether the keyboard goes to the tab (it was asked for by the user, not by a
        /// plugin's list).
        take_keyboard: bool,
    },
    /// The index was fetched or an install moved on (see the plugin manager).
    PluginJob(crate::plugins::install::JobEvent),
    /// A save as root is over: it worked, or why not.
    RootSaved(Result<(), crate::files::rootsave::RootError>),
    /// A folder was read for the list under the Open File or Open Folder prompt (see
    /// `app/path_prompt.rs`): the read it answers, and the entries or why not.
    PathListing {
        request: u64,
        dir: std::path::PathBuf,
        result: Result<Vec<crate::components::popups::path_list::Entry>, String>,
    },
    /// The operating system's file dialog, opened from the Open File or Open Folder prompt (see
    /// `app/system_picker.rs`), was closed: the path chosen, or `None` for a cancel. `failed` when
    /// there was no path and no one had the time to cancel: the dialog never opened.
    SystemPick {
        path: Option<std::path::PathBuf>,
        failed: bool,
    },
    /// The files of the project, read for the paths of the terminal's output that end like one
    /// (see `app/file_index.rs`): from `root`, with `/` between the parts.
    FileIndex {
        root: std::path::PathBuf,
        files: Vec<String>,
    },
    /// A paste of a copied file or folder is over (see `app/file_clipboard.rs`): the copy's path,
    /// or what went wrong.
    FilePasted {
        from: std::path::PathBuf,
        result: Result<std::path::PathBuf, String>,
    },
    /// The debug adapter said something, or answered (see `app/debug.rs`).
    DebugChanged,
    /// What a debugger plugin needs on the machine was looked at: how it went, as the words to
    /// tell the user when something is missing (see `app/debug_plugin.rs`).
    DebuggerChecked {
        request: u64,
        result: Result<(), String>,
    },
    /// The build a debugger plugin asked for is over.
    DebuggerBuilt {
        request: u64,
        outcome: crate::app::debug_plugin::StepOutcome,
    },
    /// The run configurations were worked out (see `app/run.rs`).
    RunList(crate::launch::RunList),
    /// The build of a run is over: how it went. `generation` tells which build, since a
    /// run started again leaves the one before it behind.
    RunBuilt {
        id: String,
        generation: u64,
        outcome: crate::app::run::BuildOutcome,
    },
}

impl From<trcode_files::watcher::WatchEvent> for Event {
    fn from(event: trcode_files::watcher::WatchEvent) -> Self {
        match event {
            trcode_files::watcher::WatchEvent::Changed(paths) => Self::FilesChanged(paths),
            trcode_files::watcher::WatchEvent::Failed(message) => Self::WatchFailed(message),
        }
    }
}
