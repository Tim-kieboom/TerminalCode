//! A debug session that a plugin is the debugger of (plugin API 1.16; see "Debuggers from
//! plugins" in `docs/design.md`). The plugin only describes the adapter and gives settings; the
//! editor takes every step and keeps the session, the breakpoints and the pane:
//!
//! 1. the machine has what the manifest `requires` (checked on a thread);
//! 2. the plugin is asked what to build ([`ToPlugin::DebugPrepare`]);
//! 3. the build, if there is one, runs in the terminal tab where the user watches it, and a
//!    build that fails ends the session before an adapter starts;
//! 4. the plugin is asked for the settings ([`ToPlugin::DebugLaunch`]), which are kept to the
//!    keys its manifest lists;
//! 5. the adapter the manifest describes is started with them, as for any session.
//!
//! The plugin keeps nothing between the steps: what it needs it hands over as `state`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::App;
use super::debug::{Adapter, PLUGIN_CONFIG};
use super::run::tab_wake;
use crate::dap::Client;
use crate::event::Event;
use crate::launch::{ConfigId, RunConfig};
use crate::plugin_api::{Capability, ToPlugin};
use crate::plugins::BuildCommand;
use crate::plugins::debugger::Settings;
use crate::plugins::install::{ADAPTER_DIR, marker};
use crate::plugins::manifest::Installed;
use crate::plugins::requires;
use crate::pty::{Feeder, Session};

/// How long the plugin has to answer one of the two calls.
const PATIENCE: Duration = Duration::from_secs(30);
/// How often a build is looked at to see whether it ended or was stopped.
const BUILD_POLL: Duration = Duration::from_millis(20);

/// How the build a debugger asked for ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepOutcome {
    Done,
    /// It ended with this code (`None`: it was stopped by a signal).
    Failed(Option<i32>),
    NotStarted(String),
    /// The user stopped the session while it went on.
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// The runtimes the manifest names are being looked for.
    Requires,
    /// The plugin was asked what to build.
    Preparing,
    Building,
    /// The plugin was asked for the settings.
    Launching,
}

/// A session that is being started.
pub(super) struct Starting {
    plugin: Box<str>,
    request: u64,
    stage: Stage,
    since: Instant,
    /// What the plugin handed over with its build, to give back.
    state: String,
    /// The program and arguments of the adapter, whole.
    adapter: (String, Vec<String>),
    /// The id and the title of the terminal tab of the session.
    config: Option<RunConfig>,
    feeder: Option<Feeder>,
    cancel: Arc<AtomicBool>,
}

impl App {
    /// The running plugin that is the debugger of the file in front, if one. Two that claim
    /// the same kind of file are told, not chosen between.
    pub(super) fn debugger_for_active_file(&self) -> Result<Option<Box<str>>, String> {
        let path = self.state.editor().buffer().path().map(Path::to_owned);
        let Some(extension) = path
            .as_deref()
            .and_then(Path::extension)
            .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        else {
            return Ok(None);
        };
        let mut found: Vec<Box<str>> = self
            .plugins
            .manager
            .running_ids()
            .filter(|id| {
                self.plugins.manager.installed(id).is_some_and(|installed| {
                    installed.capabilities.contains(&Capability::DebugAdapter)
                        && installed
                            .manifest
                            .debugger
                            .as_ref()
                            .is_some_and(|debugger| {
                                debugger
                                    .extensions
                                    .iter()
                                    .any(|kind| kind.eq_ignore_ascii_case(&extension))
                            })
                })
            })
            .collect();
        found.sort();
        match found.len() {
            0 => Ok(None),
            1 => Ok(found.pop()),
            _ => Err(format!(
                "more than one plugin debugs .{extension} files ({}): turn one of them off",
                found.join(", ")
            )),
        }
    }

