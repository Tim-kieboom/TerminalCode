//! The plugins that ship with the editor, in the app: on from the first start with no question,
//! listed in the manager and turned off there (and that is remembered), taken the place of by a
//! plugin of the user's with the same id, and not chosen over a user's plugin for the same files.

#![cfg(unix)]

use std::fs;
use std::time::{Duration, Instant};

use crossterm::event::{Event as InputEvent, KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use tokio::sync::mpsc;

use crate::app::App;
use crate::app::state::{AppState, Popup};
use crate::components::prepare_and_render;
use crate::event::Event;
use crate::event::action::Action;
use crate::persist::saved_state::{self, PluginRecord, SavedState};
use crate::plugins::fixtures::{Echo, First};

struct Rig {
    app: App,
    events: mpsc::Receiver<Event>,
    terminal: Terminal<TestBackend>,
    config: tempfile::TempDir,
    root: std::path::PathBuf,
    _project: tempfile::TempDir,
}

/// An app with the plugins that ship with the editor, and `users` as plugins of the user's
/// (their folder name and manifest text; each turned on).
fn started(config: tempfile::TempDir, saved: SavedState, users: &[(&str, &str)]) -> Rig {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    for (id, manifest) in users {
        let folder = config.path().join("plugins").join(id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("manifest.toml"), manifest).unwrap();
        fs::write(folder.join("plugin.wasm"), Echo::new(First::Echo).build()).unwrap();
    }
    let mut state = AppState::default();
    state.open_project(&root).unwrap();
    let (tx, events) = mpsc::channel(1024);
    let app = App::new(state)
        .with_bundled_plugins()
        .with_config_dir(Some(config.path().to_path_buf()))
        .with_saved_state(saved)
        .with_events(tx);
    Rig {
        app,
        events,
        terminal: Terminal::new(TestBackend::new(120, 24)).unwrap(),
        config,
        root,
        _project: project,
    }
}

impl Rig {
    fn pump(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            self.app.handle_event(event);
        }
    }

    fn wait_until(&mut self, what: &str, done: impl Fn(&Rig) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            self.pump();
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn running(&self, id: &str) -> bool {
        self.app.plugin_is_running(id)
    }

    fn remembered(&self) -> SavedState {
        saved_state::load(Some(self.config.path())).0
    }

    fn press(&mut self, code: KeyCode) {
        self.app
            .handle_input(InputEvent::Key(KeyEvent::new(code, KeyModifiers::NONE)));
    }

    fn screen(&mut self) -> String {
        let app = &mut self.app;
        self.terminal
            .draw(|frame| prepare_and_render(frame, app.state_mut()))
            .unwrap();
        self.terminal.backend().to_string()
    }
}

fn user_debugger(id: &str) -> String {
    format!(
        "id = \"{id}\"\nversion = \"0.1.0\"\nabi = \"1.16\"\nwasm = \"plugin.wasm\"\nview = false\ncapabilities = [\"debug.adapter\"]\n\
         [debugger]\nextensions = [\"rs\"]\ncommand = [\"my-adapter\"]\nlaunch_keys = [\"program\"]\n"
    )
}

fn turned_on(adapter: &str) -> PluginRecord {
    PluginRecord {
        enabled: true,
        capabilities: vec!["debug.adapter".to_owned()],
        adapter: adapter.to_owned(),
        ..PluginRecord::default()
    }
}

#[test]
fn the_plugins_that_ship_with_the_editor_run_from_the_first_start_and_nobody_is_asked() {
    let mut rig = started(tempfile::tempdir().unwrap(), SavedState::default(), &[]);

    rig.wait_until("the Rust debugger", |rig| rig.running("rust-debug"));

    assert!(!matches!(rig.app.state().popup(), Popup::Confirm(_)));
}

#[test]
fn the_list_shows_it_as_bundled_and_it_is_turned_off_there_and_stays_off() {
    let mut rig = started(tempfile::tempdir().unwrap(), SavedState::default(), &[]);
    rig.wait_until("the Rust debugger", |rig| rig.running("rust-debug"));
    rig.app.run_action(Action::ShowPlugins);
    rig.wait_until("the list", |rig| {
        matches!(rig.app.state().popup(), Popup::PluginList(_))
    });
    let listed = rig.screen();
    assert!(listed.contains("Rust Debugger"), "{listed}");
    assert!(listed.contains("bundled"), "{listed}");

    rig.press(KeyCode::Char(' '));

    assert!(!rig.running("rust-debug"));
    assert_eq!(
        rig.remembered()
            .plugin("rust-debug")
            .map(|record| record.enabled),
        Some(false)
    );
    // The next start: it was turned off, and it is not turned on again.
    let remembered = rig.remembered();
    let mut next = started(rig.config, remembered, &[]);
    next.pump();
    std::thread::sleep(Duration::from_millis(300));
    next.pump();
    assert!(!next.running("rust-debug"));
    // And on again from the list.
    next.app.run_action(Action::ShowPlugins);
    next.wait_until("the list", |rig| {
        matches!(rig.app.state().popup(), Popup::PluginList(_))
    });
    next.press(KeyCode::Char(' '));
    assert!(
        next.running("rust-debug"),
        "no question for a bundled plugin"
    );
}

#[test]
fn a_bundled_plugin_cannot_be_removed_and_says_how_to_turn_it_off() {
    let mut rig = started(tempfile::tempdir().unwrap(), SavedState::default(), &[]);
    rig.wait_until("the Rust debugger", |rig| rig.running("rust-debug"));
    rig.app.run_action(Action::ShowPlugins);
    rig.wait_until("the list", |rig| {
        matches!(rig.app.state().popup(), Popup::PluginList(_))
    });

    rig.press(KeyCode::Char('x'));

    assert!(
        rig.app
            .state()
            .latest_notification()
            .is_some_and(|said| said.contains("ships with the editor and cannot be removed")),
        "{:?}",
        rig.app.state().latest_notification()
    );
    assert!(rig.running("rust-debug"));
}

#[test]
fn a_plugin_of_the_users_with_the_id_of_a_bundled_one_takes_its_place() {
    let mut saved = SavedState::default();
    saved.set_plugin("rust-debug", turned_on("my-adapter"));
    let mut rig = started(
        tempfile::tempdir().unwrap(),
        saved,
        &[("rust-debug", &user_debugger("rust-debug"))],
    );

    rig.wait_until("the plugin", |rig| rig.running("rust-debug"));

    let installed = rig.app.installed_plugin_for_test("rust-debug").unwrap();
    assert!(
        installed.bundled.is_none(),
        "the user's folder, not the editor's"
    );
    assert_eq!(
        installed.manifest.debugger.as_ref().unwrap().command,
        ["my-adapter"]
    );
}

#[test]
fn a_debugger_of_the_users_is_chosen_over_the_bundled_one_for_the_same_files() {
    let mut saved = SavedState::default();
    saved.set_plugin("my-rust", turned_on("my-adapter"));
    let mut rig = started(
        tempfile::tempdir().unwrap(),
        saved,
        &[("my-rust", &user_debugger("my-rust"))],
    );
    rig.wait_until("both", |rig| {
        rig.running("rust-debug") && rig.running("my-rust")
    });
    let file = rig.root.join("main.rs");
    fs::write(&file, "fn main() {}\n").unwrap();
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&file)
        .unwrap();

    let chosen = rig.app.debugger_for_start_for_test();

    assert_eq!(chosen, Ok(Some(("my-rust".into(), false))));
}

