//! The manifest: the file that says what a plugin is and what it needs. It is
//! `manifest.toml` in the plugin's folder, next to its module:
//!
//! ```toml
//! id = "git-viewer"            # the folder name; letters, digits, `-` and `_`
//! name = "Git Viewer"
//! version = "0.1.0"
//! abi = "1.2"                  # the plugin API it was built for
//! requires = "0.7.0"           # the oldest TerminalCode it works with (optional)
//! wasm = "git_viewer.wasm"     # the module, in the same folder
//! capabilities = ["git.read", "git.write"]
//! file_types = ["md"]          # with "files.text": the files whose text it gets
//! run = ["cargo nextest *"]    # with "process.run": the commands it may run
//! view = false                 # no pane (a plugin that works for other plugins)
//! thread = "own"               # a thread of its own, for heavy work (optional)
//! tags = ["syntax", "rust"]    # to find it by in the plugin manager (optional)
//!
//! [[action]]
//! id = "stage"
//! title = "Stage File"
//! keys = "s"
//! ```
//!
//! A plugin may instead be only a language (plugin API 1.12): no `wasm`, no pane, no code,
//! and the grammar is its module (what the installer downloads and checks):
//!
//! ```toml
//! id = "sol-syntax"
//! name = "Sol"
//! version = "0.0.1"
//! abi = "1.12"
//!
//! [language]
//! name = "Sol"
//! grammar = "sol.wasm"          # a tree-sitter grammar built for WebAssembly
//! extensions = ["sol", "solc"]
//! comment = "//"                # how a line is commented (optional)
//! highlights = """
//! (line_comment) @comment
//! """
//! ```
//!
//! A plugin may be the debugger of a language (plugin API 1.16): it asks for `debug.adapter`,
//! has a module (which says how to start a program), and describes the debug adapter the editor
//! starts. The adapter is a program already on the machine (`lldb-dap`), or one the installer
//! downloads from the release, checked against a hash written here:
//!
//! ```toml
//! capabilities = ["debug.adapter"]
//!
//! [debugger]
//! extensions = ["go"]              # the files it debugs
//! command = ["dlv", "dap"]         # the adapter; a program name, not a path
//! transport = "stdio"              # or "socket": the adapter dials the editor (see Transport)
//! launch_keys = ["mode", "program", "args", "cwd", "env"]   # the only keys of `launch` kept
//!
//! [[debugger.requires]]            # what the machine must have (optional, any number)
//! command = "go"
//! args = ["version"]
//! expect = ">=1.21"                # the version the command prints; left out: it only must run
//! message = "Go 1.21 or later is needed to build the program"
//!
//! [debugger.windows]               # what is different on a system (optional; also `linux`, `macos`)
//! command = ["dlv.exe", "dap", "--client-addr", "${client_addr}"]
//!
//! [[debugger.asset]]               # the program, one per platform (optional)
//! platform = "linux-x86_64"
//! file = "dlv-linux-x86_64"        # in the release, next to this manifest
//! sha256 = "…"
//! ```
//!
//! This is only the shape of the file; reading it and judging it (does the
//! editor have that version of the API, is the id good) is the editor's.

use serde::{Deserialize, Serialize};

use crate::ActionDecl;

