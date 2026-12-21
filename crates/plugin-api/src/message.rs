//! The messages: JSON, one object each, with a `type` field.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::MAX_MESSAGE;

/// Why a message could not be written or read.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MessageError {
    #[error("a message of {0} bytes, more than the {MAX_MESSAGE} allowed")]
    TooBig(usize),
    #[error("not a message: {0}")]
    Invalid(String),
}

/// What the editor tells a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ToPlugin {
    /// The plugin was loaded, or started again after it trapped: draw.
    Start,
    /// Something changed that the plugin may want to draw again.
    Refresh,
    /// One of the plugin's actions was run (from a key, the palette or a
    /// binding of the user's): `action` is the `id` of its [`ActionDecl`].
    Action { action: String },
    /// Text was typed (or pasted) into the plugin's input view (see
    /// [`WireView::Input`]). Only sent while that view has the keyboard.
    Text { text: String },
    /// A key that is not text was pressed in the plugin's input view: `key` is
    /// `backspace`, `delete`, `enter`, `tab`, `left`, `right`, `up`, `down`,
    /// `home`, `end`, `page_up` or `page_down`, or a single character when
    /// `ctrl` or `alt` was held with it.
    Key {
        key: String,
        #[serde(default)]
        ctrl: bool,
        #[serde(default)]
        alt: bool,
        #[serde(default)]
        shift: bool,
    },
    /// The user pressed `esc` in the input view: the editor takes the keyboard
    /// back. The plugin should stop showing the input.
    InputEnded,
    /// The user clicked row `row` of the plugin's [`WireView::Rows`]: the index of
    /// the line in `lines`, as the plugin sent them.
    Click { row: usize },
    /// The user right-clicked row `row` of the plugin's [`WireView::Rows`] (the index of the line
    /// in `lines`, as for [`ToPlugin::Click`]). The plugin answers with [`FromPlugin::Menu`], the
    /// items of the menu to show at the pointer, or with nothing for no menu. Plugin API 1.10.
    ContextClick { row: usize },
    /// The size of the plugin's pane in cells, inside its frame: sent when the pane
    /// is on screen (and when its size changes), so that a plugin can wrap its text.
    /// A plugin that has not been told assumes 80 columns. Plugin API 1.5.
    Size { width: u16, height: u16 },
    /// The mouse wheel was turned over the plugin's pane: `lines` is how far, down when
    /// positive (a notch is 3). The plugin decides what to scroll. Plugin API 1.5.
    Scroll { lines: i16 },
    /// The user pressed the button with this `id` of a [`WireView::Buttons`] (a
    /// button that is not enabled is never reported). Plugin API 1.4.
    Press { button: String },
    /// The user clicked the line to type into ([`WireView::Input`]), at character
    /// `column` of its text (the end of the text when they clicked past it): the
    /// plugin usually makes the line active and puts the cursor there. Plugin API 1.4.
    InputClick { column: usize },
    /// What git says changed: sent to a plugin with [`Capability::GitRead`] after
    /// it starts, and whenever the repository's state differs from before. It
    /// is a summary; the files are asked for with [`FromPlugin::GitEntries`].
    GitChanged { summary: GitSummary },
    /// The project is not in a git repository (any more), or `git` is not there:
    /// what the plugin has of it is out of date and should be dropped.
    GitUnavailable,
    /// The answer to [`FromPlugin::GitEntries`]: the page asked for. It always
    /// comes from the latest state of the repository, and `generation` says which
    /// that is: when it is not the generation of the pages the plugin already
    /// has, the plugin starts over.
    GitEntries {
        request: u64,
        generation: u64,
        section: GitSection,
        /// Where the page starts, and how many entries the section has in all.
        offset: usize,
        total: usize,
        entries: Vec<GitEntry>,
    },
    /// The answer to [`FromPlugin::GitLog`]: the page of commits asked for, newest first.
    /// `more` says whether the log goes on after them. Plugin API 1.19.
    GitLog {
        request: u64,
        commits: Vec<GitCommit>,
        more: bool,
    },
    /// The saved text of the file in front in the editor, for a plugin with
    /// [`Capability::FilesText`], when the file is one of the plugin's `file_types`:
    /// sent when the tab in front changes, after the file is saved, and when the file
    /// changes on disk. `path` is from the root of the repository (the project's folder
    /// when there is none) with `/`, as [`FromPlugin::OpenFile`] takes it (the whole
    /// path for a file outside it). `text` is what is on disk, not the buffer, and `modified`
    /// says that the buffer has changes that are not saved. At most
    /// [`crate::MAX_FILE_TEXT`] bytes; plugin API 1.5.
    FileText {
        path: String,
        text: String,
        #[serde(default)]
        modified: bool,
    },
    /// The file in front is not one the plugin gets (another kind, no file, not UTF-8):
    /// what it shows of the last [`ToPlugin::FileText`] is out of date. Plugin API 1.5.
    FileCleared,
    /// The file in front is one of the plugin's, but has more than
    /// [`crate::MAX_FILE_TEXT`] bytes (`bytes`): its text is not sent. Plugin API 1.5.
    FileTooLarge { path: String, bytes: u64 },
    /// Another plugin calls this one (needs [`Capability::PluginServe`]): `from` is
    /// the id of the caller, `request` the caller's number for the call, `method`
    /// what is asked and `payload` its arguments, text the two plugins agree on
    /// (usually JSON; the editor does not read it). Answer with
    /// [`FromPlugin::Reply`], once or in many parts, the last with `last` set.
    /// Plugin API 1.6.
    Call {
        from: String,
        request: u64,
        method: String,
        payload: String,
    },
    /// A part of the answer to [`FromPlugin::Call`] with the same `request`, from
    /// the plugin it was made to. After the part with `last` set no more come.
    /// Plugin API 1.6.
    Reply {
        from: String,
        request: u64,
        payload: String,
        #[serde(default)]
        last: bool,
    },
    /// The caller `from` stopped its call `request` ([`FromPlugin::CallCancel`]), or
    /// went away (it trapped or was turned off): stop working on it. Whatever the
    /// plugin still says about it is dropped. Plugin API 1.6.
    CallCancelled { from: String, request: u64 },
    /// Text a command that the plugin started with [`FromPlugin::Run`] wrote, in the
    /// order it wrote it on each `stream`; at most [`crate::MAX_RUN_CHUNK`] bytes, cut
    /// at a line break when there is one (bytes that are not UTF-8 are replaced). Plugin
    /// API 1.7.
    RunOutput {
        request: u64,
        stream: RunStream,
        text: String,
    },
    /// The command `request` ended: with the exit `code` (`None` when it was stopped by
    /// a signal, which is what a stop is), `cancelled` when [`FromPlugin::RunCancel`] or
    /// the user stopped it, and `truncated` when it wrote more than
    /// [`crate::MAX_RUN_OUTPUT`] and the rest of its output was dropped. The last
    /// message about the request. Plugin API 1.7.
    RunDone {
        request: u64,
        code: Option<i32>,
        #[serde(default)]
        cancelled: bool,
        #[serde(default)]
        truncated: bool,
    },
    /// Whether the user trusts the folder that is open, which decides if commands
    /// are run ([`Refusal::Untrusted`]): sent to a plugin with
    /// [`Capability::ProcessRun`] when it starts and whenever the answer changes. Plugin
    /// API 1.7.
    Trust { trusted: bool },
    /// The request `request` was done.
    Done { request: u64 },
    /// The request `request` was not done.
    Refused { request: u64, reason: Refusal },
    /// The user starts the debugger on the file `file` (a path from the root of the project,
    /// with `/`; empty for a buffer with no file), and the editor asks the plugin that is the
    /// debugger of that kind of file (needs [`Capability::DebugAdapter`]) what to build first.
    /// The answer is [`FromPlugin::DebugBuild`], or [`FromPlugin::DebugFailed`] when there is
    /// nothing to debug. The first of two calls: the plugin keeps nothing between them, whatever
    /// it needs later it puts in `state` of its answer. `root` is the whole path of the project's
    /// folder (the adapter wants whole paths: `program`, `cwd`), and `config` the run
    /// configuration the user has chosen (the Run picker, `.trcode/launch.toml`) when it is a
    /// program the editor knows how to describe, so the plugin builds what the user chose and
    /// not only what the file in front is. Plugin API 1.16.
    DebugPrepare {
        request: u64,
        file: String,
        #[serde(default)]
        root: String,
        /// The system and the processor the editor runs on, as `linux-x86_64` (see
        /// [`crate::platform`]): a plugin built for WebAssembly cannot tell, and a program is
        /// named differently on Windows.
        #[serde(default)]
        platform: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        config: Option<Box<DebugConfig>>,
    },
    /// The program is ready (the build the plugin asked for ended well, or it asked for none):
    /// `state` is what the plugin put in [`FromPlugin::DebugBuild`]. The answer is
    /// [`FromPlugin::DebugSettings`], the settings the adapter is started with, or
    /// [`FromPlugin::DebugFailed`]. Not sent when the build failed or the user stopped the
    /// session: the plugin is not told, since it keeps nothing. Plugin API 1.16.
    DebugLaunch { request: u64, state: String },
    /// A kind of message a later version of the editor sends.
    #[serde(other)]
    Unknown,
}