#[test]
fn with_only_the_bundled_one_for_a_kind_of_file_it_is_the_one() {
    let mut rig = started(tempfile::tempdir().unwrap(), SavedState::default(), &[]);
    rig.wait_until("the Rust debugger", |rig| rig.running("rust-debug"));
    let file = rig.root.join("main.rs");
    fs::write(&file, "fn main() {}\n").unwrap();
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&file)
        .unwrap();

    let chosen = rig.app.debugger_for_start_for_test();

    assert_eq!(chosen, Ok(Some(("rust-debug".into(), false))));
}

#[test]
fn two_of_the_users_for_the_same_files_are_still_told_and_the_bundled_one_is_not_counted() {
    let mut saved = SavedState::default();
    saved.set_plugin("mine-a", turned_on("my-adapter"));
    saved.set_plugin("mine-b", turned_on("my-adapter"));
    let mut rig = started(
        tempfile::tempdir().unwrap(),
        saved,
        &[
            ("mine-a", &user_debugger("mine-a")),
            ("mine-b", &user_debugger("mine-b")),
        ],
    );
    rig.wait_until("all", |rig| {
        rig.running("rust-debug") && rig.running("mine-a") && rig.running("mine-b")
    });
    let file = rig.root.join("main.rs");
    fs::write(&file, "fn main() {}\n").unwrap();
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&file)
        .unwrap();

    let chosen = rig.app.debugger_for_start_for_test();

    let told = chosen.unwrap_err();
    assert!(told.contains("mine-a, mine-b"), "{told}");
    assert!(!told.contains("rust-debug"), "{told}");
}