    /// The Debug key, for a file that a plugin is the debugger of.
    pub(super) fn start_plugin_session(&mut self, plugin: &str) {
        let Some(installed) = self.plugins.manager.installed(plugin).cloned() else {
            return;
        };
        let Some(debugger) = installed.manifest.debugger.clone() else {
            return;
        };
        if !self.folder_is_trusted() {
            self.plugin_needs_trust(plugin);
            self.state
                .notify("debugging runs code of the project: trust the folder, then start again");
            return;
        }
        let adapter = match adapter_command(&installed) {
            Ok(adapter) => adapter,
            Err(why) => {
                self.state.notify_error(format!("{plugin}: {why}"));
                return;
            }
        };
        let report = self.save_all_reporting();
        if !report.failed.is_empty() || !report.changed_on_disk.is_empty() {
            self.state
                .notify_error("not debugging: some files could not be saved");
            return;
        }
        let Some(events) = self.background.sender() else {
            self.state
                .notify_error("debugging needs the event loop, which is not running");
            return;
        };
        self.debug.requests += 1;
        let request = self.debug.requests;
        self.debug.starting = Some(Starting {
            plugin: plugin.into(),
            request,
            stage: Stage::Requires,
            since: Instant::now(),
            state: String::new(),
            adapter,
            config: None,
            feeder: None,
            cancel: Arc::new(AtomicBool::new(false)),
        });
        self.state
            .notify(format!("{plugin}: starting the debugger"));
        let requirements = debugger.requires;
        thread::spawn(move || {
            let result = requires::check_all(&requirements);
            let _ = events.blocking_send(Event::DebuggerChecked { request, result });
        });
    }

    /// What the machine has was looked at: the plugin is asked what to build, or the session
    /// ends with what is missing.
    pub(super) fn debugger_checked(&mut self, request: u64, result: Result<(), String>) {
        if !self.starting_at(request, Stage::Requires) {
            return;
        }
        if let Err(why) = result {
            self.fail_starting(&why);
            return;
        }
        let Some(starting) = &mut self.debug.starting else {
            return;
        };
        starting.stage = Stage::Preparing;
        starting.since = Instant::now();
        let plugin = starting.plugin.clone();
        let file = self.relative_active_file();
        self.send_to_plugin(&plugin, ToPlugin::DebugPrepare { request, file });
    }

    /// The plugin said what to build (the answer to the first call).
    pub(super) fn plugin_debug_built(
        &mut self,
        plugin: &str,
        request: u64,
        build: Option<BuildCommand>,
        state: String,
    ) {
        if !self.starting_at(request, Stage::Preparing) || !self.starting_is(plugin) {
            return;
        }
        if let Some(starting) = &mut self.debug.starting {
            starting.state = state;
        }
        if !self.put_tab_of_session(plugin) {
            return;
        }
        match build {
            None => self.ask_for_settings(),
            Some(build) => self.start_step(build),
        }
    }

    /// Makes the terminal tab of the session (the one the build is written in, and the program
    /// is started in), and keeps what writes to it.
    fn put_tab_of_session(&mut self, plugin: &str) -> bool {
        let Some(events) = self.background.sender() else {
            self.fail_starting("the event loop is not running");
            return false;
        };
        let config = RunConfig::built_program(
            ConfigId::from(format!("{PLUGIN_CONFIG}{plugin}").as_str()),
            format!("{plugin}: debug"),
            plugin.to_owned(),
            Vec::new(),
            std::collections::BTreeMap::new(),
            None,
        );
        let (rows, columns) = self.terminal_dimensions();
        let (session, feeder) = Session::detached(rows, columns, tab_wake(&events));
        if !self.place_run_tab(&config, session) {
            self.fail_starting("there is no terminal tab for it (the editor says why)");
            return false;
        }
        if let Some(starting) = &mut self.debug.starting {
            starting.config = Some(config);
            starting.feeder = Some(feeder);
        }
        true
    }

    /// Runs the build the plugin asked for, writing to the tab.
    fn start_step(&mut self, build: BuildCommand) {
        let Some(events) = self.background.sender() else {
            self.fail_starting("the event loop is not running");
            return;
        };
        let Some(starting) = &mut self.debug.starting else {
            return;
        };
        starting.stage = Stage::Building;
        let Some(feeder) = starting.feeder.clone() else {
            return;
        };
        let request = starting.request;
        let cancel = Arc::clone(&starting.cancel);
        let shown = shown(&build);
        feeder.text(format!("[{shown}]\n").as_bytes());
        thread::spawn(move || {
            let outcome = run_step(&build, &feeder, &cancel);
            let _ = events.blocking_send(Event::DebuggerBuilt { request, outcome });
        });
    }