/// What a plugin tells the editor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum FromPlugin {
    /// Replace what the plugin's pane shows.
    SetView { view: WireView },
    /// Asks for a page of the files git lists in a section (needs
    /// [`Capability::GitRead`]). The answer is [`ToPlugin::GitEntries`] with the
    /// same `request`, or [`ToPlugin::Refused`]. A `limit` over [`MAX_PAGE`] is
    /// lowered to it.
    GitEntries {
        request: u64,
        section: GitSection,
        #[serde(default)]
        offset: usize,
        limit: usize,
    },
    /// Asks for a page of the log of the branch that is checked out (needs
    /// [`Capability::GitRead`]): `limit` commits from `offset` (counted from 0, the newest).
    /// A `limit` over [`MAX_LOG_PAGE`] is lowered to it. The answer is [`ToPlugin::GitLog`]
    /// with the same `request`, or [`ToPlugin::Refused`] ([`Refusal::Failed`] with what git
    /// said). Plugin API 1.19.
    GitLog {
        request: u64,
        #[serde(default)]
        offset: usize,
        limit: usize,
    },
    /// Shows what a commit changed, in a tab of its own that cannot be edited (needs
    /// [`Capability::EditorOpen`]): `hash` is a commit of the log, or anything else git
    /// names a commit by. The answer is [`ToPlugin::Done`] when the tab is being made (git is
    /// asked in the background; a message to the user says when it is not a commit).
    /// Plugin API 1.19.
    OpenCommit { request: u64, hash: String },
    /// Opens a file in the editor (needs [`Capability::EditorOpen`]): `path` is
    /// from the root of the repository, as in [`GitEntry::path`]. The answer is
    /// [`ToPlugin::Done`] or [`ToPlugin::Refused`]. With a `line` (counted from 1; and a
    /// `column`, also from 1) the cursor is put there, held to what the file has, and the
    /// keyboard goes to the editor; without one the file is only opened. `line` and
    /// `column` are plugin API 1.9.
    OpenFile {
        request: u64,
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        column: Option<u32>,
    },
    /// Shows a file next to the file as it is in `HEAD`, in a tab of its own (needs
    /// [`Capability::EditorOpen`]): `path` is from the root of the repository, as for
    /// [`FromPlugin::OpenFile`]. The right side is the file itself, which the user can edit; a
    /// file that is gone from the disk (a deleted one) has an empty right side that cannot be
    /// edited, and one that `HEAD` does not have has an empty left side. The answer is
    /// [`ToPlugin::Done`] when the tab is shown, [`Refusal::BadArgument`] for a path that
    /// cannot be one, and [`Refusal::Failed`] with the reason when there is nothing to compare
    /// (the file is not text, or is too large to compare, or is not in the repository).
    /// Plugin API 1.15.
    OpenDiff { request: u64, path: String },
    /// Shows every file that changed against `HEAD` as snippets of one tab, old text on the
    /// left (needs [`Capability::EditorOpen`]); a tab that is there already is made again.
    /// The answer is [`ToPlugin::Done`] when the comparison has started (it runs in the
    /// background; a message to the user says when there is nothing to show), or
    /// [`Refusal::NoRepository`]. Plugin API 1.18.
    OpenChanges { request: u64 },
    /// Stages the file (needs [`Capability::GitWrite`]): `path` is from the root
    /// of the repository, as in [`GitEntry::path`]. The answer is
    /// [`ToPlugin::Done`] or [`ToPlugin::Refused`].
    GitStage { request: u64, path: String },
    /// Takes the file out of the staged changes (needs [`Capability::GitWrite`]).
    GitUnstage { request: u64, path: String },
    /// Throws away the changes to the file in `section` (needs [`Capability::GitWrite`]), which
    /// cannot be undone, so the editor asks the user first and the answer waits for it:
    /// [`GitSection::Changes`] puts the file back as it is staged (or as it was committed),
    /// [`GitSection::Staged`] puts it back as it was committed (a file that was added is
    /// removed), and [`GitSection::Untracked`] deletes the file or folder. Any other section is
    /// [`Refusal::BadArgument`], a user who says no is [`Refusal::Cancelled`], and the answer
    /// for a done change is [`ToPlugin::Done`]. Plugin API 1.14.
    GitDiscard {
        request: u64,
        path: String,
        section: GitSection,
    },
    /// Stages every change in the working folder (needs [`Capability::GitWrite`]).
    /// Plugin API 1.4.
    GitStageAll { request: u64 },
    /// Takes everything out of the staged changes (needs [`Capability::GitWrite`]).
    /// Plugin API 1.4.
    GitUnstageAll { request: u64 },
    /// Commits what is staged with `message` (needs [`Capability::GitWrite`]). The
    /// answer is [`ToPlugin::Done`], or [`ToPlugin::Refused`] with
    /// [`Refusal::BadArgument`] for an empty message, [`Refusal::NothingStaged`] when
    /// nothing is staged, and [`Refusal::Failed`] with what git and its hooks printed.
    /// Plugin API 1.4.
    GitCommit { request: u64, message: String },
    /// Fetches from the remote (needs [`Capability::GitRemote`]). It runs until it
    /// ends, is stopped with [`FromPlugin::GitCancel`] or the user presses `esc`,
    /// or five minutes have passed; the answer is [`ToPlugin::Done`] or
    /// [`ToPlugin::Refused`]. Only one of fetch, pull and push runs at a time
    /// ([`Refusal::Busy`]). Plugin API 1.4.
    GitFetch { request: u64 },
    /// Brings the branch up to date with its upstream when that is only a move
    /// forward (`git pull --ff-only`); branches that diverged are refused with git's
    /// text ([`Refusal::Failed`]) and nothing changes. Needs [`Capability::GitRemote`].
    /// Plugin API 1.4.
    GitPull { request: u64 },
    /// Pushes the branch; one with no upstream is pushed with `-u` when the
    /// repository has exactly one remote. Needs [`Capability::GitRemote`]. Plugin
    /// API 1.4.
    GitPush { request: u64 },
    /// Stops the fetch, pull or push that is running (needs
    /// [`Capability::GitRemote`]); the stopped one is answered with
    /// [`Refusal::Cancelled`], and this with [`ToPlugin::Done`] whether one was
    /// running or not. Plugin API 1.4.
    GitCancel { request: u64 },
    /// Calls another plugin by its id (needs [`Capability::PluginCall`]); the other
    /// must have [`Capability::PluginServe`]. The answer comes as
    /// [`ToPlugin::Reply`] parts with the same `request`, or as [`ToPlugin::Refused`]
    /// ([`Refusal::NoSuchPlugin`] when there is no such plugin or it does not serve,
    /// [`Refusal::Gone`] when it trapped or was turned off before the last part,
    /// [`Refusal::Busy`] over [`crate::MAX_OPEN_CALLS`] calls at once, [`Refusal::BadArgument`]
    /// for a `request` that is open already or a call to itself). `payload` is text the
    /// two agree on. Plugin API 1.6.
    Call {
        request: u64,
        to: String,
        method: String,
        #[serde(default)]
        payload: String,
    },
    /// A part of the answer to the call `request` made by the plugin `to` (needs
    /// [`Capability::PluginServe`]); `last` ends the call. A part for a call that is
    /// not open (cancelled, ended, made by another plugin) is dropped. Plugin API 1.6.
    Reply {
        to: String,
        request: u64,
        payload: String,
        #[serde(default)]
        last: bool,
    },
    /// Stops the call `request` this plugin made: the other plugin is told
    /// ([`ToPlugin::CallCancelled`]) and anything it says after is dropped, so the
    /// caller never hears of a call it gave up. Calls that are not open are ignored.
    /// Plugin API 1.6.
    CallCancel { request: u64 },
    /// Runs a command (needs [`Capability::ProcessRun`]): `program` is a name looked up
    /// on `PATH` and `args` are its arguments, run with no shell in `cwd`, a folder of
    /// the project as a path from its root with `/` (the root when empty; no `..`).
    /// It must match a pattern of the manifest's `run` ([`Refusal::NotAllowed`]) and
    /// the folder must be trusted ([`Refusal::Untrusted`]); at most
    /// [`crate::MAX_OPEN_RUNS`] run at once ([`Refusal::Busy`]). What it writes comes as
    /// [`ToPlugin::RunOutput`], its end as [`ToPlugin::RunDone`]; a command that cannot
    /// be started is [`ToPlugin::Refused`] with [`Refusal::Failed`]. Its standard input
    /// is empty. A command still running when the plugin is turned off, replaced or
    /// trapped is killed with everything it started. Plugin API 1.7.
    Run {
        request: u64,
        program: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        cwd: String,
    },
    /// Kills the command `request` (needs [`Capability::ProcessRun`]); it ends with
    /// [`ToPlugin::RunDone`] saying `cancelled`. A command that is not running is
    /// ignored. Plugin API 1.7.
    RunCancel { request: u64 },
    /// The items of a menu to show at the pointer, as the answer to [`ToPlugin::ContextClick`]
    /// (a menu nobody asked for is not shown). Each item is one of the plugin's actions (its
    /// `id` in the manifest), shown with the title and the keys the manifest gives it, and
    /// choosing it runs the action, so the plugin is told [`ToPlugin::Action`] as for a key. An
    /// action the manifest does not have is left out, and so are the items past
    /// [`crate::MAX_MENU_ITEMS`]. Plugin API 1.10.
    Menu { items: Vec<WireMenuItem> },
    /// Shows `text` in a popup with `title`, to read and scroll (esc closes it). Plain text
    /// that is not turned into anything: a message the plugin has, such as why a test failed.
    /// At most [`crate::MAX_POPUP_TEXT`] bytes are shown (the rest is cut, on a line). It
    /// needs no capability and has no answer, but a popup is not opened over another one.
    /// Plugin API 1.11.
    Popup { title: String, text: String },
    /// Starts the program `program` under the debugger, in the editor's terminal tab for it
    /// (needs [`Capability::DebugStart`]): the debugger plugin of `language` debugs it (the
    /// editor asks it as for the Debug key, with the program as built already: no build), with
    /// the arguments `args`, the variables `env` (`NAME=value`) and in `cwd`, a folder of the
    /// project as a path from its root with `/` (the root when empty; no `..`), and the
    /// breakpoints of the user. The program is a path of an executable the plugin has built. The
    /// folder must be trusted ([`Refusal::Untrusted`]); a session that is going is
    /// [`Refusal::Busy`]. The answer is [`ToPlugin::Done`] when the session was started, or
    /// [`ToPlugin::Refused`] with [`Refusal::Failed`] (no debugger for `language`, say). Plugin
    /// API 1.11; `language` is 1.17.
    Debug {
        request: u64,
        program: String,
        /// The kind of source file the program is made from, as an extension (`rs`, `go`): it
        /// names the debugger plugin whose manifest lists it. Empty means `rs`, which is all a
        /// plugin of API 1.11 to 1.16 could debug.
        #[serde(default)]
        language: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: Vec<String>,
        #[serde(default)]
        cwd: String,
    },
    /// The answer to [`ToPlugin::DebugPrepare`] (needs [`Capability::DebugAdapter`]): the
    /// `build` to run first, or none when the program needs no build. The editor runs the build
    /// in its terminal tab, where the user watches it, and its problems go to the Errors view,
    /// as for Run; it must be a command the manifest's `run` allows (so the plugin needs
    /// [`Capability::ProcessRun`] too: [`Refusal::NotAllowed`] otherwise), in a folder the user
    /// trusts ([`Refusal::Untrusted`]). When it ends well the plugin is sent
    /// [`ToPlugin::DebugLaunch`] with `state` handed back as it was; when it fails the session
    /// ends there. Plugin API 1.16.
    DebugBuild {
        request: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        build: Option<DebugBuildStep>,
        #[serde(default)]
        state: String,
    },
    /// The answer to [`ToPlugin::DebugLaunch`] (needs [`Capability::DebugAdapter`]): the
    /// settings the adapter is started with (`launch` of the Debug Adapter Protocol), as the text
    /// of a JSON object. The editor keeps only the keys of the manifest's `launch_keys` and drops
    /// the others, saying so to the user; text that is not a JSON object is
    /// [`Refusal::BadArgument`]. Plugin API 1.16.
    DebugSettings { request: u64, settings: String },
    /// The plugin cannot start a debug session (needs [`Capability::DebugAdapter`]): the answer to
    /// [`ToPlugin::DebugPrepare`] or [`ToPlugin::DebugLaunch`] when there is nothing to debug
    /// (no `go.mod`, a file that is not a program). `message` is shown to the user. Plugin API
    /// 1.16.
    DebugFailed { request: u64, message: String },
    /// A kind of message a later version of the plugin API has.
    #[serde(other)]
    Unknown,
}

