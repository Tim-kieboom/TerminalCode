//! Finding the plugins the user has and judging their manifests: each plugin is
//! a folder in the plugins folder with a `manifest.toml` and the module it names.

use std::fs;
use std::path::{Component, Path, PathBuf};

use thiserror::Error;

use crate::plugin_api::{
    Abi, AbiError, CLIENT_ADDR, Capability, DebuggerDecl, LanguageDecl, Manifest, RunPattern,
    Transport, parse_all, platform,
};

/// The manifest's name in a plugin's folder.
pub(crate) const MANIFEST_FILE: &str = "manifest.toml";

/// The largest module the editor will read, in bytes.
const MAX_MODULE: u64 = 32 * 1024 * 1024;

/// Why a plugin cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum ManifestError {
    #[error("the manifest cannot be read: {0}")]
    Unreadable(String),
    #[error("the manifest is not valid: {0}")]
    Invalid(String),
    #[error("its id `{id}` is not the name of its folder, `{folder}`")]
    IdIsNotTheFolder { id: String, folder: String },
    #[error("`{0}` is not an id: use lower case letters, digits, `-` and `_`")]
    BadId(String),
    #[error("its module `{0}` is not a file inside its folder")]
    BadModulePath(String),
    #[error("it has no module (`wasm`) and no `[language]`: there is nothing to run or to add")]
    NothingInIt,
    #[error("it has a module and a `[language]`: a language is a plugin of its own, with no code")]
    LanguageAndModule,
    #[error("its `[language]` is not good: {0}")]
    BadLanguage(String),
    #[error(transparent)]
    Abi(#[from] AbiError),
    #[error("it needs TerminalCode {required} or later, and this is {have}")]
    NeedsNewerEditor { required: String, have: String },
    #[error("it asks for a capability this version does not have: `{0}`")]
    UnknownCapability(String),
    #[error("it has two actions called `{0}`")]
    DuplicateAction(String),
    #[error("`{0}` is not an action id: no `:` and not empty")]
    BadActionId(String),
    #[error("`{0}` is not a file type: an extension without the dot, such as `md`")]
    BadFileType(String),
    #[error("it asks for `process.run` and lists no command in `run`")]
    RunWithoutCommands,
    #[error("it lists commands in `run` without asking for `process.run`")]
    CommandsWithoutCapability,
    #[error("`{pattern}` in `run` is not a command pattern: {reason}")]
    BadRunPattern { pattern: String, reason: String },
    #[error("it asks for `debug.adapter` and has no `[debugger]`")]
    DebuggerWithoutDescription,
    #[error("it has a `[debugger]` without asking for `debug.adapter`")]
    DebuggerWithoutCapability,
    #[error("its `[debugger]` needs a module (`wasm`): the module says how to start a program")]
    DebuggerWithoutModule,
    #[error("its `[debugger]` is not good: {0}")]
    BadDebugger(String),
    #[error("its module cannot be read: {0}")]
    ModuleUnreadable(String),
    #[error("its module is not the one that was installed, so it is not run: {0}")]
    ModuleChanged(String),
}

/// A plugin that is in the plugins folder and whose manifest is good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Installed {
    pub dir: PathBuf,
    pub manifest: Manifest,
    /// What it needs to be allowed to do, each once, in the order of
    /// [`Capability::ALL`].
    pub capabilities: Vec<Capability>,
    /// The commands it may run (`process.run`), as the manifest lists them.
    pub run: Vec<RunPattern>,
    /// The module, for a plugin that is part of the editor (see `bundled.rs`): it has no folder
    /// to read it from.
    pub bundled: Option<&'static [u8]>,
}

impl Installed {
    /// The plugin's id.
    pub(crate) fn id(&self) -> &str {
        &self.manifest.id
    }

    /// The tags of its manifest that this editor knows.
    pub(crate) fn known_tags(&self) -> Vec<super::tags::Tag> {
        super::tags::known(&self.manifest.tags)
    }

