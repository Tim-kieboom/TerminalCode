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

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::App;
use super::debug::{Adapter, PLUGIN_CONFIG};
use super::run::tab_wake;
use crate::dap::Client;
use crate::event::Event;
use crate::launch::{ConfigId, DebugEntry, RunConfig, What};
use crate::plugin_api::{
    Capability, DebugConfig, DebugTarget, Refusal, Requirement, RunStream, ToPlugin, Transport,
    system,
};
use crate::plugins::BuildCommand;
use crate::plugins::debugger::Settings;
use crate::plugins::exec::{self, Control, Sink, Spec};
use crate::plugins::install::{ADAPTER_DIR, marker};
use crate::plugins::manifest::Installed;
use crate::plugins::requires;
use crate::pty::{Feeder, Session};

/// The plugin that debugs what the Debug key starts, and the run configuration it is told of.
type Debugger = (Box<str>, Option<RunConfig>);

/// A program that a plugin built and asked to debug (the `Debug` message), for the debugger of its
/// language to run.
pub(super) struct Asked {
    /// The plugin that asked.
    pub plugin: Box<str>,
    pub request: u64,
    /// What the debugger is told of the run.
    pub config: DebugConfig,
}

/// How long the plugin has to answer one of the two calls.
const PATIENCE: Duration = Duration::from_secs(30);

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
    /// A file that is formatted when it is saved has not been written yet: the plugin is asked
    /// when it has, so that it (and the build) read what the user sees.
    Saving,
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
    /// How the adapter is spoken to.
    transport: Transport,
    /// The id and the title of the terminal tab of the session.
    config: Option<RunConfig>,
    /// The run configuration as the plugin is told of it, when the session is for one.
    described: Option<DebugConfig>,
    /// What `.trcode/launch.toml` says of how this file is debugged, if it says anything.
    entry: Option<DebugEntry>,
    /// The plugin that asked for the session with the `Debug` message, and its request: it is told
    /// whether the session started.
    asker: Option<(Box<str>, u64)>,
    feeder: Option<Feeder>,
    /// Stops the build that runs, and kills what it started.
    control: Arc<Control>,
}

impl App {
    /// The plugin that is the debugger of what the Debug key starts, and the run configuration
    /// it is told of. The file in front decides first: a plugin that debugs files of its kind is
    /// the one for a file of its kind (F5 in a `.py` file debugs it, whatever run configuration
    /// the project has). With none for the file, the configuration the user chose (the Run
    /// picker) decides, when it is a cargo target that a running plugin debugs (by the extension
    /// of its source file). The configuration is told to the plugin only when it is the one for
    /// the configuration's files too. Two plugins that claim the same kind of file are told, not
    /// chosen between.
    pub(super) fn debugger_for_start(&self) -> Result<Option<Debugger>, String> {
        let chosen =
            self.effective_config()
                .filter(|config| config.is_available())
                .and_then(|config| match config.what() {
                    What::Cargo(target) => target.source().extension().map(|extension| {
                        (config.clone(), extension.to_string_lossy().into_owned())
                    }),
                    _ => None,
                });
        // `.trcode/launch.toml` may name the plugin for this file, which also settles two plugins
        // that debug the same files.
        if let Some(id) = self
            .debug_entry_of_active_file()
            .and_then(|entry| entry.debugger)
        {
            let plugin = self.named_debugger(&id)?;
            let of_config = match &chosen {
                Some((_, extension)) => self.debugger_for_extension(extension).ok().flatten(),
                None => None,
            };
            let config = match of_config.as_ref() == Some(&plugin) {
                true => chosen.map(|(config, _)| config),
                false => None,
            };
            return Ok(Some((plugin, config)));
        }
        let for_config = match &chosen {
            Some((_, extension)) => self.debugger_for_extension(extension)?,
            None => None,
        };
        let path = self.state.editor().buffer().path().map(Path::to_owned);
        let for_file = match path.as_deref().and_then(Path::extension) {
            Some(extension) => self.debugger_for_extension(&extension.to_string_lossy())?,
            None => None,
        };
        Ok(match (for_file, for_config) {
            (Some(plugin), Some(other)) if plugin == other => {
                Some((plugin, chosen.map(|(config, _)| config)))
            }
            // What the Run key starts is no program of cargo (a command of the project's own, a
            // file to open): the program the file in front belongs to is what Debug is for.
            (Some(plugin), None) => {
                let program = self.cargo_program_of_file(&plugin);
                Some((plugin, program))
            }
            (Some(plugin), _) => Some((plugin, None)),
            (None, Some(plugin)) => Some((plugin, chosen.map(|(config, _)| config))),
            (None, None) => None,
        })
    }