    /// The build is over: the plugin is asked for the settings, or the session ends there.
    pub(super) fn debugger_built(&mut self, request: u64, outcome: StepOutcome) {
        if !self.starting_at(request, Stage::Building) {
            return;
        }
        let said = match outcome {
            StepOutcome::Done => {
                self.ask_for_settings();
                return;
            }
            StepOutcome::Cancelled => return,
            StepOutcome::Failed(Some(code)) => {
                format!("the build failed: it ended with code {code}")
            }
            StepOutcome::Failed(None) => "the build failed: it was stopped".to_owned(),
            StepOutcome::NotStarted(why) => format!("the build could not be started: {why}"),
        };
        self.fail_starting(&said);
    }

    /// The second call: the program is ready, what are the settings of the adapter?
    fn ask_for_settings(&mut self) {
        let Some(starting) = &mut self.debug.starting else {
            return;
        };
        starting.stage = Stage::Launching;
        starting.since = Instant::now();
        let (plugin, request, state) = (
            starting.plugin.clone(),
            starting.request,
            starting.state.clone(),
        );
        self.send_to_plugin(&plugin, ToPlugin::DebugLaunch { request, state });
    }

    /// The plugin gave the settings (kept to the keys its manifest lists): the adapter starts.
    pub(super) fn plugin_debug_settings(&mut self, plugin: &str, request: u64, settings: Settings) {
        if !self.starting_at(request, Stage::Launching) || !self.starting_is(plugin) {
            return;
        }
        let Some(starting) = self.debug.starting.take() else {
            return;
        };
        let (Some(config), Some(feeder)) = (starting.config, starting.feeder) else {
            return;
        };
        if !settings.dropped.is_empty() {
            self.state.notify_error(format!(
                "{plugin} asked for settings its manifest does not list, and they were dropped: {}",
                settings.dropped.join(", ")
            ));
        }
        let (program, args) = starting.adapter;
        let adapter: Adapter = match self.debug.adapter.clone() {
            Some(adapter) => adapter,
            None => Arc::new(move |wake| Client::spawn(&program, &args, wake)),
        };
        self.begin_session(
            config.id(),
            adapter,
            plugin,
            Ok(Value::Object(settings.kept)),
            feeder,
        );
    }

    /// The plugin cannot start a session (the answer to either call).
    pub(super) fn plugin_debug_failed_to_start(
        &mut self,
        plugin: &str,
        request: u64,
        message: &str,
    ) {
        match self.debug.starting.as_ref() {
            Some(starting) if starting.request == request && &*starting.plugin == plugin => {
                self.fail_starting(message);
            }
            _ => self
                .state
                .notify_error(format!("debugger {plugin}: {message}")),
        }
    }

    /// The Stop key while a session is starting: the build is killed and nothing goes on.
    pub(super) fn stop_starting(&mut self) -> bool {
        let Some(starting) = self.debug.starting.take() else {
            return false;
        };
        starting.cancel.store(true, Ordering::SeqCst);
        if let Some(feeder) = &starting.feeder {
            feeder.text(b"\n[stopped]\n");
            feeder.finish(1);
        }
        self.state.notify("the debug session was stopped");
        self.needs_redraw = true;
        true
    }

    /// Whether a session is being started.
    pub(super) fn debug_starting(&self) -> bool {
        self.debug.starting.is_some()
    }

    /// Gives up on a plugin that does not answer a call.
    pub(super) fn debug_starting_stale(&mut self) {
        let late = self.debug.starting.as_ref().is_some_and(|starting| {
            matches!(starting.stage, Stage::Preparing | Stage::Launching)
                && starting.since.elapsed() > PATIENCE
        });
        if late {
            let plugin = self
                .debug
                .starting
                .as_ref()
                .map(|starting| starting.plugin.clone())
                .unwrap_or_default();
            self.fail_starting(&format!("{plugin} did not answer"));
        }
    }

    fn starting_at(&self, request: u64, stage: Stage) -> bool {
        self.debug
            .starting
            .as_ref()
            .is_some_and(|starting| starting.request == request && starting.stage == stage)
    }