/// The run configuration a debugger plugin is told of ([`ToPlugin::DebugPrepare`]): what to
/// start, with the arguments, variables and folder the user gave it, the placeholders
/// (`${file}`, `${workspaceFolder}`) filled in. Plugin API 1.16.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DebugConfig {
    /// What the run list calls it.
    pub name: String,
    /// The cargo target it starts, when it is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<DebugTarget>,
    #[serde(default)]
    pub args: Vec<String>,
    /// Variables as `NAME=value`.
    #[serde(default)]
    pub env: Vec<String>,
    /// The folder the program runs in, as a whole path.
    #[serde(default)]
    pub cwd: String,
    /// Whether it is built in release mode.
    #[serde(default)]
    pub release: bool,
    /// A program that is built already, as a whole path, when the session is for one (the
    /// `Debug` message of a plugin that ran a test): there is nothing to build, and `target` is
    /// not set. Plugin API 1.17.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

impl DebugConfig {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            target: None,
            args: Vec::new(),
            env: Vec::new(),
            cwd: String::new(),
            release: false,
            program: None,
        }
    }
}

/// A cargo target: a binary or an example of a package. Plugin API 1.16.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DebugTarget {
    /// `bin` or `example`.
    pub kind: String,
    pub name: String,
    pub package: String,
    /// The `Cargo.toml` of the package, as a whole path.
    pub manifest: String,
    /// The features cargo will not build it without.
    #[serde(default)]
    pub features: Vec<String>,
    /// Where cargo puts what it builds, as a whole path (empty when the editor does not know).
    #[serde(default)]
    pub directory: String,
}