    /// What `.trcode/launch.toml` says of how the file in front is debugged: its first `[[debug]]`
    /// entry that is for it.
    fn debug_entry_of_active_file(&self) -> Option<DebugEntry> {
        let file = self.relative_active_file();
        match file.is_empty() {
            true => None,
            false => self.runs.list.as_ref()?.debug_entry_for(&file).cloned(),
        }
    }

    /// The plugin a `[[debug]]` entry names, when it is a debugger that is turned on.
    fn named_debugger(&self, id: &str) -> Result<Box<str>, String> {
        let is_debugger = self.plugins.manager.is_running(id)
            && self.plugins.manager.installed(id).is_some_and(|installed| {
                installed.capabilities.contains(&Capability::DebugAdapter)
                    && installed.manifest.debugger.is_some()
            });
        match is_debugger {
            true => Ok(id.into()),
            false => Err(format!(
                ".trcode/launch.toml: the debug entry names `{id}`, which is not a debugger that is turned on (Plugins: Manage)"
            )),
        }
    }

    /// What Debug says when no plugin debugs what it would start: the kind of file it looked at,
    /// and where to find a debugger.
    pub(super) fn no_debugger_for_start(&self) -> String {
        let extension = self
            .effective_config()
            .filter(|config| config.is_available())
            .and_then(|config| match config.what() {
                What::Cargo(target) => target.source().extension(),
                _ => None,
            })
            .or_else(|| {
                self.state
                    .editor()
                    .buffer()
                    .path()
                    .and_then(|path| path.extension())
            })
            .map(|extension| extension.to_string_lossy().into_owned());
        match extension {
            Some(extension) => format!(
                "no debugger turned on for .{extension} files: install or turn one on in Plugins: Manage"
            ),
            None => {
                "nothing to debug: open a file, or choose a program with the Run picker".to_owned()
            }
        }
    }

    /// Which plugin the Debug key would hand the file in front to, for tests.
    #[cfg(test)]
    pub(crate) fn debugger_for_start_for_test(&self) -> Result<Option<(Box<str>, bool)>, String> {
        self.debugger_for_start()
            .map(|chosen| chosen.map(|(plugin, config)| (plugin, config.is_some())))
    }

    /// The program of cargo that the file in front is part of, when the Run picker has no program
    /// of cargo chosen: of the programs whose source `plugin` debugs, the one in the package (the
    /// nearest folder with a `Cargo.toml`) that has the file, or the only one the project has. The
    /// package's own binary (named like it) wins over its other binaries and its examples. `None`
    /// when that is more than one: the user chooses.
    fn cargo_program_of_file(&self, plugin: &str) -> Option<RunConfig> {
        let file = self.state.editor().buffer().path()?.to_owned();
        let list = self.runs.list.as_ref()?;
        let programs: Vec<(&RunConfig, &crate::launch::Target)> = list
            .iter()
            .filter(|config| config.is_available())
            .filter_map(|config| match config.what() {
                What::Cargo(target) => Some((config, target)),
                _ => None,
            })
            .filter(|(_, target)| {
                target
                    .source()
                    .extension()
                    .and_then(|extension| {
                        self.debugger_for_extension(&extension.to_string_lossy())
                            .ok()
                            .flatten()
                    })
                    .is_some_and(|found| &*found == plugin)
            })
            .collect();
        // The packages that have the file in their folder; the deepest is the one it is part of.
        let folder_of =
            |target: &crate::launch::Target| target.manifest().parent().map(Path::to_owned);
        let deepest = programs
            .iter()
            .filter_map(|(_, target)| folder_of(target))
            .filter(|folder| file.starts_with(folder))
            .max_by_key(|folder| folder.components().count());
        let in_package: Vec<&(&RunConfig, &crate::launch::Target)> = match &deepest {
            Some(deepest) => programs
                .iter()
                .filter(|(_, target)| folder_of(target).as_ref() == Some(deepest))
                .collect(),
            None => Vec::new(),
        };
        let chosen = match in_package.as_slice() {
            [only] => Some(only),
            [] => match programs.as_slice() {
                // The file is in no package that has a program: the project's only one.
                [only] => return Some(only.0.clone()),
                _ => None,
            },
            several => {
                // The package's own binary, when it has one of that name.
                let own: Vec<_> = several
                    .iter()
                    .filter(|(_, target)| {
                        target.id().kind().as_str() == "bin"
                            && target.id().name() == target.id().package()
                    })
                    .collect();
                match own.as_slice() {
                    [only] => Some(*only),
                    _ => None,
                }
            }
        };
        chosen.map(|(config, _)| (*config).clone())
    }