    /// The module: the editor's own for a bundled plugin, else read from the plugin's folder.
    pub(crate) fn module(&self) -> Result<Vec<u8>, ManifestError> {
        if let Some(module) = self.bundled {
            return Ok(module.to_vec());
        }
        let path = self.dir.join(self.manifest.module_file());
        let unreadable = |error: std::io::Error| ManifestError::ModuleUnreadable(error.to_string());
        let size = fs::metadata(&path).map_err(unreadable)?.len();
        if size > MAX_MODULE {
            return Err(ManifestError::ModuleUnreadable(format!(
                "{size} bytes, more than the {MAX_MODULE} allowed"
            )));
        }
        let module = fs::read(&path).map_err(unreadable)?;
        super::trust::verify_module(&self.dir, &module)
            .map_err(|error| ManifestError::ModuleChanged(error.to_string()))?;
        Ok(module)
    }
}

/// What the editor is, for judging what a manifest requires of it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Host<'a> {
    pub abi: Abi,
    pub version: &'a str,
}

impl Host<'_> {
    /// This editor.
    pub(crate) const THIS: Host<'static> = Host {
        abi: Abi::CURRENT,
        version: env!("CARGO_PKG_VERSION"),
    };
}

/// What was found in one folder of the plugins folder.
pub(crate) type Found = Result<Installed, (String, ManifestError)>;

/// Every folder in `plugins_dir` that has the file of a manifest, good or not,
/// in the order of the folder names. A missing plugins folder has none.
pub(crate) fn scan(plugins_dir: &Path, host: Host<'_>) -> Vec<Found> {
    let Ok(entries) = fs::read_dir(plugins_dir) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && path.join(MANIFEST_FILE).is_file())
        // A folder whose name starts with a dot is the installer's workshop.
        .filter(|path| {
            !path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.'))
        })
        .collect();
    folders.sort();
    folders
        .into_iter()
        .map(|dir| {
            let folder = dir
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            read(&dir, host).map_err(|error| (folder, error))
        })
        .collect()
}

/// The plugin in `dir`: its manifest read and judged.
pub(crate) fn read(dir: &Path, host: Host<'_>) -> Result<Installed, ManifestError> {
    let text = fs::read_to_string(dir.join(MANIFEST_FILE))
        .map_err(|error| ManifestError::Unreadable(error.to_string()))?;
    read_text(&text, dir, host, None)
}

/// A plugin that is part of the editor: its manifest judged as one in a folder called as it is,
/// and its module the editor's own.
pub(crate) fn read_bundled(
    manifest: &str,
    module: &'static [u8],
    plugins_dir: &Path,
    host: Host<'_>,
) -> Result<Installed, ManifestError> {
    let id = toml::from_str::<Manifest>(manifest)
        .map_err(|error| ManifestError::Invalid(error.to_string()))?
        .id;
    read_text(manifest, &plugins_dir.join(id), host, Some(module))
}

fn read_text(
    text: &str,
    dir: &Path,
    host: Host<'_>,
    bundled: Option<&'static [u8]>,
) -> Result<Installed, ManifestError> {
    let mut manifest: Manifest =
        toml::from_str(text).map_err(|error| ManifestError::Invalid(error.to_string()))?;
    // A language has no code, so no pane to place.
    if manifest.wasm.is_empty() && manifest.language.is_some() {
        manifest.view = false;
    }
    let capabilities = judge(&manifest, dir, host)?;
    let run = judge_run(&manifest, &capabilities)?;
    judge_debugger(&manifest, &capabilities)?;
    Ok(Installed {
        dir: dir.to_path_buf(),
        manifest,
        capabilities,
        run,
        bundled,
    })
}