impl DebugTarget {
    pub fn new(
        kind: impl Into<String>,
        name: impl Into<String>,
        package: impl Into<String>,
        manifest: impl Into<String>,
    ) -> Self {
        Self {
            kind: kind.into(),
            name: name.into(),
            package: package.into(),
            manifest: manifest.into(),
            features: Vec::new(),
            directory: String::new(),
        }
    }
}

/// A command a debugger plugin has the editor run before the debugger starts
/// ([`FromPlugin::DebugBuild`]): `program` is a name looked up on `PATH`, `args` its arguments,
/// run with no shell in `cwd`, a folder of the project as a path from its root with `/` (the
/// root when empty; no `..`). Plugin API 1.16.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DebugBuildStep {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: String,
}

impl DebugBuildStep {
    pub fn new(program: impl Into<String>, args: Vec<String>, cwd: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args,
            cwd: cwd.into(),
        }
    }
}

/// An item of a menu a plugin shows ([`FromPlugin::Menu`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum WireMenuItem {
    /// One of the plugin's actions, by its `id` in the manifest.
    Action { action: String },
    /// A rule between groups of items.
    Separator,
    /// A kind of item a later version has.
    #[serde(other)]
    Unknown,
}

impl WireMenuItem {
    pub fn action(action: impl Into<String>) -> Self {
        Self::Action {
            action: action.into(),
        }
    }
}