/// Which thread the editor runs a plugin on.
///
/// Unlike the message enums this one has no `Unknown`, on purpose: the thread decides how
/// much of the machine a plugin may take and what the user is asked, so a manifest that
/// names a thread this version does not know is refused rather than run on the wrong one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Thread {
    /// The thread all plugins share: a plugin that takes long stalls the others, so
    /// each message it gets has a small budget.
    #[default]
    Shared,
    /// A thread of its own: a plugin that takes long stalls only itself, so what it is
    /// sent that is big gets a budget that grows with the size (a document to parse).
    /// The user is told when they turn the plugin on. Plugin API 1.5.
    Own,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Manifest {
    /// What the plugin is called in the editor: its pane, its actions (`id:action`)
    /// and its folder.
    pub id: String,
    /// What a person calls it; the id when left out.
    #[serde(default)]
    pub name: String,
    pub version: String,
    /// The version of the plugin API it was built for, as `major.minor`.
    pub abi: String,
    /// The oldest version of the editor it works with, as `major.minor.patch`.
    #[serde(default)]
    pub requires: Option<String>,
    /// The module, a path in the plugin's folder. Left out by a plugin that is only a
    /// [`LanguageDecl`] (plugin API 1.12), whose module is its grammar.
    #[serde(default)]
    pub wasm: String,
    /// The language the plugin adds to the editor: its grammar and how to color it. Plugin
    /// API 1.12.
    #[serde(default)]
    pub language: Option<LanguageDecl>,
    /// What it needs to be allowed to do, by name (see [`crate::Capability`]).
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// The kinds of file whose text it receives with [`crate::Capability::FilesText`],
    /// as extensions without the dot (`["md", "markdown"]`). The most it can get: the
    /// user may narrow it. Without any, it receives no file.
    #[serde(default)]
    pub file_types: Vec<String>,
    /// With [`crate::Capability::ProcessRun`]: the commands it may run, as patterns
    /// (see [`crate::RunPattern`]), such as `cargo nextest *`. Without any, it can run
    /// nothing; the user is shown every one of them when asked to allow the plugin.
    #[serde(default)]
    pub run: Vec<String>,
    /// Whether it has a pane. A plugin that only does work for other plugins (a language
    /// adapter) has none: with `view = false` it is never asked where its pane goes, has no
    /// place and no tab, and what it draws is dropped. Plugin API 1.8; before it, every plugin
    /// has a pane.
    #[serde(default = "has_view_by_default")]
    pub view: bool,
    /// The thread it runs on; the shared one when left out. A plugin that does heavy work
    /// on what it is sent (parsing a document) asks for `"own"`.
    #[serde(default)]
    pub thread: Thread,
    /// What to find the plugin by in the plugin manager: what it is (`git`, `syntax`) and the
    /// programming languages it is for (`rust`, `c++`). The editor has a closed set of them
    /// and leaves out the names it does not know, so a plugin never fails over a tag. Nothing
    /// depends on it, so it needs no new version of the API: an older editor ignores it.
    #[serde(default)]
    pub tags: Vec<String>,
    /// The debug adapter it is the debugger with, for the languages it names. Plugin API 1.16.
    #[serde(default)]
    pub debugger: Option<DebuggerDecl>,
    /// The actions it has, for the palette and for keys.
    #[serde(default, rename = "action")]
    pub actions: Vec<ActionDecl>,
}

/// How the editor talks to a debug adapter. Like [`Thread`] it has no `Unknown`: a transport this
/// version does not know is refused, not guessed at (a program started with the wrong one would
/// hang). Plugin API 1.16.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    /// On the adapter's standard input and output: the adapter is started and spoken to.
    #[default]
    Stdio,
    /// Over a local socket the editor listens on: the adapter is started with the address in its
    /// command ([`CLIENT_ADDR`]) and dials in, as delve does with `--client-addr`. For adapters
    /// that are only a server.
    Socket,
}

/// What a command of a [`Transport::Socket`] debugger has in the place of the address the adapter
/// dials: `unix:<path>` of a socket in a folder only the user can use where the system has unix
/// sockets, else `127.0.0.1:<port>`. Plugin API 1.16.
pub const CLIENT_ADDR: &str = "${client_addr}";

