//! A session a plugin is the debugger of (plugin API 1.16): from the Debug key, through the
//! plugin's two calls and the build in the tab, to the adapter being started with the settings the
//! plugin gave (kept to the keys of its manifest), against a plugin made of WebAssembly text and a
//! scripted adapter.

#![cfg(unix)]

use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::debug_tests::{is_stopped, scripted};
use super::run_tests::Rig;
use crate::app::App;
use crate::app::debug::Adapter as AdapterFactory;
use crate::app::state::AppState;
use crate::event::action::Action;
use crate::persist::saved_state::{PluginRecord, SavedState};
use crate::plugins::fixtures::{Echo, First, TYPE_AT};

/// `debug_prepare` and `debug_launch` differ at their seventh letter.
const AT_KIND: u32 = TYPE_AT + 6;

const MANIFEST: &str = "capabilities = [\"debug.adapter\", \"process.run\"]\nrun = [\"sh -c *\"]\n\
[debugger]\nextensions = [\"go\"]\ncommand = [\"fake-adapter\"]\nlaunch_keys = [\"program\", \"args\"]\n";

const BUILD: &str = r#"{"type":"debug_build","request":1,"build":{"program":"sh","args":["-c","echo building the program; echo and a warning >&2"]},"state":"S"}"#;
const NO_BUILD: &str = r#"{"type":"debug_build","request":1,"state":"S"}"#;
const FAILING_BUILD: &str = r#"{"type":"debug_build","request":1,"build":{"program":"sh","args":["-c","echo no good >&2; exit 3"]}}"#;
const SLOW_BUILD: &str =
    r#"{"type":"debug_build","request":1,"build":{"program":"sh","args":["-c","sleep 30"]}}"#;
const NOTHING: &str =
    r#"{"type":"debug_failed","request":1,"message":"no go.mod above this file"}"#;
const SETTINGS: &str = r#"{"type":"debug_settings","request":1,"settings":"{\"program\":\"/p/app\",\"args\":[\"a\"],\"preRunCommands\":[\"rm -rf x\"]}"}"#;

/// A plugin that answers the first call with `build` and the second with `settings`.
fn debugger(build: &str, settings: &str) -> Vec<u8> {
    Echo::new(First::Echo)
        .asks_on_byte(AT_KIND, b'p', build)
        .asks_on_byte(AT_KIND, b'l', settings)
        .build()
}

fn record(manifest_run: &[&str]) -> PluginRecord {
    PluginRecord {
        enabled: true,
        capabilities: vec!["debug.adapter".to_owned(), "process.run".to_owned()],
        run: manifest_run.iter().map(|text| (*text).to_owned()).collect(),
        adapter: "fake-adapter".to_owned(),
        ..PluginRecord::default()
    }
}

struct Plugin<'a> {
    id: &'a str,
    manifest: &'a str,
    module: Vec<u8>,
}