/// What a plugin's pane shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum WireView {
    /// Lines of text, each in the style of a theme slot.
    Lines {
        #[serde(default)]
        lines: Vec<WireLine>,
    },
    /// A list with one row highlighted.
    List {
        #[serde(default)]
        items: Vec<String>,
        #[serde(default)]
        selected: Option<usize>,
    },
    /// Lines with a row that is selected: the editor draws them with the row
    /// highlighted and scrolls so that it is on screen, and tells the plugin of a
    /// click on a row ([`ToPlugin::Click`]). Each line may be made of spans that
    /// have styles of their own.
    Rows {
        #[serde(default)]
        lines: Vec<WireLine>,
        #[serde(default)]
        selected: Option<usize>,
    },
    /// A line of text the user types into: the prompt, then the text the plugin
    /// holds, with the cursor at character `cursor` of it. While a pane shows
    /// this and has the keyboard, every key goes to the plugin as [`ToPlugin::Text`]
    /// or [`ToPlugin::Key`] (except `esc`, which the editor keeps for itself and
    /// answers with [`ToPlugin::InputEnded`]), and the plugin sends a new view for
    /// every change.
    Input {
        #[serde(default)]
        prompt: String,
        #[serde(default)]
        value: String,
        #[serde(default)]
        cursor: usize,
        /// Whether the line is being typed into. Only a line inside a
        /// [`WireView::Column`] can be inactive (the other parts of the column then
        /// have the keys); a line that is the whole view always is. Plugin API 1.4.
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        active: bool,
    },
    /// A row of buttons. A click on an enabled one is [`ToPlugin::Press`]. Plugin
    /// API 1.4.
    Buttons {
        #[serde(default)]
        buttons: Vec<WireButton>,
    },
    /// Parts one under the other: a [`WireView::Buttons`] row and a
    /// [`WireView::Input`] line take a row of the pane each, a [`WireView::Lines`]
    /// as many as it has lines, and a [`WireView::Rows`] or [`WireView::List`]
    /// takes what is left (two of them share it). A column inside a column is not
    /// drawn. Plugin API 1.4.
    Column {
        #[serde(default)]
        parts: Vec<WireView>,
    },
    /// A kind of view a later version of the plugin API has.
    #[serde(other)]
    Unknown,
}

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