    /// The plugin Debug would use and the id of the run configuration it would be told of, for tests.
    #[cfg(test)]
    pub(crate) fn debug_program_for_start_for_test(&self) -> Option<(Box<str>, Option<String>)> {
        let (plugin, config) = self.debugger_for_start().ok()??;
        Some((plugin, config.map(|config| config.id().to_string())))
    }

    /// The running plugin that is the debugger of files ending in `extension`, if one.
    pub(super) fn debugger_for_extension(
        &self,
        extension: &str,
    ) -> Result<Option<Box<str>>, String> {
        let extension = extension.to_ascii_lowercase();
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
        // A plugin the user put in the plugins folder beats one that ships with the editor for
        // the same files: it is what they chose.
        let of_the_user = |id: &str| {
            self.plugins
                .manager
                .installed(id)
                .is_some_and(|installed| installed.bundled.is_none())
        };
        if found.iter().any(|id| of_the_user(id)) {
            found.retain(|id| of_the_user(id));
        }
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
    pub(super) fn start_plugin_session(&mut self, plugin: &str, config: Option<RunConfig>) {
        if let Err(why) = self.begin_plugin_session(plugin, config, None) {
            self.state.notify_error(why);
        }
    }

    /// Starts the session of `plugin` for a program another plugin built and asked to debug (the
    /// `Debug` message): the plugin that asked is told when the session is going, or why it is not.
    pub(super) fn start_asked_session(&mut self, plugin: &str, asked: Asked) {
        let who = asked.plugin.clone();
        let request = asked.request;
        if let Err(why) = self.begin_plugin_session(plugin, None, Some(asked)) {
            self.state.notify_error(why.as_str());
            self.tell_asker(Some((&who, request)), Err(&why));
        }
    }

    /// Tells the plugin that asked for a session whether it started.
    fn tell_asker(&self, asker: Option<(&str, u64)>, outcome: Result<(), &str>) {
        let Some((plugin, request)) = asker else {
            return;
        };
        let message = match outcome {
            Ok(()) => ToPlugin::Done { request },
            Err(detail) => ToPlugin::Refused {
                request,
                reason: Refusal::Failed {
                    detail: detail.to_owned(),
                },
            },
        };
        self.send_to_plugin(plugin, message);
    }

    /// The steps up to the first call; the error is what to tell the user.
    fn begin_plugin_session(
        &mut self,
        plugin: &str,
        config: Option<RunConfig>,
        asked: Option<Asked>,
    ) -> Result<(), String> {
        let installed = self
            .plugins
            .manager
            .installed(plugin)
            .cloned()
            .ok_or_else(|| format!("{plugin} is not installed"))?;
        let debugger = installed
            .manifest
            .debugger
            .clone()
            .ok_or_else(|| format!("{plugin} is not a debugger"))?;
        if !self.folder_is_trusted() {
            self.plugin_needs_trust(plugin);
            return Err(
                "debugging runs code of the project: trust the folder, then start again".to_owned(),
            );
        }
        let mut adapter = adapter_command(&installed).map_err(|why| format!("{plugin}: {why}"))?;
        let mut requirements = debugger.requires_on(system()).to_vec();
        // `TRCODE_DEBUG_ADAPTER` names the adapter of the debugger that ships with the editor, as it
        // did before that was a plugin (a program that is on the machine, not downloaded).
        let replacement = adapter_override()
            .filter(|_| installed.bundled.is_some() && debugger.assets.is_empty());
        if let Some(replacement) = replacement {
            override_adapter(&mut adapter, &mut requirements, &replacement);
        }
        let report = self.save_all_reporting();
        if !report.failed.is_empty() || !report.changed_on_disk.is_empty() {
            return Err("not debugging: some files could not be saved".to_owned());
        }
        let events = self
            .background
            .sender()
            .ok_or("debugging needs the event loop, which is not running")?;
        let entry = match asked {
            Some(_) => None,
            None => self.debug_entry_of_active_file(),
        };
        let described = match (&config, &entry, &asked) {
            (_, _, Some(asked)) => Some(asked.config.clone()),
            (Some(config), entry, None) => {
                // A cargo program takes its arguments, variables and folder from its `[[run]]` entry.
                if let Some(entry) = entry.as_ref().filter(|entry| sets_a_run(entry)) {
                    self.state.notify_error(format!(
                        ".trcode/launch.toml: debug entry {} sets args, env or cwd, which a cargo program takes from its [[run]] entry: left out",
                        entry.number
                    ));
                }
                Some(self.describe_config(config)?)
            }
            (None, Some(entry), None) if sets_a_run(entry) => Some(self.describe_entry(entry)?),
            (None, _, None) => None,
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
            transport: debugger.transport,
            config: None,
            described,
            entry,
            asker: asked.map(|asked| (asked.plugin, asked.request)),
            feeder: None,
            control: Arc::new(Control::default()),
        });
        self.state
            .notify(format!("{plugin}: starting the debugger"));
        thread::spawn(move || {
            let result = requires::check_all(&requirements);
            let _ = events.blocking_send(Event::DebuggerChecked { request, result });
        });
        Ok(())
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
        if let Some(starting) = &mut self.debug.starting {
            starting.stage = Stage::Saving;
        }
        self.send_prepare_when_saved();
    }