/// A debug adapter a plugin describes. The plugin never speaks the protocol to it (a plugin
/// cannot write to the standard input of a process): the editor starts the program, keeps the
/// session, the breakpoints and the Debug pane, and the plugin gives the launch settings.
/// Plugin API 1.16.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DebuggerDecl {
    /// The files it debugs, as extensions without the dot.
    pub extensions: Vec<String>,
    /// How the editor talks to it; its standard input and output when left out.
    #[serde(default)]
    pub transport: Transport,
    /// The adapter as a command: the program, then its arguments. The program is a name with no
    /// path. When the plugin has [`assets`](Self::assets) it is the one the installer put in the
    /// plugin's folder; without them it is looked up in the `PATH`.
    pub command: Vec<String>,
    /// The keys of the `launch` settings the plugin gives that the editor keeps; it drops every
    /// other one. The settings of an adapter can run programs (`buildFlags`, `preRunCommands`),
    /// so what a plugin that may not run a command can make the adapter do is only what is
    /// listed here.
    pub launch_keys: Vec<String>,
    /// What the machine must have, checked before a session starts.
    #[serde(default, rename = "requires")]
    pub requires: Vec<Requirement>,
    /// What differs on Linux (`[debugger.linux]`), macOS and Windows: the command, and what must
    /// be there, are replaced by the ones given (a part that is left out stays as it is above).
    /// Python is `python3` on one system and `python` on another, and a program downloaded for
    /// Windows is `dlv.exe`.
    #[serde(default)]
    pub linux: Option<SystemDecl>,
    #[serde(default)]
    pub macos: Option<SystemDecl>,
    #[serde(default)]
    pub windows: Option<SystemDecl>,
    /// The program for each platform; none when it is expected on the machine already.
    #[serde(default, rename = "asset")]
    pub assets: Vec<AdapterAsset>,
}

/// What a debugger has of its own on one system ([`DebuggerDecl::linux`] and the others): the
/// parts it names replace the ones of the debugger, the others are left. Plugin API 1.16.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SystemDecl {
    /// The adapter as a command, as for the debugger.
    #[serde(default)]
    pub command: Option<Vec<String>>,
    /// What the machine must have, instead of the debugger's list.
    #[serde(default)]
    pub requires: Option<Vec<Requirement>>,
}

impl DebuggerDecl {
    fn on(&self, system: &str) -> Option<&SystemDecl> {
        match system {
            "linux" => self.linux.as_ref(),
            "macos" => self.macos.as_ref(),
            "windows" => self.windows.as_ref(),
            _ => None,
        }
    }

    /// The adapter as a command on `system` (`linux`, `macos` or `windows`, as
    /// `std::env::consts::OS` says it).
    pub fn command_on(&self, system: &str) -> &[String] {
        self.on(system)
            .and_then(|decl| decl.command.as_deref())
            .unwrap_or(&self.command)
    }

    /// What the machine must have on `system`.
    pub fn requires_on(&self, system: &str) -> &[Requirement] {
        self.on(system)
            .and_then(|decl| decl.requires.as_deref())
            .unwrap_or(&self.requires)
    }

    /// Every command a debugger has: the one for all systems and each system's own.
    pub fn commands(&self) -> impl Iterator<Item = &Vec<String>> {
        std::iter::once(&self.command).chain(
            [&self.linux, &self.macos, &self.windows]
                .into_iter()
                .flatten()
                .filter_map(|decl| decl.command.as_ref()),
        )
    }

    /// Every list of requirements a debugger has.
    pub fn all_requires(&self) -> impl Iterator<Item = &Requirement> {
        self.requires.iter().chain(
            [&self.linux, &self.macos, &self.windows]
                .into_iter()
                .flatten()
                .filter_map(|decl| decl.requires.as_ref())
                .flatten(),
        )
    }
}

/// The system this editor runs on, as a [`DebuggerDecl`] names it.
pub fn system() -> &'static str {
    std::env::consts::OS
}

/// A program the machine must have for a debug adapter to work (a runtime such as `python3`),
/// which the editor runs before a session to see that it is there and recent enough.
/// Plugin API 1.16.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Requirement {
    /// The program, a name with no path.
    pub command: String,
    /// The arguments that make it print its version (`["--version"]`).
    #[serde(default)]
    pub args: Vec<String>,
    /// The version it must print, as `>=major.minor` (or with a patch). Left out, the command
    /// only has to run and succeed.
    #[serde(default)]
    pub expect: Option<String>,
    /// What to tell the user when it is missing or too old, in the plugin's words.
    #[serde(default)]
    pub message: String,
}