/// A button of a [`WireView::Buttons`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WireButton {
    /// What [`ToPlugin::Press`] names it by.
    pub id: String,
    /// What it shows.
    #[serde(default)]
    pub label: String,
    /// Whether it can be pressed; a button that cannot is drawn dim.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

impl WireButton {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            enabled: true,
        }
    }

    /// The same button, pressable or not.
    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// One line of text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WireLine {
    #[serde(default)]
    pub text: String,
    /// The theme slot that styles it; a slot the theme does not have is plain text.
    #[serde(default)]
    pub slot: String,
    /// The line as pieces of text with styles of their own; when there are any,
    /// they are the line and `text` is not drawn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<WireSpan>,
}

/// A piece of a line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WireSpan {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub slot: String,
}

impl WireSpan {
    pub fn new(text: impl Into<String>, slot: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            slot: slot.into(),
        }
    }
}

impl WireLine {
    pub fn new(text: impl Into<String>, slot: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            slot: slot.into(),
            spans: Vec::new(),
        }
    }

    /// A line made of pieces with styles of their own.
    pub fn of_spans(spans: impl IntoIterator<Item = WireSpan>) -> Self {
        Self {
            text: String::new(),
            slot: String::new(),
            spans: spans.into_iter().collect(),
        }
    }
}

impl WireView {
    pub fn lines(lines: impl IntoIterator<Item = WireLine>) -> Self {
        Self::Lines {
            lines: lines.into_iter().collect(),
        }
    }

    pub fn rows(lines: impl IntoIterator<Item = WireLine>, selected: Option<usize>) -> Self {
        Self::Rows {
            lines: lines.into_iter().collect(),
            selected,
        }
    }

    pub fn list(items: impl IntoIterator<Item = String>, selected: Option<usize>) -> Self {
        Self::List {
            items: items.into_iter().collect(),
            selected,
        }
    }
}

impl ToPlugin {
    pub fn action(action: impl Into<String>) -> Self {
        Self::Action {
            action: action.into(),
        }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn key(key: impl Into<String>, ctrl: bool, alt: bool, shift: bool) -> Self {
        Self::Key {
            key: key.into(),
            ctrl,
            alt,
            shift,
        }
    }
}

/// An action a plugin has: it shows in the command palette and can have keys.
/// The manifest lists them; the editor sends [`ToPlugin::Action`] when one runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ActionDecl {
    /// What the plugin knows it by; no `:` in it.
    pub id: String,
    /// What the palette shows after the plugin's name.
    #[serde(default)]
    pub title: String,
    /// Keys that run it while the plugin's pane has the keyboard, such as `s` or
    /// `ctrl+k ctrl+s`, which the user can change in their keymap.
    #[serde(default)]
    pub keys: Option<String>,
}

impl ActionDecl {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            keys: None,
        }
    }

    /// The same action with default keys.
    #[must_use]
    pub fn with_keys(mut self, keys: impl Into<String>) -> Self {
        self.keys = Some(keys.into());
        self
    }
}