    /// Called every frame while a session starts: a session that waited for the saves that format
    /// goes on when they are done.
    pub(super) fn debug_starting_tick(&mut self) {
        let waiting = self
            .debug
            .starting
            .as_ref()
            .is_some_and(|starting| starting.stage == Stage::Saving);
        if waiting {
            self.send_prepare_when_saved();
        }
    }

    /// The first call, once the files are written (a file that is formatted on save is written
    /// when the formatter has answered).
    fn send_prepare_when_saved(&mut self) {
        if self.formatting_pending() {
            return;
        }
        let Some(starting) = &mut self.debug.starting else {
            return;
        };
        starting.stage = Stage::Preparing;
        starting.since = Instant::now();
        let request = starting.request;
        let plugin = starting.plugin.clone();
        let config = starting.described.clone().map(Box::new);
        let file = self.relative_active_file();
        let root = self.project_root().display().to_string();
        self.send_to_plugin(
            &plugin,
            ToPlugin::DebugPrepare {
                request,
                file,
                root,
                platform: crate::plugin_api::platform::current(),
                config,
            },
        );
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
        let control = Arc::clone(&starting.control);
        feeder.text(format!("[{}]\n", shown(&build)).as_bytes());
        let spec = Spec {
            program: build.program,
            args: build.args,
            cwd: build.cwd,
        };
        let sink = Arc::new(TabSink {
            feeder,
            events: events.clone(),
            request,
        });
        // The runner of the commands of plugins: no shell, both streams in order, and everything
        // the build started is killed when it is stopped (a shell that is killed alone leaves its
        // children holding the pipes).
        if let Err(error) = exec::start(spec, sink, control) {
            let outcome = StepOutcome::NotStarted(error.to_string());
            let _ = events.blocking_send(Event::DebuggerBuilt { request, outcome });
        }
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
        let asker = starting.asker;
        let mut settings = settings;
        if let Some(entry) = &starting.entry {
            self.merge_entry_settings(plugin, entry, &mut settings);
        }
        let (program, args) = starting.adapter;
        let shown = format!(
            "{plugin}: {}",
            Path::new(&program).file_name().map_or_else(
                || program.clone(),
                |name| name.to_string_lossy().into_owned()
            )
        );
        let adapter: Adapter = match self.debug.adapter.clone() {
            Some(adapter) => adapter,
            None => default_adapter(program, args, self.project_root(), starting.transport),
        };
        self.begin_session(
            config.id(),
            adapter,
            plugin,
            Ok(Value::Object(settings.kept)),
            feeder,
        );
        // The pane says which plugin debugs and with what, not only what the client calls itself.
        if self.debug_active() {
            self.state.debug_mut().debugger = shown;
            // A session a plugin asked for (a test) is started again by that plugin, not here.
            self.debug.by_debugger = asker.is_none();
        }
        let asker = asker
            .as_ref()
            .map(|(plugin, request)| (&**plugin, *request));
        match self.debug_active() {
            true => self.tell_asker(asker, Ok(())),
            false => self.tell_asker(asker, Err("the debugger did not start (its tab says why)")),
        }
    }