    fn starting_is(&self, plugin: &str) -> bool {
        self.debug
            .starting
            .as_ref()
            .is_some_and(|starting| &*starting.plugin == plugin)
    }

    /// The session ends before an adapter started: the tab (if it has one) and a notification
    /// say why.
    fn fail_starting(&mut self, why: &str) {
        let Some(starting) = self.debug.starting.take() else {
            return;
        };
        starting.cancel.store(true, Ordering::SeqCst);
        if let Some(feeder) = &starting.feeder {
            feeder.text(format!("\n[{why}]\n").as_bytes());
            feeder.finish(1);
        }
        self.state
            .notify_error(format!("{}: {why}", starting.plugin));
        self.needs_redraw = true;
    }

    /// The file in front as a path from the root of the project with `/`; empty for a buffer
    /// with no file, or one that is outside the project.
    fn relative_active_file(&self) -> String {
        let root = self.project_root();
        self.state
            .editor()
            .buffer()
            .path()
            .and_then(|path| path.strip_prefix(&root).ok())
            .map(|path| {
                path.components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .unwrap_or_default()
    }
}

/// The adapter of `installed` as a program and arguments. One the installer downloaded is in the
/// plugin's folder and is checked against the hash it was installed with, so a file replaced
/// since is not run; any other is looked up by name on the `PATH` when it starts.
fn adapter_command(installed: &Installed) -> Result<(String, Vec<String>), String> {
    let debugger = installed
        .manifest
        .debugger
        .as_ref()
        .ok_or("it has no debugger")?;
    let Some((program, args)) = debugger.command.split_first() else {
        return Err("its debugger has no command".to_owned());
    };
    if debugger.assets.is_empty() {
        return Ok((program.clone(), args.to_vec()));
    }
    let path: PathBuf = installed.dir.join(ADAPTER_DIR).join(program);
    let Some(installed_hash) = marker(&installed.dir).and_then(|marker| marker.adapter_sha256)
    else {
        return Err(
            "its debugger was not installed by the plugin manager: install it again".to_owned(),
        );
    };
    let bytes = std::fs::read(&path)
        .map_err(|error| format!("its debugger ({}) cannot be read: {error}", path.display()))?;
    let found = crate::plugins::install::hex(&Sha256::digest(&bytes));
    if found != installed_hash {
        return Err(format!(
            "its debugger ({}) is not the file that was installed, so it is not run: install the plugin again",
            path.display()
        ));
    }
    Ok((path.display().to_string(), args.to_vec()))
}

/// The command as the user reads it in the tab.
fn shown(build: &BuildCommand) -> String {
    let mut text = build.program.clone();
    for arg in &build.args {
        text.push(' ');
        text.push_str(arg);
    }
    text
}

/// Runs the build, writing what it says (both streams) to the tab, and tells how it ended. It
/// is killed when `cancel` is set.
fn run_step(build: &BuildCommand, feeder: &Feeder, cancel: &AtomicBool) -> StepOutcome {
    let started = Command::new(&build.program)
        .args(&build.args)
        .current_dir(&build.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match started {
        Ok(child) => child,
        Err(error) => return StepOutcome::NotStarted(error.to_string()),
    };
    let readers: Vec<_> = [
        child
            .stdout
            .take()
            .map(|pipe| pipe_to(pipe, feeder.clone())),
        child
            .stderr
            .take()
            .map(|pipe| pipe_to(pipe, feeder.clone())),
    ]
    .into_iter()
    .flatten()
    .collect();
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => thread::sleep(BUILD_POLL),
            Err(_) => break None,
        }
    };
    for reader in readers {
        let _ = reader.join();
    }
    match status {
        None => StepOutcome::Cancelled,
        Some(status) if status.success() => StepOutcome::Done,
        Some(status) => StepOutcome::Failed(status.code()),
    }
}

fn pipe_to(mut pipe: impl Read + Send + 'static, feeder: Feeder) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        while let Ok(read) = pipe.read(&mut buffer) {
            if read == 0 {
                break;
            }
            feeder.text(&buffer[..read]);
        }
    })
}

#[cfg(test)]
mod tests;