impl WireView {
    pub fn input(prompt: impl Into<String>, value: impl Into<String>, cursor: usize) -> Self {
        Self::Input {
            prompt: prompt.into(),
            value: value.into(),
            cursor,
            active: true,
        }
    }

    /// A line to type into that is not being typed into (inside a
    /// [`WireView::Column`]).
    pub fn idle_input(prompt: impl Into<String>, value: impl Into<String>, cursor: usize) -> Self {
        Self::Input {
            prompt: prompt.into(),
            value: value.into(),
            cursor,
            active: false,
        }
    }

    pub fn buttons(buttons: impl IntoIterator<Item = WireButton>) -> Self {
        Self::Buttons {
            buttons: buttons.into_iter().collect(),
        }
    }

    pub fn column(parts: impl IntoIterator<Item = WireView>) -> Self {
        Self::Column {
            parts: parts.into_iter().collect(),
        }
    }
}

impl FromPlugin {
    pub fn set_view(view: WireView) -> Self {
        Self::SetView { view }
    }
}

/// Which output of a command text came from. Plugin API 1.7.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RunStream {
    Stdout,
    Stderr,
    /// An output a newer editor has that this version does not know; read it as
    /// output of no stream in particular.
    #[serde(other)]
    Unknown,
}

/// What a plugin may ask the editor for. The manifest lists what the plugin
/// uses and the editor refuses the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Capability {
    /// Read what git says of the project: the branch, the files that changed.
    #[serde(rename = "git.read")]
    GitRead,
    /// Change the repository: stage and unstage files.
    #[serde(rename = "git.write")]
    GitWrite,
    /// Open files of the project in the editor.
    #[serde(rename = "editor.open")]
    EditorOpen,
    /// Fetch from, pull from and push to the remotes of the repository: it reaches
    /// the network. Plugin API 1.4.
    #[serde(rename = "git.remote")]
    GitRemote,
    /// Receive the saved text of the files in front in the editor that are of the
    /// kinds the manifest names (`file_types`). Plugin API 1.5.
    #[serde(rename = "files.text")]
    FilesText,
    /// Call other plugins that serve ([`FromPlugin::Call`]). Plugin API 1.6.
    #[serde(rename = "plugin.call")]
    PluginCall,
    /// Be called by other plugins ([`ToPlugin::Call`]) and answer them. Plugin API 1.6.
    #[serde(rename = "plugin.serve")]
    PluginServe,
    /// Run the commands the manifest's `run` allows, in a folder the user trusts.
    /// Plugin API 1.7.
    #[serde(rename = "process.run")]
    ProcessRun,
    /// Start a program under the debugger ([`FromPlugin::Debug`]), in a folder the user
    /// trusts. Plugin API 1.11.
    #[serde(rename = "debug.start")]
    DebugStart,
    /// Be the debugger of the languages its manifest's `[debugger]` names: the editor starts
    /// the adapter it describes, with the launch settings the plugin gives, in a folder the
    /// user trusts. Plugin API 1.16.
    #[serde(rename = "debug.adapter")]
    DebugAdapter,
    /// A capability a later version of the plugin API has.
    #[serde(other)]
    Unknown,
}

impl Capability {
    /// Every capability this version has.
    pub const ALL: [Self; 10] = [
        Self::GitRead,
        Self::GitWrite,
        Self::EditorOpen,
        Self::GitRemote,
        Self::FilesText,
        Self::PluginCall,
        Self::PluginServe,
        Self::ProcessRun,
        Self::DebugStart,
        Self::DebugAdapter,
    ];

    /// The name a manifest writes it by.
    pub const fn name(self) -> &'static str {
        match self {
            Self::GitRead => "git.read",
            Self::GitWrite => "git.write",
            Self::EditorOpen => "editor.open",
            Self::GitRemote => "git.remote",
            Self::FilesText => "files.text",
            Self::PluginCall => "plugin.call",
            Self::PluginServe => "plugin.serve",
            Self::ProcessRun => "process.run",
            Self::DebugStart => "debug.start",
            Self::DebugAdapter => "debug.adapter",
            Self::Unknown => "unknown",
        }
    }

    /// The capability a manifest names, or `None` for a name this version does not
    /// have (a plugin built for a later version, or a misspelling).
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|capability| capability.name() == name)
    }
}

/// The files git lists, in the groups a Git pane shows. A file changed both in
/// the index and since is in two of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GitSection {
    /// Changes that are staged.
    Staged,
    /// Changes to files git knows that are not staged.
    Changes,
    /// Files git does not know.
    Untracked,
    /// Files a merge left with conflicts.
    Conflicts,
    #[serde(other)]
    Unknown,
}

/// What happened to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GitKind {
    Modified,
    TypeChanged,
    Added,
    Deleted,
    Renamed,
    Copied,
    Untracked,
    Conflicted,
    #[serde(other)]
    Unknown,
}

/// One commit of the log ([`ToPlugin::GitLog`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GitCommit {
    /// The full hash.
    pub hash: String,
    pub subject: String,
    pub author: String,
    /// The day, as `2026-12-21`.
    pub date: String,
}