/// Whether the editor can run the plugin the manifest describes; the
/// capabilities it asks for when it can.
fn judge(
    manifest: &Manifest,
    dir: &Path,
    host: Host<'_>,
) -> Result<Vec<Capability>, ManifestError> {
    let folder = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !is_id(&manifest.id) {
        return Err(ManifestError::BadId(manifest.id.clone()));
    }
    if manifest.id != folder {
        return Err(ManifestError::IdIsNotTheFolder {
            id: manifest.id.clone(),
            folder,
        });
    }
    match (manifest.wasm.is_empty(), &manifest.language) {
        (true, None) => return Err(ManifestError::NothingInIt),
        (false, Some(_)) => return Err(ManifestError::LanguageAndModule),
        (_, language) => {
            if let Some(language) = language {
                judge_language(language)?;
            }
        }
    }
    if !inside_folder(manifest.module_file()) {
        return Err(ManifestError::BadModulePath(
            manifest.module_file().to_owned(),
        ));
    }
    let abi: Abi = manifest.abi.parse()?;
    host.abi.check(abi)?;
    if let Some(required) = &manifest.requires
        && !at_least(host.version, required)?
    {
        return Err(ManifestError::NeedsNewerEditor {
            required: required.clone(),
            have: host.version.to_owned(),
        });
    }
    let mut asked = Vec::new();
    for name in &manifest.capabilities {
        let capability = Capability::parse(name)
            .ok_or_else(|| ManifestError::UnknownCapability(name.clone()))?;
        if !asked.contains(&capability) {
            asked.push(capability);
        }
    }
    asked.sort_by_key(|capability| Capability::ALL.iter().position(|known| known == capability));
    let mut seen: Vec<&str> = Vec::new();
    for action in &manifest.actions {
        if action.id.is_empty() || action.id.contains(':') {
            return Err(ManifestError::BadActionId(action.id.clone()));
        }
        if seen.contains(&action.id.as_str()) {
            return Err(ManifestError::DuplicateAction(action.id.clone()));
        }
        seen.push(&action.id);
    }
    for kind in &manifest.file_types {
        let good = !kind.is_empty()
            && kind
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '+');
        if !good {
            return Err(ManifestError::BadFileType(kind.clone()));
        }
    }
    Ok(asked)
}

/// Whether the language a plugin adds is one the editor can set up: it has a name, files and a
/// query, and its grammar is a `.wasm` file whose entry has a name a C function can have.
fn judge_language(language: &LanguageDecl) -> Result<(), ManifestError> {
    let bad = |reason: &str| Err(ManifestError::BadLanguage(reason.to_owned()));
    if language.name.trim().is_empty() {
        return bad("it has no name");
    }
    if !language.grammar.ends_with(".wasm") {
        return bad("the grammar is a `.wasm` file, built with `tree-sitter build --wasm`");
    }
    if language.extensions.is_empty() {
        return bad("it names no extensions, so no file would be highlighted");
    }
    for kind in &language.extensions {
        let good = !kind.is_empty()
            && kind
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '+');
        if !good {
            return Err(ManifestError::BadFileType(kind.clone()));
        }
    }
    let entry = language.entry_name();
    if entry.is_empty() || !entry.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return bad("the grammar name is letters, digits and `_`");
    }
    if language.highlights.trim().is_empty() {
        return bad("it has no highlight query");
    }
    if language
        .comment
        .as_ref()
        .is_some_and(|marker| marker.is_empty() || marker.contains('\n'))
    {
        return bad("the comment is a marker on one line, such as `//`");
    }
    Ok(())
}

/// The commands a manifest lists, which only a plugin that asks for `process.run` may
/// (and it must list some: a capability that allows nothing would only mislead the user).
fn judge_run(
    manifest: &Manifest,
    capabilities: &[Capability],
) -> Result<Vec<RunPattern>, ManifestError> {
    let asks = capabilities.contains(&Capability::ProcessRun);
    match (asks, manifest.run.is_empty()) {
        (true, true) => return Err(ManifestError::RunWithoutCommands),
        (false, false) => return Err(ManifestError::CommandsWithoutCapability),
        (false, true) => return Ok(Vec::new()),
        (true, false) => {}
    }
    for text in &manifest.run {
        if let Err(error) = RunPattern::parse(text) {
            return Err(ManifestError::BadRunPattern {
                pattern: text.clone(),
                reason: error.to_string(),
            });
        }
    }
    parse_all(&manifest.run).map_err(|error| ManifestError::Invalid(error.to_string()))
}