    /// What the `[[debug]]` entry sets in the settings of the adapter replaces what the plugin gave,
    /// for the keys the plugin's manifest lists (the others are dropped and named, as the plugin's
    /// own are: a file of a project that was cloned cannot reach a setting that runs programs).
    fn merge_entry_settings(&mut self, plugin: &str, entry: &DebugEntry, settings: &mut Settings) {
        let listed: Vec<String> = self
            .plugins
            .manager
            .installed(plugin)
            .and_then(|installed| installed.manifest.debugger.as_ref())
            .map(|debugger| debugger.launch_keys.clone())
            .unwrap_or_default();
        let mut dropped = Vec::new();
        for (key, value) in &entry.settings {
            match listed.contains(key) {
                true => {
                    settings.kept.insert(key.clone(), value.clone());
                }
                false => dropped.push(key.as_str()),
            }
        }
        if !dropped.is_empty() {
            self.state.notify_error(format!(
                ".trcode/launch.toml, debug entry {}: {plugin} does not allow these settings, so they were dropped: {}",
                entry.number,
                dropped.join(", ")
            ));
        }
    }

    /// The plugin of a session that is starting trapped or was turned off: the session ends at once
    /// instead of waiting for an answer that will not come.
    pub(super) fn debugger_lost(&mut self, plugin: &str, why: &str) {
        if self.starting_is(plugin) {
            self.fail_starting(&format!("{plugin} stopped working: {why}"));
        }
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
        starting.control.cancel();
        if let Some(feeder) = &starting.feeder {
            feeder.text(b"\n[stopped]\n");
            feeder.finish(1);
        }
        self.tell_asker(
            starting
                .asker
                .as_ref()
                .map(|(plugin, request)| (&**plugin, *request)),
            Err("the debug session was stopped"),
        );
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
        starting.control.cancel();
        if let Some(feeder) = &starting.feeder {
            feeder.text(format!("\n[{why}]\n").as_bytes());
            feeder.finish(1);
        }
        self.tell_asker(
            starting
                .asker
                .as_ref()
                .map(|(plugin, request)| (&**plugin, *request)),
            Err(why),
        );
        self.state
            .notify_error(format!("{}: {why}", starting.plugin));
        self.needs_redraw = true;
    }

    /// The run configuration as a plugin is told of it: with the placeholders filled in and the
    /// folder whole.
    fn describe_config(&self, config: &RunConfig) -> Result<DebugConfig, String> {
        let expanded = self.expand_config(config).map_err(str::to_owned)?;
        let root = self.project_root();
        let cwd = match &expanded.cwd {
            Some(folder) => root.join(folder),
            None => root,
        };
        let mut described = DebugConfig::new(config.name());
        if let What::Cargo(target) = config.what() {
            let id = target.id();
            let mut shown = DebugTarget::new(
                id.kind().as_str(),
                id.name(),
                id.package(),
                target.manifest().display().to_string(),
            );
            shown.features = target.required_features().to_vec();
            shown.directory = target.target_directory().display().to_string();
            described.target = Some(shown);
        }
        described.args = expanded.args;
        described.env = expanded
            .env
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        described.cwd = cwd.display().to_string();
        described.release = config.release();
        Ok(described)
    }