/// The adapter program for one platform: a file of the release, that the installer fetches
/// next to the manifest, checks against `sha256` and puts in the plugin's folder.
/// Plugin API 1.16.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AdapterAsset {
    /// The system and the processor, as `linux-x86_64` (see [`platform`]).
    pub platform: String,
    /// The file in the release, a name with no path.
    pub file: String,
    /// The SHA-256 of the file, in lower case hex.
    pub sha256: String,
}

/// The names of platforms an [`AdapterAsset`] is for.
pub mod platform {
    /// The systems, as `std::env::consts::OS` writes them.
    pub const SYSTEMS: [&str; 3] = ["linux", "macos", "windows"];
    /// The processors, as `std::env::consts::ARCH` writes them.
    pub const PROCESSORS: [&str; 2] = ["x86_64", "aarch64"];

    /// The platform this program runs on, as `linux-x86_64`.
    pub fn current() -> String {
        format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
    }

    /// Whether `name` is a platform a manifest may name: a known system, `-`, a known processor.
    pub fn is_known(name: &str) -> bool {
        name.split_once('-').is_some_and(|(system, processor)| {
            SYSTEMS.contains(&system) && PROCESSORS.contains(&processor)
        })
    }
}

/// A language a plugin adds: files with its extensions are highlighted by its tree-sitter
/// grammar, which is a module of WebAssembly (`tree-sitter build --wasm`, the same file a Zed
/// extension has) that runs inside the editor's sandbox, with the capture names of
/// `highlights` turned into colors by the theme. Plugin API 1.12.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct LanguageDecl {
    /// What a person calls the language.
    pub name: String,
    /// The grammar, a path in the plugin's folder.
    pub grammar: String,
    /// The name the grammar was generated with, which names its entry in the module
    /// (`tree_sitter_<name>`); the language's name in lower case when left out.
    #[serde(default)]
    pub grammar_name: String,
    /// The files it is for, as extensions without the dot. The editor's own languages come first.
    pub extensions: Vec<String>,
    /// How a line is commented, such as `//`; without one `ctrl+/` has nothing to put.
    #[serde(default)]
    pub comment: Option<String>,
    /// The tree-sitter query that names the parts to color (`@keyword`, `@string`, ...), as
    /// text.
    pub highlights: String,
    /// The tree-sitter query that says where another language is inside this one (plugin API
    /// 1.13): a pattern with `@injection.content` on the text and `(#set! injection.language
    /// "javascript")` for what it is, such as the text of a `<script>`. The language is one the
    /// editor has by name or extension (its own, or another plugin's that is on); without one the
    /// text keeps this language's colors.
    #[serde(default)]
    pub injections: String,
}

impl LanguageDecl {
    /// The name the module's entry has: `grammar_name`, or the language's name in lower case with
    /// anything but letters and digits as `_`.
    pub fn entry_name(&self) -> String {
        match self.grammar_name.is_empty() {
            false => self.grammar_name.clone(),
            true => self
                .name
                .chars()
                .map(|c| match c.is_ascii_alphanumeric() {
                    true => c.to_ascii_lowercase(),
                    false => '_',
                })
                .collect(),
        }
    }
}

fn has_view_by_default() -> bool {
    true
}

impl Manifest {
    /// The file the plugin is installed with and that its hash is of: its module, or the grammar
    /// of a plugin that is only a language.
    pub fn module_file(&self) -> &str {
        match (self.wasm.is_empty(), &self.language) {
            (true, Some(language)) => &language.grammar,
            _ => &self.wasm,
        }
    }

    /// What a person calls the plugin.
    pub fn display_name(&self) -> &str {
        match self.name.is_empty() {
            true => &self.id,
            false => &self.name,
        }
    }
}