/// The debug adapter a manifest describes: only a plugin that asks for `debug.adapter` has one
/// (and it must, so the question to the user is never about a capability that does nothing),
/// and it must say what the editor needs to start it and to keep what a plugin gives it in line.
fn judge_debugger(manifest: &Manifest, capabilities: &[Capability]) -> Result<(), ManifestError> {
    let asks = capabilities.contains(&Capability::DebugAdapter);
    let Some(debugger) = &manifest.debugger else {
        return match asks {
            true => Err(ManifestError::DebuggerWithoutDescription),
            false => Ok(()),
        };
    };
    if !asks {
        return Err(ManifestError::DebuggerWithoutCapability);
    }
    if manifest.wasm.is_empty() {
        return Err(ManifestError::DebuggerWithoutModule);
    }
    check_debugger(debugger).map_err(ManifestError::BadDebugger)
}

/// Whether `command` can be the adapter: a program name (no path) and its arguments, with the
/// address of a socket adapter in one of them and nowhere else. `what` names it in the reasons.
fn check_command(command: &[String], transport: Transport, what: &str) -> Result<(), String> {
    let Some(program) = command.first() else {
        return Err(format!(
            "{what} is empty: it is the adapter and its arguments"
        ));
    };
    if !is_program(program) {
        return Err(format!(
            "{what}: `{program}` is not a program name: a name with no path, such as `lldb-dap`"
        ));
    }
    if command.iter().any(String::is_empty) {
        return Err(format!("{what} has an empty word"));
    }
    // A socket adapter is told where to dial, and nothing else is: a placeholder with nothing to
    // fill it would be passed to the adapter as it is.
    let addresses = command
        .iter()
        .skip(1)
        .filter(|word| word.contains(CLIENT_ADDR))
        .count();
    match (transport, addresses) {
        (Transport::Socket, 0) => {
            return Err(format!(
                "{what}: a debugger that connects over a socket needs `{CLIENT_ADDR}` in its command, in the place of the address it dials"
            ));
        }
        (Transport::Socket, 1) | (Transport::Stdio, 0) => {}
        (Transport::Socket, _) => {
            return Err(format!(
                "{what}: `{CLIENT_ADDR}` is in the command more than once"
            ));
        }
        (Transport::Stdio, _) => {
            return Err(format!(
                "{what}: `{CLIENT_ADDR}` is in the command of a debugger that talks over its standard streams: it would be passed as it is (`transport = \"socket\"`)"
            ));
        }
    }
    if command[0].contains(CLIENT_ADDR) {
        return Err(format!(
            "{what}: `{CLIENT_ADDR}` is an argument, not the program"
        ));
    }
    Ok(())
}