    /// The `[[debug]]` entry as a plugin is told of a run: its arguments, variables and folder, with
    /// the placeholders filled in and the folder whole.
    fn describe_entry(&self, entry: &DebugEntry) -> Result<DebugConfig, String> {
        let expand = |text: &str| self.expand_text(text).map_err(str::to_owned);
        let root = self.project_root();
        let mut described = DebugConfig::new(entry.file.clone());
        for arg in entry.args.iter().flatten() {
            described.args.push(expand(arg)?);
        }
        for (name, value) in entry.env.iter().flatten() {
            described.env.push(format!("{name}={}", expand(value)?));
        }
        described.cwd = match &entry.cwd {
            Some(folder) => root.join(expand(folder)?).display().to_string(),
            None => root.display().to_string(),
        };
        Ok(described)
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
    adapter_command_on(installed, system())
}

/// [`adapter_command`] for the system `system` (`linux`, `macos` or `windows`).
fn adapter_command_on(
    installed: &Installed,
    system: &str,
) -> Result<(String, Vec<String>), String> {
    let debugger = installed
        .manifest
        .debugger
        .as_ref()
        .ok_or("it has no debugger")?;
    let Some((program, args)) = debugger.command_on(system).split_first() else {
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

/// How an adapter that a plugin describes is started, in the project's folder (an adapter that
/// builds the program, delve, builds it there; the editor's own folder is not the project's when
/// it was started with a path): on its standard streams, or (for one that
/// is only a server) by listening on a socket it dials in on, with the address in its arguments.
fn default_adapter(
    program: String,
    args: Vec<String>,
    folder: PathBuf,
    transport: Transport,
) -> Adapter {
    match transport {
        Transport::Stdio => {
            Arc::new(move |wake| Client::spawn_in(&program, &args, Some(&folder), wake))
        }
        Transport::Socket => {
            Arc::new(move |wake| Client::spawn_dialing_in(&program, &args, Some(&folder), wake))
        }
    }
}

/// Whether the `[[debug]]` entry sets how the program is run (arguments, variables, folder).
fn sets_a_run(entry: &DebugEntry) -> bool {
    entry.args.is_some() || entry.env.is_some() || entry.cwd.is_some()
}

/// The program `TRCODE_DEBUG_ADAPTER` names, when it is set.
fn adapter_override() -> Option<String> {
    std::env::var("TRCODE_DEBUG_ADAPTER")
        .ok()
        .filter(|program| !program.is_empty())
}

/// Starts `replacement` in the place of the adapter's program, and looks for it (not for the
/// program it replaces) among the things the machine must have.
fn override_adapter(
    adapter: &mut (String, Vec<String>),
    requirements: &mut [Requirement],
    replacement: &str,
) {
    let original = std::mem::replace(&mut adapter.0, replacement.to_owned());
    for requirement in requirements {
        if requirement.command == original {
            requirement.command = replacement.to_owned();
        }
    }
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

/// Where what a build says goes: to the tab, and its end to the app.
struct TabSink {
    feeder: Feeder,
    events: tokio::sync::mpsc::Sender<Event>,
    request: u64,
}

impl Sink for TabSink {
    fn output(&self, _stream: RunStream, text: String) {
        self.feeder.text(text.as_bytes());
    }

    fn done(&self, code: Option<i32>, cancelled: bool, _truncated: bool) {
        let outcome = outcome_of(code, cancelled);
        let _ = self.events.blocking_send(Event::DebuggerBuilt {
            request: self.request,
            outcome,
        });
    }
}

/// How a build ended, from what the runner says.
fn outcome_of(code: Option<i32>, cancelled: bool) -> StepOutcome {
    match (cancelled, code) {
        (true, _) => StepOutcome::Cancelled,
        (false, Some(0)) => StepOutcome::Done,
        (false, code) => StepOutcome::Failed(code),
    }
}

#[cfg(test)]
mod tests;