/// A project with `main.go` in front, the plugins installed and turned on, and a folder that is
/// trusted when `trusted`.
fn rig(plugins: &[Plugin<'_>], trusted: bool, adapter: AdapterFactory) -> Rig {
    rig_with_cargo(plugins, trusted, adapter, |_| "cargo".to_owned())
}

/// [`rig`], with `cargo` as the program that is cargo (a script that says what the project has).
fn rig_with_cargo(
    plugins: &[Plugin<'_>],
    trusted: bool,
    adapter: AdapterFactory,
    cargo: impl FnOnce(&std::path::Path) -> String,
) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::write(root.join("main.go"), "package main\n").unwrap();
    let cargo = cargo(&root);
    let config = tempfile::tempdir().unwrap();
    let mut saved = SavedState::default();
    if trusted {
        saved.trust(&root.to_string_lossy());
    }
    for plugin in plugins {
        let folder = config.path().join("plugins").join(plugin.id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("manifest.toml"),
            format!(
                "id = \"{}\"\nname = \"{}\"\nversion = \"0.1.0\"\nabi = \"1.16\"\nwasm = \"plugin.wasm\"\n{}",
                plugin.id, plugin.id, plugin.manifest
            ),
        )
        .unwrap();
        fs::write(folder.join("plugin.wasm"), &plugin.module).unwrap();
        // What the user was shown and said yes to: the commands the manifest lists.
        let listed: Vec<String> = plugin
            .manifest
            .parse::<toml::Table>()
            .ok()
            .and_then(|table| table.get("run")?.as_array().cloned())
            .map(|commands| {
                commands
                    .iter()
                    .filter_map(|command| command.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        saved.set_plugin(
            plugin.id,
            record(&listed.iter().map(String::as_str).collect::<Vec<_>>()),
        );
    }
    let mut state = AppState::default();
    state.open_project(&root).unwrap();
    let (tx, events) = mpsc::channel(1024);
    // The plugins are started when the events are given, so the rest comes first.
    let app = App::new(state)
        .with_debug_adapter(adapter)
        .with_cargo(&cargo)
        .with_config_dir(Some(config.path().to_path_buf()))
        .with_saved_state(saved)
        .with_events(tx);
    let mut rig = Rig {
        app,
        events,
        terminal: Terminal::new(TestBackend::new(110, 30)).unwrap(),
        _dir: dir,
        config,
        root: root.clone(),
    };
    rig.wait_for("the plugins", |rig| {
        plugins
            .iter()
            .all(|plugin| rig.app.plugin_is_running(plugin.id))
    });
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&root.join("main.go"))
        .unwrap();
    rig
}

fn one(build: &str, settings: &str, manifest: &str, adapter: AdapterFactory) -> Rig {
    rig(
        &[Plugin {
            id: "hello",
            manifest,
            module: debugger(build, settings),
        }],
        true,
        adapter,
    )
}

/// An adapter factory that counts how often it is asked to start, and starts the scripted one.
fn counted(
    started: &Arc<AtomicUsize>,
    script: impl FnOnce(&mut crate::dap::test_support::Adapter) + Send + 'static,
) -> AdapterFactory {
    let inner = scripted(script);
    let started = Arc::clone(started);
    Arc::new(move |wake| {
        started.fetch_add(1, Ordering::SeqCst);
        inner(wake)
    })
}

/// What an adapter says to get to the stop: it keeps what `launch` was given for the test.
fn stopping(
    launched: Arc<Mutex<Option<(String, Value)>>>,
) -> impl FnOnce(&mut crate::dap::test_support::Adapter) + Send + 'static {
    move |adapter| {
        let arguments =
            adapter.answer_initialize(json!({ "supportsConfigurationDoneRequest": true }));
        let (launch, launching) = adapter.expect_request("launch");
        *launched.lock().unwrap() = Some((
            arguments["adapterID"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            launching,
        ));
        adapter.event("initialized", Value::Null);
        let (done, _) = adapter.expect_request("configurationDone");
        adapter.respond(done, "configurationDone", Value::Null);
        adapter.respond(launch, "launch", Value::Null);
        adapter.event("stopped", crate::dap::test_support::stopped("entry", 1));
        let (stack, _) = adapter.expect_request("stackTrace");
        adapter.respond(stack, "stackTrace", json!({ "stackFrames": [] }));
        while adapter.next().is_some() {}
    }
}

/// What the plugin was last sent, as its pane shows it.
fn plugin_heard(rig: &Rig) -> String {
    match rig
        .app
        .state()
        .plugin_view(&crate::ui::PluginViewId::new("hello"))
        .map(|view| view.content())
    {
        Some(crate::ui::view::ViewNode::Lines(lines)) => lines
            .first()
            .map(|line| line.text.to_string())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn started_count(started: &Arc<AtomicUsize>) -> usize {
    started.load(Ordering::SeqCst)
}

#[test]
fn a_build_in_the_tab_then_the_settings_start_the_adapter_with_only_the_listed_keys() {
    let launched = Arc::new(Mutex::new(None));
    let started = Arc::new(AtomicUsize::new(0));
    let mut rig = one(
        BUILD,
        SETTINGS,
        MANIFEST,
        counted(&started, stopping(Arc::clone(&launched))),
    );

    rig.app.run_action(Action::Debug);
    rig.wait_for_status("the stop", is_stopped);

    let (adapter_id, launching) = launched.lock().unwrap().clone().unwrap();
    assert_eq!(
        adapter_id, "hello",
        "the plugin is what the client calls itself"
    );
    assert_eq!(launching, json!({ "program": "/p/app", "args": ["a"] }));
    assert!(
        rig.said_has("asked for settings its manifest does not list")
            && rig.said_has("preRunCommands"),
        "{:?}",
        rig.said()
    );
    let tab = rig.tab_text();
    assert!(tab.contains("[sh -c echo building the program"), "{tab}");
    assert!(tab.contains("building the program"), "{tab}");
    assert!(tab.contains("and a warning"), "{tab}");
    assert_eq!(rig.tabs(), 1);
    // The state the plugin handed over with its build came back with the second call.
    assert_eq!(
        plugin_heard(&rig),
        r#"{"type":"debug_launch","request":1,"state":"S"}"#
    );
    assert_eq!(started_count(&started), 1);
    // The pane says which plugin debugs and with what adapter.
    assert_eq!(rig.app.state().debug().debugger, "hello: fake-adapter");
}

#[test]
fn a_program_that_needs_no_build_goes_straight_to_the_settings() {
    let launched = Arc::new(Mutex::new(None));
    let mut rig = one(
        NO_BUILD,
        SETTINGS,
        MANIFEST,
        scripted(stopping(Arc::clone(&launched))),
    );

    rig.app.run_action(Action::Debug);
    rig.wait_for_status("the stop", is_stopped);

    assert!(launched.lock().unwrap().is_some());
    assert_eq!(
        rig.tabs(),
        1,
        "the program is started in a tab all the same"
    );
}

#[test]
fn the_plugin_is_asked_about_the_file_in_front_from_the_root_of_the_project() {
    let mut rig = one(NOTHING, SETTINGS, MANIFEST, scripted(|_| {}));

    rig.app.run_action(Action::Debug);
    rig.wait_for("the plugin to be asked", |rig| {
        plugin_heard(rig)
            == format!(
                r#"{{"type":"debug_prepare","request":1,"file":"main.go","root":"{}","platform":"{}"}}"#,
                rig.root.display(),
                crate::plugin_api::platform::current()
            )
    });
}

#[test]
fn a_build_that_fails_ends_the_session_before_an_adapter_starts() {
    let started = Arc::new(AtomicUsize::new(0));
    let mut rig = one(FAILING_BUILD, SETTINGS, MANIFEST, counted(&started, |_| {}));

    rig.app.run_action(Action::Debug);

    rig.wait_for("the failure", |rig| rig.said_has("the build failed"));
    assert!(rig.said_has("it ended with code 3"), "{:?}", rig.said());
    rig.wait_for("the tab to say so", |rig| {
        let tab = rig.tab_text();
        tab.contains("no good") && tab.contains("[the build failed: it ended with code 3]")
    });
    assert_eq!(started_count(&started), 0);
    assert!(
        !plugin_heard(&rig).contains("debug_launch"),
        "the plugin is not asked for settings"
    );
    assert!(!rig.app.state().debug().status.is_active());
}

#[test]
fn what_the_plugin_says_it_cannot_debug_is_shown_and_nothing_starts() {
    let started = Arc::new(AtomicUsize::new(0));
    let mut rig = one(NOTHING, SETTINGS, MANIFEST, counted(&started, |_| {}));

    rig.app.run_action(Action::Debug);

    rig.wait_for("the message", |rig| {
        rig.said_has("no go.mod above this file")
    });
    assert_eq!(started_count(&started), 0);
    assert_eq!(rig.tabs(), 0, "no tab was made for it");
}

#[test]
fn a_runtime_the_machine_lacks_is_told_in_the_plugins_words_before_the_plugin_is_asked() {
    let manifest = format!(
        "{MANIFEST}[[debugger.requires]]\ncommand = \"trcode-no-such-runtime\"\nargs = [\"--version\"]\nexpect = \">=1.21\"\nmessage = \"Install Go 1.21 or later\"\n"
    );
    let started = Arc::new(AtomicUsize::new(0));
    let mut rig = one(BUILD, SETTINGS, &manifest, counted(&started, |_| {}));

    rig.app.run_action(Action::Debug);

    rig.wait_for("the message", |rig| {
        rig.said_has("could not be started") && rig.said_has("Install Go 1.21 or later")
    });
    assert_eq!(started_count(&started), 0);
    assert!(
        !plugin_heard(&rig).contains("debug_prepare"),
        "the plugin was not asked: {}",
        plugin_heard(&rig)
    );
}

#[test]
fn a_folder_that_is_not_trusted_asks_the_user_and_the_plugin_is_not_asked() {
    let started = Arc::new(AtomicUsize::new(0));
    let mut rig = rig(
        &[Plugin {
            id: "hello",
            manifest: MANIFEST,
            module: debugger(BUILD, SETTINGS),
        }],
        false,
        counted(&started, |_| {}),
    );

    rig.app.run_action(Action::Debug);

    rig.wait_for("the question", |rig| {
        matches!(
            rig.app.state().popup(),
            crate::app::state::Popup::Confirm(_)
        )
    });
    assert!(
        rig.said_has("trust the folder, then start again"),
        "{:?}",
        rig.said()
    );
    assert!(!plugin_heard(&rig).contains("debug_prepare"));
    assert_eq!(started_count(&started), 0);
}

#[test]
fn stop_while_the_build_goes_kills_it_and_nothing_goes_on() {
    let started = Arc::new(AtomicUsize::new(0));
    let mut rig = one(SLOW_BUILD, SETTINGS, MANIFEST, counted(&started, |_| {}));
    rig.app.run_action(Action::Debug);
    rig.wait_for("the build to start", |rig| {
        rig.tab_text().contains("[sh -c sleep 30]")
    });

    rig.app.run_action(Action::DebugStop);

    rig.wait_for("the tab to say so", |rig| {
        rig.tab_text().contains("[stopped]")
    });
    assert!(rig.said_has("the debug session was stopped"));
    // The build was killed: its end comes as a stop, and does not ask the plugin for settings.
    std::thread::sleep(std::time::Duration::from_millis(300));
    rig.wait_for("the events", |_| true);
    assert!(!plugin_heard(&rig).contains("debug_launch"));
    assert_eq!(started_count(&started), 0);
    // A new session can start.
    rig.app.run_action(Action::Debug);
    rig.wait_for("a second start", |rig| {
        !rig.said_has("a debug session is going")
    });
}

#[test]
fn debug_while_a_session_is_starting_says_so() {
    let mut rig = one(SLOW_BUILD, SETTINGS, MANIFEST, scripted(|_| {}));
    rig.app.run_action(Action::Debug);
    rig.wait_for("the build to start", |rig| {
        rig.tab_text().contains("[sh -c sleep 30]")
    });

    rig.app.run_action(Action::Debug);

    assert!(rig.said_has("a debug session is going: stop it first"));
    rig.app.run_action(Action::DebugStop);
}

#[test]
fn two_plugins_that_debug_the_same_files_are_named_and_neither_is_chosen() {
    let plugin = |id| Plugin {
        id,
        manifest: MANIFEST,
        module: debugger(BUILD, SETTINGS),
    };
    let started = Arc::new(AtomicUsize::new(0));
    let mut rig = rig(
        &[plugin("alpha"), plugin("beta")],
        true,
        counted(&started, |_| {}),
    );

    rig.app.run_action(Action::Debug);

    rig.wait_for("the message", |rig| {
        rig.said_has("more than one plugin debugs .go files (alpha, beta)")
    });
    assert_eq!(started_count(&started), 0);
}

#[test]
fn a_file_no_plugin_debugs_says_where_to_get_a_debugger() {
    let mut rig = one(BUILD, SETTINGS, MANIFEST, scripted(|_| {}));
    fs::write(rig.root.join("notes.txt"), "x\n").unwrap();
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&rig.root.join("notes.txt"))
        .unwrap();

    rig.app.run_action(Action::Debug);

    // Nothing asked the plugin: no plugin debugs `.txt` files, and Debug says where to get one.
    rig.wait_for("the message", |rig| {
        rig.said_has(
            "no debugger turned on for .txt files: install or turn one on in Plugins: Manage",
        )
    });
    assert!(!plugin_heard(&rig).contains("debug_prepare"));
}

/// A stand-in cargo in `root` that says the project has the binary `app` (and puts what it builds
/// in `/built/target`).
fn cargo_with_a_binary(root: &std::path::Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let metadata = json!({
        "packages": [{ "name": "app", "manifest_path": root.join("Cargo.toml"), "targets": [{
            "name": "app", "kind": ["bin"], "crate_types": ["bin"], "src_path": root.join("main.rs"),
            "required-features": ["cli"],
        }] }],
        "target_directory": "/built/target",
    });
    fs::write(root.join("metadata.json"), metadata.to_string()).unwrap();
    let script = root.join("cargo.sh");
    fs::write(
        &script,
        "#!/bin/sh\ncat \"$(dirname \"$0\")/metadata.json\"\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    script.display().to_string()
}

#[test]
fn the_run_configuration_the_user_chose_goes_to_the_plugin_that_debugs_its_files() {
    // The files of the program are .rs files, which this plugin debugs; main.go is what is open.
    let manifest = MANIFEST.replace("extensions = [\"go\"]", "extensions = [\"rs\"]");
    let mut rig = rig_with_cargo(
        &[Plugin {
            id: "hello",
            manifest: &manifest,
            module: debugger(NOTHING, SETTINGS),
        }],
        true,
        scripted(|_| {}),
        cargo_with_a_binary,
    );
    rig.app.load_run_list_for_test();
    rig.wait_for("the run list", |rig| rig.app.run_list_len() == Some(1));

    rig.app.run_action(Action::Debug);

    rig.wait_for("the plugin to be told", |rig| {
        plugin_heard(rig).contains(r#""config":{"name":"#)
    });
    let heard = plugin_heard(&rig);
    assert!(
        heard.contains(r#""target":{"kind":"bin","name":"app","package":"app""#),
        "{heard}"
    );
    assert!(heard.contains(r#""features":["cli"]"#), "{heard}");
    assert!(heard.contains(r#""directory":"/built/target""#), "{heard}");
    assert!(heard.contains(r#""release":false"#), "{heard}");
    assert!(
        heard.contains(&format!(r#""root":"{}""#, rig.root.display())),
        "{heard}"
    );
}

#[test]
fn restart_ends_the_session_and_starts_the_plugin_again_from_the_top() {
    let started = Arc::new(AtomicUsize::new(0));
    // The adapter that goes: stops, then says goodbye when it is told to end the session.
    let script = Arc::new(Mutex::new(Some(
        |adapter: &mut crate::dap::test_support::Adapter| {
            adapter.answer_initialize(json!({ "supportsConfigurationDoneRequest": true }));
            let (launch, _) = adapter.expect_request("launch");
            adapter.event("initialized", Value::Null);
            let (done, _) = adapter.expect_request("configurationDone");
            adapter.respond(done, "configurationDone", Value::Null);
            adapter.respond(launch, "launch", Value::Null);
            adapter.event("stopped", crate::dap::test_support::stopped("entry", 1));
            let (stack, _) = adapter.expect_request("stackTrace");
            adapter.respond(stack, "stackTrace", json!({ "stackFrames": [] }));
            let (bye, _) = adapter.expect_request("disconnect");
            adapter.respond(bye, "disconnect", Value::Null);
            while adapter.next().is_some() {}
        },
    )));
    let factory: AdapterFactory = {
        let started = Arc::clone(&started);
        Arc::new(move |wake| {
            started.fetch_add(1, Ordering::SeqCst);
            let Some(script) = script.lock().unwrap().take() else {
                return Err(crate::dap::DapError::Spawn {
                    program: "fake-adapter".to_owned(),
                    source: std::io::Error::from(std::io::ErrorKind::NotFound),
                });
            };
            let (client, fake) = crate::dap::test_support::fake_adapter_waking(wake, script);
            std::mem::forget(fake);
            Ok(client)
        })
    };
    let mut rig = one(NO_BUILD, SETTINGS, MANIFEST, factory);
    rig.app.run_action(Action::Debug);
    rig.wait_for_status("the stop", is_stopped);

    rig.app.run_action(Action::DebugRestart);

    // Not refused as a session of a plugin's own: the plugin is asked again, as for a start.
    rig.wait_for("the plugin to be asked again", |rig| {
        plugin_heard(rig).contains(r#""type":"debug_prepare","request":2"#)
    });
    assert!(!rig.said_has("started by a plugin"), "{:?}", rig.said());
}

#[test]
fn a_runtime_that_is_too_old_is_told_with_both_versions_before_the_plugin_is_asked() {
    let manifest = format!(
        "{MANIFEST}[[debugger.requires]]\ncommand = \"sh\"\nargs = [\"-c\", \"echo Python 3.6.9\"]\nexpect = \">=3.8\"\nmessage = \"Needs Python 3.8 or later\"\n"
    );
    let started = Arc::new(AtomicUsize::new(0));
    let mut rig = one(BUILD, SETTINGS, &manifest, counted(&started, |_| {}));

    rig.app.run_action(Action::Debug);

    rig.wait_for("the message", |rig| {
        rig.said_has("`sh` is 3.6.9, and 3.8.0 is needed: Needs Python 3.8 or later")
    });
    assert_eq!(started_count(&started), 0);
    assert!(
        !plugin_heard(&rig).contains("debug_prepare"),
        "{}",
        plugin_heard(&rig)
    );
}

#[test]
fn an_adapter_that_dies_saying_why_has_its_words_in_the_tab_of_the_plugins_session() {
    let adapter: AdapterFactory = Arc::new(|wake| {
        let script = "echo 'python 3.6 is too old' >&2; echo 'need 3.8 or later' >&2; exit 3";
        crate::dap::Client::spawn("sh", &["-c".to_owned(), script.to_owned()], wake)
    });
    let mut rig = one(NO_BUILD, SETTINGS, MANIFEST, adapter);

    rig.app.run_action(Action::Debug);

    rig.wait_for("the message", |rig| {
        rig.said_has("the debug adapter went away") && rig.said_has("(it said: need 3.8 or later)")
    });
    rig.wait_for("the tab to show what it said", |rig| {
        let tab = rig.tab_text();
        tab.contains("[the adapter said:]") && tab.contains("python 3.6 is too old")
    });
}

fn claiming(extension: &str) -> String {
    MANIFEST.replace(
        "extensions = [\"go\"]",
        &format!("extensions = [\"{extension}\"]"),
    )
}

#[test]
fn the_file_in_front_chooses_its_debugger_and_the_run_configuration_goes_only_to_its_own() {
    let rusty = claiming("rs");
    let pythony = claiming("py");
    let mut rig = rig_with_cargo(
        &[
            Plugin {
                id: "rusty",
                manifest: &rusty,
                module: debugger(NOTHING, SETTINGS),
            },
            Plugin {
                id: "pythony",
                manifest: &pythony,
                module: debugger(NOTHING, SETTINGS),
            },
        ],
        true,
        scripted(|_| {}),
        cargo_with_a_binary,
    );
    rig.app.load_run_list_for_test();
    rig.wait_for("the run list", |rig| rig.app.run_list_len() == Some(1));
    let open = |rig: &mut Rig, name: &str| {
        let path = rig.root.join(name);
        fs::write(&path, "x\n").unwrap();
        rig.app
            .state_mut()
            .workspace_mut()
            .open_path(&path)
            .unwrap();
    };

    // A file of Rust: the Rust debugger, told of the configuration (a binary of the project).
    open(&mut rig, "main.rs");
    assert_eq!(
        rig.app.debugger_for_start_for_test(),
        Ok(Some(("rusty".into(), true)))
    );
    // A file of Python: its own debugger, whatever the project's run configuration is.
    open(&mut rig, "tool.py");
    assert_eq!(
        rig.app.debugger_for_start_for_test(),
        Ok(Some(("pythony".into(), false)))
    );
    // A file nobody debugs: the configuration the user chose decides.
    open(&mut rig, "notes.md");
    assert_eq!(
        rig.app.debugger_for_start_for_test(),
        Ok(Some(("rusty".into(), true)))
    );
}

#[test]
fn a_build_that_cannot_be_started_ends_the_session_saying_so() {
    let manifest = MANIFEST.replace("run = [\"sh -c *\"]", "run = [\"trcode-no-such-builder\"]");
    let build =
        r#"{"type":"debug_build","request":1,"build":{"program":"trcode-no-such-builder"}}"#;
    let started = Arc::new(AtomicUsize::new(0));
    let mut rig = one(build, SETTINGS, &manifest, counted(&started, |_| {}));

    rig.app.run_action(Action::Debug);

    rig.wait_for("the message", |rig| {
        rig.said_has("the build could not be started")
    });
    assert_eq!(started_count(&started), 0);
    rig.wait_for("the tab to say so", |rig| {
        rig.tab_text().contains("[the build could not be started")
    });
}

/// A project with a binary of cargo (`app`, in `main.rs`) and a command of its own in
/// `.trcode/launch.toml`, which the user chose to run with the Run key; the Rust debugger is on and
/// `main.rs` is what is open.
fn rust_project_that_runs_a_command() -> Rig {
    let manifest = claiming("rs");
    let mut rig = rig_with_cargo(
        &[Plugin {
            id: "rusty",
            manifest: &manifest,
            module: debugger(NOTHING, SETTINGS),
        }],
        true,
        scripted(|_| {}),
        |root| {
            fs::create_dir_all(root.join(".trcode")).unwrap();
            fs::write(
                root.join(".trcode/launch.toml"),
                "[[run]]\nname = \"run it\"\ncommand = \"cargo\"\nargs = [\"run\"]\n",
            )
            .unwrap();
            cargo_with_a_binary(root)
        },
    );
    rig.app.load_run_list_for_test();
    rig.wait_for("the run list", |rig| rig.app.run_list_len() == Some(2));
    rig.app.set_active_run_for_test("command:run it");
    let path = rig.root.join("main.rs");
    fs::write(&path, "fn main() {}\n").unwrap();
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&path)
        .unwrap();
    rig
}

#[test]
fn a_command_chosen_with_the_run_key_does_not_leave_the_rust_debugger_with_no_program() {
    // The Run key starts a command of the project's own (`cargo run -p tester`, say). That is no
    // program the debugger can start, but the file in front is Rust and the project has a binary:
    // that is what Debug is for.
    let rig = rust_project_that_runs_a_command();

    assert_eq!(
        rig.app.debugger_for_start_for_test(),
        Ok(Some(("rusty".into(), true)))
    );
}

/// A workspace whose packages are `(name, kind of its target, folder)`, with the Rust debugger on,
/// a command of the project's own chosen with the Run key, and `open` (from the root) in front.
/// The programs of the project are worked out as the editor does.
fn workspace_that_runs_a_command(
    targets: &'static [(&'static str, &'static str, &'static str, &'static str)],
    open: &str,
) -> Rig {
    let manifest = claiming("rs");
    let mut rig = rig_with_cargo(
        &[Plugin {
            id: "rusty",
            manifest: &manifest,
            module: debugger(NOTHING, SETTINGS),
        }],
        true,
        scripted(|_| {}),
        move |root| {
            fs::create_dir_all(root.join(".trcode")).unwrap();
            fs::write(
                root.join(".trcode/launch.toml"),
                "[[run]]\nname = \"run it\"\ncommand = \"cargo\"\nargs = [\"run\"]\n",
            )
            .unwrap();
            // (package, kind, name of the target, folder of the package): the targets of one package
            // are the entries of it.
            let mut packages: Vec<serde_json::Value> = Vec::new();
            for (package, kind, name, folder) in targets {
                // As cargo says it: an example is `example` made as a `bin`.
                let crate_type = if *kind == "lib" { "lib" } else { "bin" };
                let source = match *kind {
                    "example" => root
                        .join(folder)
                        .join("examples")
                        .join(format!("{name}.rs")),
                    _ => root.join(folder).join("src").join(format!("{name}.rs")),
                };
                let target = json!({
                    "name": name, "kind": [kind], "crate_types": [crate_type], "src_path": source,
                });
                match packages.iter_mut().find(|found| found["name"] == *package) {
                    Some(found) => found["targets"].as_array_mut().unwrap().push(target),
                    None => packages.push(json!({
                        "name": package,
                        "manifest_path": root.join(folder).join("Cargo.toml"),
                        "targets": [target],
                    })),
                }
            }
            let metadata = json!({ "packages": packages, "target_directory": "/built/target" });
            fs::write(root.join("metadata.json"), metadata.to_string()).unwrap();
            let script = root.join("cargo.sh");
            fs::write(
                &script,
                "#!/bin/sh\ncat \"$(dirname \"$0\")/metadata.json\"\n",
            )
            .unwrap();
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            }
            script.display().to_string()
        },
    );
    rig.app.load_run_list_for_test();
    let wanted = targets
        .iter()
        .filter(|(_, kind, ..)| *kind != "lib")
        .count()
        + 1;
    rig.wait_for("the run list", |rig| rig.app.run_list_len() == Some(wanted));
    rig.app.set_active_run_for_test("command:run it");
    let path = rig.root.join(open);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "x\n").unwrap();
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&path)
        .unwrap();
    rig
}

/// The id of the program the Rust debugger would be told of (`None`: it is told of none).
fn told_program(rig: &Rig) -> Option<String> {
    let (plugin, program) = rig.app.debug_program_for_start_for_test()?;
    assert_eq!(&*plugin, "rusty");
    program
}

const MOL: &[(&str, &str, &str, &str)] = &[
    ("tester", "bin", "tester", "crates/tester"),
    ("tokenizer", "lib", "tokenizer", "crates/tokenizer"),
];

#[test]
fn a_file_of_the_package_that_has_the_binary_debugs_that_binary() {
    let rig = workspace_that_runs_a_command(MOL, "crates/tester/src/other.rs");

    assert_eq!(told_program(&rig).as_deref(), Some("tester:bin:tester"));
}

#[test]
fn a_file_of_a_library_crate_debugs_the_only_program_the_project_has() {
    // This is the molLang case: the binary is `tester`, and the file in front is in a library.
    let rig = workspace_that_runs_a_command(MOL, "crates/tokenizer/src/lib.rs");

    assert_eq!(told_program(&rig).as_deref(), Some("tester:bin:tester"));
}

#[test]
fn a_file_of_a_library_crate_in_a_project_with_two_programs_is_left_to_the_user() {
    let rig = workspace_that_runs_a_command(
        &[
            ("first", "bin", "first", "crates/first"),
            ("second", "bin", "second", "crates/second"),
            ("lib", "lib", "lib", "crates/lib"),
        ],
        "crates/lib/src/lib.rs",
    );

    assert_eq!(told_program(&rig), None);
}

#[test]
fn a_file_of_the_package_of_one_of_two_programs_debugs_that_one() {
    let rig = workspace_that_runs_a_command(
        &[
            ("first", "bin", "first", "crates/first"),
            ("second", "bin", "second", "crates/second"),
        ],
        "crates/second/src/helper.rs",
    );

    assert_eq!(told_program(&rig).as_deref(), Some("second:bin:second"));
}

#[test]
fn a_package_with_a_binary_and_an_example_debugs_the_binary_that_is_named_like_the_package() {
    let rig = workspace_that_runs_a_command(
        &[
            ("app", "bin", "app", "crates/app"),
            ("app", "example", "demo", "crates/app"),
        ],
        "crates/app/src/lib.rs",
    );

    assert_eq!(told_program(&rig).as_deref(), Some("app:bin:app"));
}

// --- .trcode/launch.toml: how a file is debugged ---

/// A project whose `.trcode/launch.toml` is `launch`, with the plugins, and its programs worked
/// out (as the editor does when it starts).
fn with_launch_file(plugins: &[Plugin<'_>], launch: &'static str, adapter: AdapterFactory) -> Rig {
    let mut rig = rig_with_cargo(plugins, true, adapter, move |root| {
        fs::create_dir_all(root.join(".trcode")).unwrap();
        fs::write(root.join(".trcode/launch.toml"), launch).unwrap();
        fs::create_dir_all(root.join("sub")).unwrap();
        "cargo".to_owned()
    });
    rig.app.load_run_list_for_test();
    rig.wait_for("the list", |rig| rig.app.run_list_len().is_some());
    rig
}

fn hello(manifest: &str) -> Vec<Plugin<'_>> {
    vec![Plugin {
        id: "hello",
        manifest,
        module: debugger(NOTHING, SETTINGS),
    }]
}

#[test]
fn what_a_debug_entry_says_of_the_run_reaches_the_plugin_with_the_placeholders_filled_in() {
    let mut rig = with_launch_file(
        &hello(MANIFEST),
        "[[debug]]\nfile = \"main.go\"\nargs = [\"--fast\", \"${file}\"]\nenv = { MODE = \"test\", AT = \"${workspaceFolder}\" }\ncwd = \"sub\"\n",
        scripted(|_| {}),
    );
    let root = rig.root.display().to_string();

    rig.app.run_action(Action::Debug);

    rig.wait_for("the plugin to be told", |rig| {
        plugin_heard(rig).contains(r#""config":{"name":"main.go""#)
    });
    let heard = plugin_heard(&rig);
    assert!(
        heard.contains(&format!(r#""args":["--fast","{root}/main.go"]"#)),
        "{heard}"
    );
    assert!(
        heard.contains(&format!(r#""env":["AT={root}","MODE=test"]"#)),
        "{heard}"
    );
    assert!(heard.contains(&format!(r#""cwd":"{root}/sub""#)), "{heard}");
}

#[test]
fn a_glob_in_a_debug_entry_is_for_every_file_it_names() {
    let mut rig = with_launch_file(
        &hello(MANIFEST),
        "[[debug]]\nfile = \"*.go\"\nargs = [\"x\"]\n",
        scripted(|_| {}),
    );

    rig.app.run_action(Action::Debug);

    rig.wait_for("the plugin to be told", |rig| {
        plugin_heard(rig).contains(r#""args":["x"]"#)
    });
}

#[test]
fn an_entry_for_another_file_changes_nothing_for_this_one() {
    let mut rig = with_launch_file(
        &hello(MANIFEST),
        "[[debug]]\nfile = \"other.go\"\nargs = [\"x\"]\n",
        scripted(|_| {}),
    );

    rig.app.run_action(Action::Debug);

    rig.wait_for("the plugin to be asked", |rig| {
        plugin_heard(rig).contains("debug_prepare")
    });
    assert!(
        !plugin_heard(&rig).contains("\"config\""),
        "{}",
        plugin_heard(&rig)
    );
}

#[test]
fn an_entry_that_names_the_debugger_settles_two_plugins_for_the_same_files() {
    let plugin = |id| Plugin {
        id,
        manifest: MANIFEST,
        module: debugger(NOTHING, SETTINGS),
    };
    let plugins = [plugin("alpha"), plugin("beta")];
    let mut rig = with_launch_file(
        &plugins,
        "[[debug]]\nfile = \"main.go\"\ndebugger = \"beta\"\n",
        scripted(|_| {}),
    );

    rig.app.run_action(Action::Debug);

    // `beta` is the one that is asked, and nothing is said of two plugins.
    rig.wait_for("beta to be asked", |rig| {
        rig.app
            .state()
            .plugin_view(&crate::ui::PluginViewId::new("beta"))
            .is_some_and(|view| match view.content() {
                crate::ui::view::ViewNode::Lines(lines) => lines
                    .first()
                    .is_some_and(|line| line.text.to_string().contains("debug_prepare")),
                _ => false,
            })
    });
    assert!(!rig.said_has("more than one plugin"), "{:?}", rig.said());
}

#[test]
fn a_debug_entry_that_names_a_plugin_that_is_not_there_says_so() {
    let mut rig = with_launch_file(
        &hello(MANIFEST),
        "[[debug]]\nfile = \"main.go\"\ndebugger = \"nobody\"\n",
        scripted(|_| {}),
    );

    rig.app.run_action(Action::Debug);

    rig.wait_for("the message", |rig| {
        rig.said_has("the debug entry names `nobody`, which is not a debugger that is turned on")
    });
    assert!(!plugin_heard(&rig).contains("debug_prepare"));
}

#[test]
fn the_settings_of_a_debug_entry_replace_the_plugins_for_the_keys_it_lists_and_name_the_rest() {
    let launched = Arc::new(Mutex::new(None));
    let goes_on = [Plugin {
        id: "hello",
        manifest: MANIFEST,
        module: debugger(NO_BUILD, SETTINGS),
    }];
    let mut rig = with_launch_file(
        &goes_on,
        "[[debug]]\nfile = \"main.go\"\nsettings = { args = [\"z\"], program = \"/q\", buildFlags = \"-toolexec evil\" }\n",
        scripted(stopping(Arc::clone(&launched))),
    );

    rig.app.run_action(Action::Debug);
    rig.wait_for_status("the stop", is_stopped);

    let (_, launching) = launched.lock().unwrap().clone().unwrap();
    assert_eq!(launching, json!({ "program": "/q", "args": ["z"] }));
    assert!(
        rig.said_has(".trcode/launch.toml, debug entry 1: hello does not allow these settings, so they were dropped: buildFlags"),
        "{:?}",
        rig.said()
    );
}

#[test]
fn a_problem_in_a_debug_entry_is_said_when_the_file_is_read_and_the_entry_is_left_out() {
    let rig = with_launch_file(
        &hello(MANIFEST),
        "[[debug]]\nargs = [\"x\"]\n",
        scripted(|_| {}),
    );

    assert!(
        rig.said_has(".trcode/launch.toml: debug entry 1: a `[[debug]]` entry needs a `file`"),
        "{:?}",
        rig.said()
    );
}

#[test]
fn what_a_debug_entry_says_of_the_run_of_a_cargo_program_is_left_out_and_said() {
    let rusty = claiming("rs");
    let mut rig = rig_with_cargo(
        &[Plugin {
            id: "hello",
            manifest: &rusty,
            module: debugger(NOTHING, SETTINGS),
        }],
        true,
        scripted(|_| {}),
        |root| {
            fs::create_dir_all(root.join(".trcode")).unwrap();
            fs::write(
                root.join(".trcode/launch.toml"),
                "[[debug]]\nfile = \"main.rs\"\nargs = [\"x\"]\n",
            )
            .unwrap();
            cargo_with_a_binary(root)
        },
    );
    rig.app.load_run_list_for_test();
    rig.wait_for("the run list", |rig| rig.app.run_list_len() == Some(1));
    let path = rig.root.join("main.rs");
    fs::write(&path, "x\n").unwrap();
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&path)
        .unwrap();

    rig.app.run_action(Action::Debug);

    rig.wait_for("the message", |rig| {
        rig.said_has("debug entry 1 sets args, env or cwd, which a cargo program takes from its [[run]] entry: left out")
    });
    // The plugin is told of the cargo program, with no arguments of the entry.
    rig.wait_for("the plugin to be told", |rig| {
        plugin_heard(rig).contains(r#""target":{"kind":"bin""#)
    });
    assert!(!plugin_heard(&rig).contains(r#""args":["x"]"#));
}

#[test]
fn a_plugin_that_traps_while_the_session_starts_ends_it_at_once() {
    let trapping = Plugin {
        id: "hello",
        manifest: MANIFEST,
        // Traps when it is asked what to build.
        module: Echo::new(First::Echo).traps_on_byte(AT_KIND, b'p').build(),
    };
    let mut rig = rig(&[trapping], true, scripted(|_| {}));

    rig.app.run_action(Action::Debug);

    rig.wait_for("the message", |rig| rig.said_has("hello stopped working"));
    // Nothing waits for it for thirty seconds: Debug can be pressed again.
    rig.app.run_action(Action::Debug);
    assert!(
        !rig.said_has("a debug session is going"),
        "{:?}",
        rig.said()
    );
}