fn check_debugger(debugger: &DebuggerDecl) -> Result<(), String> {
    if debugger.extensions.is_empty() {
        return Err("it names no extensions, so no file would be debugged with it".to_owned());
    }
    for kind in &debugger.extensions {
        if !is_extension(kind) {
            return Err(format!(
                "`{kind}` is not a file type: an extension without the dot"
            ));
        }
    }
    check_command(&debugger.command, debugger.transport, "`command`")?;
    for (system, decl) in [
        ("linux", &debugger.linux),
        ("macos", &debugger.macos),
        ("windows", &debugger.windows),
    ] {
        if let Some(command) = decl.as_ref().and_then(|decl| decl.command.as_ref()) {
            check_command(
                command,
                debugger.transport,
                &format!("`[debugger.{system}]` `command`"),
            )?;
        }
    }
    if debugger.launch_keys.is_empty() {
        return Err(
            "`launch_keys` is empty: the plugin could give the adapter no settings".to_owned(),
        );
    }
    let mut seen: Vec<&str> = Vec::new();
    for key in &debugger.launch_keys {
        let good = !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !good {
            return Err(format!(
                "`{key}` is not a key of the launch settings: letters, digits and `_`"
            ));
        }
        if seen.contains(&key.as_str()) {
            return Err(format!("`{key}` is in `launch_keys` twice"));
        }
        seen.push(key);
    }
    for requirement in debugger.all_requires() {
        if !is_program(&requirement.command) {
            return Err(format!(
                "`{}` in `requires` is not a program name: a name with no path",
                requirement.command
            ));
        }
        if let Some(expect) = &requirement.expect {
            expected_version(expect)?;
        }
    }
    let mut platforms: Vec<&str> = Vec::new();
    for asset in &debugger.assets {
        if !platform::is_known(&asset.platform) {
            return Err(format!(
                "`{}` is not a platform: a system ({}) and a processor ({}), such as `linux-x86_64`",
                asset.platform,
                platform::SYSTEMS.join(", "),
                platform::PROCESSORS.join(", ")
            ));
        }
        if platforms.contains(&asset.platform.as_str()) {
            return Err(format!("`{}` has two assets", asset.platform));
        }
        platforms.push(&asset.platform);
        if !is_file_name(&asset.file) {
            return Err(format!(
                "`{}` is not a file of the release: a name with no path",
                asset.file
            ));
        }
        if !is_sha256(&asset.sha256) {
            return Err(format!(
                "the sha256 of `{}` is 64 digits of lower case hex",
                asset.file
            ));
        }
    }
    Ok(())
}

/// The version a program has to print, from `>=` and a version (`>=3.8`, `>=1.21.0`): the
/// oldest one, as `[major, minor, patch]`.
pub(crate) fn expected_version(text: &str) -> Result<[u64; 3], String> {
    let bad =
        || format!("`{text}` is not a version to expect: `>=` and a version, such as `>=3.8`");
    let version = text.trim().strip_prefix(">=").ok_or_else(bad)?.trim();
    let mut parts = [0u64; 3];
    for (index, part) in version.split('.').enumerate() {
        let slot = parts.get_mut(index).ok_or_else(bad)?;
        *slot = part.parse().map_err(|_| bad())?;
    }
    Ok(parts)
}

/// A file type: an extension without the dot.
fn is_extension(kind: &str) -> bool {
    !kind.is_empty()
        && kind
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '+')
}

/// A program looked up by name: no path, so a manifest cannot point at `/bin/sh` or `../x`.
fn is_program(name: &str) -> bool {
    is_file_name(name)
}

/// A name of one file: no folder, not hidden, nothing that is a way out.
fn is_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Lower case letters, digits, `-` and `_`, starting with a letter or digit.
pub(super) fn is_id(id: &str) -> bool {
    let mut chars = id.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// A relative path with no way out of the folder it is in.
pub(super) fn inside_folder(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

/// Whether version `candidate` is later than `than`; `false` when either is not a
/// version.
pub(crate) fn is_newer(candidate: &str, than: &str) -> bool {
    matches!(at_least(than, candidate), Ok(false))
}

/// Whether version `have` is `required` or later; both are `major.minor.patch`
/// (the later parts may be left out).
pub(super) fn at_least(have: &str, required: &str) -> Result<bool, ManifestError> {
    let parse = |text: &str| -> Result<[u64; 3], ManifestError> {
        let invalid = || ManifestError::Invalid(format!("`{text}` is not a version such as 0.7.0"));
        let mut parts = [0; 3];
        let mut given = 0;
        for (slot, part) in parts.iter_mut().zip(text.split('.')) {
            *slot = part.parse().map_err(|_| invalid())?;
            given += 1;
        }
        if given == 0 || text.split('.').count() > 3 {
            return Err(invalid());
        }
        Ok(parts)
    };
    Ok(parse(have)? >= parse(required)?)
}