impl GitCommit {
    pub fn new(
        hash: impl Into<String>,
        subject: impl Into<String>,
        author: impl Into<String>,
        date: impl Into<String>,
    ) -> Self {
        Self {
            hash: hash.into(),
            subject: subject.into(),
            author: author.into(),
            date: date.into(),
        }
    }
}

/// One file in a [`GitSection`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GitEntry {
    /// From the root of the repository, with `/` between the parts.
    pub path: String,
    /// Where a renamed or copied file came from.
    #[serde(default)]
    pub original: Option<String>,
    pub kind: GitKind,
}

impl GitEntry {
    pub fn new(path: impl Into<String>, kind: GitKind) -> Self {
        Self {
            path: path.into(),
            original: None,
            kind,
        }
    }

    #[must_use]
    pub fn renamed_from(mut self, original: impl Into<String>) -> Self {
        self.original = Some(original.into());
        self
    }
}

/// How the repository is, in a few numbers: what [`ToPlugin::GitChanged`] says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GitSummary {
    /// Counts the states of the repository that differed from the one before; the
    /// pages of [`ToPlugin::GitEntries`] say which of them they are from.
    pub generation: u64,
    /// The branch checked out; `None` when `HEAD` is detached.
    #[serde(default)]
    pub branch: Option<String>,
    /// The commit `HEAD` is at; `None` before the first commit.
    #[serde(default)]
    pub commit: Option<String>,
    /// The branch it follows, such as `origin/main`.
    #[serde(default)]
    pub upstream: Option<String>,
    #[serde(default)]
    pub ahead: u32,
    #[serde(default)]
    pub behind: u32,
    /// How many files each [`GitSection`] has.
    #[serde(default)]
    pub staged: usize,
    #[serde(default)]
    pub changes: usize,
    #[serde(default)]
    pub untracked: usize,
    #[serde(default)]
    pub conflicts: usize,
}

impl GitSummary {
    /// A summary of generation `generation` with nothing in it.
    pub fn empty(generation: u64) -> Self {
        Self {
            generation,
            branch: None,
            commit: None,
            upstream: None,
            ahead: 0,
            behind: 0,
            staged: 0,
            changes: 0,
            untracked: 0,
            conflicts: 0,
        }
    }
}

/// Why a request was not done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Refusal {
    /// The plugin's manifest does not list the capability the request needs.
    Denied { capability: Capability },
    /// The project is not in a git repository, or `git` is not there.
    NoRepository,
    /// An argument that cannot be right: a path outside the repository, for one.
    BadArgument {
        #[serde(default)]
        detail: String,
    },
    /// A commit was asked for and nothing is staged. Plugin API 1.4.
    NothingStaged,
    /// A fetch, pull or push is running already. Plugin API 1.4.
    Busy,
    /// The user (or the plugin) stopped the command. Plugin API 1.4.
    Cancelled,
    /// The remote wants a password, a passphrase or a key the editor cannot give:
    /// what git said. The user can authenticate once in the terminal pane, or set up
    /// a credential helper or an ssh agent. Plugin API 1.4.
    AuthRequired {
        #[serde(default)]
        detail: String,
    },
    /// A call ([`FromPlugin::Call`]) to a plugin that is not there, or does not
    /// serve. Plugin API 1.6.
    NoSuchPlugin,
    /// The plugin a call was made to trapped or was turned off before it ended the
    /// call: what it said is not the whole answer. Plugin API 1.6.
    Gone,
    /// A command that no pattern of the manifest's `run` allows. Plugin API 1.7.
    NotAllowed {
        #[serde(default)]
        detail: String,
    },
    /// The folder that is open is not trusted (yet): the user is asked, and the plugin
    /// is told by [`ToPlugin::Trust`]. Plugin API 1.7.
    Untrusted,
    /// `git` itself said no; `detail` is what it said.
    Failed {
        #[serde(default)]
        detail: String,
    },
    #[serde(other)]
    Unknown,
}

macro_rules! bytes {
    ($message:ty) => {
        impl $message {
            /// The message as the bytes to send.
            pub fn to_bytes(&self) -> Result<Vec<u8>, MessageError> {
                let bytes = serde_json::to_vec(self)
                    .map_err(|error| MessageError::Invalid(error.to_string()))?;
                match bytes.len() > MAX_MESSAGE {
                    true => Err(MessageError::TooBig(bytes.len())),
                    false => Ok(bytes),
                }
            }

            /// Reads a message that was sent. A kind of message that is not known
            /// is `Unknown`, not an error; one that is not JSON, or has no `type`,
            /// is an error.
            pub fn from_bytes(bytes: &[u8]) -> Result<Self, MessageError> {
                if bytes.len() > MAX_MESSAGE {
                    return Err(MessageError::TooBig(bytes.len()));
                }
                serde_json::from_slice(bytes)
                    .map_err(|error| MessageError::Invalid(error.to_string()))
            }
        }
    };
}

bytes!(ToPlugin);
bytes!(FromPlugin);
