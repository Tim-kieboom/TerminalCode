//! The plugin manager popup: the plugins of the index and the ones in the plugins
//! folder, installing, updating and removing with a server on this machine standing
//! in for GitHub, and the questions that come after a download.

use std::collections::HashMap;
use std::fs;
use std::time::{Duration, Instant};

use crossterm::event::{Event as InputEvent, KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use crate::app::App;
use crate::app::state::{AppState, Popup};
use crate::buffer::Buffer;
use crate::components::editor::Editor;
use crate::components::prepare_and_render;
use crate::event::Event;
use crate::event::action::Action;
use crate::persist::saved_state::{self, Place, PluginRecord, SavedState};
use crate::plugins::fixtures::{Echo, First};
use crate::plugins::index::Index;
use crate::plugins::install::{self, JobEvent, Policy};
use crate::plugins::manifest::Host;
use crate::plugins::tests::install::{Reply, serve};
use crate::ui::layout::LayoutTree;
use crate::ui::{ComponentKind, PluginViewId};

const LAYOUT: &str = "Col([Row([Fixed(30, SideBar(views: [Explorer])), Col([Pane(view: Editor), \
                      Fixed(8, BottomBar(views: [Terminal]))])])])";

fn module() -> Vec<u8> {
    Echo::new(First::Echo).build()
}

fn manifest_text(version: &str, extra: &str) -> String {
    format!(
        "id = \"echo\"\nname = \"Echo\"\nversion = \"{version}\"\nabi = \"1.2\"\nwasm = \"plugin.wasm\"\n{extra}"
    )
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A server with the index and the plugin `echo` at `version`; the index says the
/// module has the hash `promised` (the real one when `None`).
fn server(version: &str, extra: &str, promised: Option<String>, requires: &str) -> String {
    server_of(version, extra, promised, requires, false, None)
}

/// The README the servers of the tests give for `echo`.
const README: &str = "# Echo\n\nSays **what it is told**.\n\n```\nsome code\n```\n";

fn server_of(
    version: &str,
    extra: &str,
    promised: Option<String>,
    requires: &str,
    with_readme: bool,
    description: Option<&str>,
) -> String {
    let module = module();
    // The address is only known once the server runs, and the index names it.
    let routes: HashMap<&'static str, Reply> = HashMap::from([
        (
            "/manifest.toml",
            Reply::Body(manifest_text(version, extra).into_bytes()),
        ),
        ("/plugin.wasm", Reply::Body(module.clone())),
        ("/README.md", Reply::Body(README.as_bytes().to_vec())),
    ]);
    let routes = match description {
        Some(text) => {
            let mut routes = routes;
            routes.insert("/description.md", Reply::Body(text.as_bytes().to_vec()));
            routes
        }
        None => routes,
    };
    let address = serve(routes);
    let readme = match with_readme {
        true => format!(r#","readme":"{address}/README.md""#),
        false => String::new(),
    };
    let promised = promised.unwrap_or_else(|| hash(&module));
    let index = format!(
        r#"{{"format":1,"plugins":[{{"id":"echo","name":"Echo","description":"Says what it is told","version":"{version}","manifest":"{address}/manifest.toml","module":"{address}/plugin.wasm","sha256":"{promised}","abi":"1.2"{requires}{readme}}}]}}"#
    );
    // A second server for the index, since it names the first.
    serve(HashMap::from([(
        "/index.json",
        Reply::Body(index.into_bytes()),
    )])) + "/index.json"
}

/// An official index with no plugins in it.
fn empty_official() -> String {
    serve(HashMap::from([(
        "/index.json",
        Reply::Body(br#"{"format":1,"plugins":[]}"#.to_vec()),
    )])) + "/index.json"
}

struct Rig {
    app: App,
    events: mpsc::Receiver<Event>,
    terminal: Terminal<TestBackend>,
    config: tempfile::TempDir,
}

fn rig(index_url: String, saved: SavedState, before: impl FnOnce(&std::path::Path)) -> Rig {
    let config = tempfile::tempdir().unwrap();
    before(config.path());
    let mut state = AppState::new(Editor::new(Buffer::from_text("")));
    state.set_layout(LayoutTree::from_ron(LAYOUT).unwrap());
    let (tx, events) = mpsc::channel(1024);
    let app = App::new(state)
        .with_config_dir(Some(config.path().to_path_buf()))
        .with_saved_state(saved)
        .with_plugin_source(index_url)
        .with_events(tx);
    Rig {
        app,
        events,
        terminal: Terminal::new(TestBackend::new(140, 30)).unwrap(),
        config,
    }
}

impl Rig {
    fn screen(&mut self) -> String {
        let app = &mut self.app;
        self.terminal
            .draw(|frame| prepare_and_render(frame, app.state_mut()))
            .unwrap();
        self.terminal.backend().to_string()
    }

    fn pump(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            self.app.handle_event(event);
        }
    }

    fn wait_until(&mut self, what: &str, done: impl Fn(&mut Rig) -> bool) {
        // Under the minute after which nextest kills the test, so that this message is the one seen.
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            self.pump();
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_for_text(&mut self, text: &str) {
        let text = text.to_owned();
        self.wait_until(&format!("`{text}` on the screen"), |rig| {
            rig.screen().contains(&text)
        });
    }

    fn press(&mut self, code: KeyCode) {
        self.app
            .handle_input(InputEvent::Key(KeyEvent::new(code, KeyModifiers::NONE)));
    }

    fn type_text(&mut self, text: &str) {
        for letter in text.chars() {
            self.press(KeyCode::Char(letter));
        }
    }

    fn open_manager(&mut self) {
        self.app.run_action(Action::ShowPlugins);
    }

    fn popup_is(&self, check: impl Fn(&Popup) -> bool) -> bool {
        check(self.app.state().popup())
    }

    fn asking(&self) -> bool {
        self.popup_is(|popup| matches!(popup, Popup::Confirm(_)))
    }

    fn menu_open(&self) -> bool {
        self.popup_is(|popup| matches!(popup, Popup::Menu(_)))
    }

    fn folder(&self) -> std::path::PathBuf {
        self.config.path().join("plugins/echo")
    }

    fn remembered(&self) -> SavedState {
        saved_state::load(Some(self.config.path())).0
    }

    fn notification(&self) -> Option<String> {
        self.app.state().latest_notification().map(str::to_owned)
    }

    fn running(&self) -> bool {
        self.app
            .state()
            .plugin_view(&PluginViewId::new("echo"))
            .is_some()
    }

    /// Opens the manager, waits for the index and installs `echo` from it.
    fn install_echo(&mut self) {
        self.open_manager();
        self.wait_for_text("not installed");
        self.type_text("i");
    }
}

fn record(enabled: bool, place: Option<Place>) -> PluginRecord {
    PluginRecord {
        enabled,
        capabilities: Vec::new(),
        place,
        file_types: Vec::new(),
        own_thread: false,
        run: Vec::new(),
        adapter: String::new(),
    }
}

fn saved(record: PluginRecord) -> SavedState {
    let mut saved = SavedState::default();
    saved.set_plugin("echo", record);
    saved
}

fn nothing(_: &std::path::Path) {}

/// Puts `echo` at `version` in the plugins folder the way the manager would.
fn installed_by_the_manager(version: &'static str) -> impl FnOnce(&std::path::Path) {
    move |config| {
        let index_url = server(version, "", None, "");
        let index = install::fetch_index(
            &index_url,
            Policy::local(&["127.0.0.1"]),
            None,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        let dir = config.join("plugins");
        fs::create_dir_all(&dir).unwrap();
        install::install(
            &index.entries[0],
            &dir,
            Host::THIS,
            Policy::local(&["127.0.0.1"]),
            &std::sync::atomic::AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
    }
}

// --- the list ---

#[test]
fn the_list_shows_the_plugins_of_the_index_with_their_state() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        SavedState::default(),
        nothing,
    );

    rig.open_manager();
    rig.wait_for_text("Echo 1.0.0");

    let screen = rig.screen();
    assert!(screen.contains("not installed"), "{screen}");
    assert!(screen.contains("Says what it is told"), "{screen}");
}

#[test]
fn the_list_shows_the_tags_of_an_entry_and_leaves_out_the_ones_it_does_not_know() {
    let index = server("1.0.0", "", None, r#","tags":["syntax","Rust","official"]"#);
    let mut rig = rig(index, SavedState::default(), nothing);

    rig.open_manager();
    rig.wait_for_text("Echo 1.0.0");

    let screen = rig.screen();
    assert!(screen.contains("#syntax #rust"), "{screen}");
    assert!(!screen.contains("official"), "{screen}");
}

#[test]
fn an_installed_plugin_shows_the_tags_of_its_manifest_over_those_of_the_index() {
    // The manifest on disk says git; the index of the list, which is newer, says rust.
    let on_disk = move |config: &std::path::Path| {
        let index_url = server("1.0.0", "tags = [\"git\"]\n", None, "");
        let index = install::fetch_index(
            &index_url,
            Policy::local(&["127.0.0.1"]),
            None,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        let dir = config.join("plugins");
        fs::create_dir_all(&dir).unwrap();
        install::install(
            &index.entries[0],
            &dir,
            Host::THIS,
            Policy::local(&["127.0.0.1"]),
            &std::sync::atomic::AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
    };
    let listed = server("1.0.0", "", None, r#","tags":["rust"]"#);
    let mut rig = rig(listed, SavedState::default(), on_disk);

    rig.open_manager();
    rig.wait_for_text("Echo 1.0.0");

    let screen = rig.screen();
    assert!(screen.contains("#git"), "{screen}");
    assert!(!screen.contains("#rust"), "{screen}");
}

#[test]
fn an_installed_plugin_whose_manifest_has_no_tags_shows_those_of_the_index() {
    let listed = server("1.0.0", "", None, r#","tags":["rust"]"#);
    let mut rig = rig(
        listed,
        SavedState::default(),
        installed_by_the_manager("1.0.0"),
    );

    rig.open_manager();

    // The installed row is there at once; the tags come with the list of the index.
    rig.wait_for_text("#rust");
}

#[test]
fn what_needs_a_newer_editor_is_shown_dim_with_what_it_needs_and_is_not_downloaded() {
    let index = server("1.0.0", "", None, r#","requires":"9.0.0""#);
    let mut rig = rig(index, SavedState::default(), nothing);
    rig.open_manager();
    rig.wait_for_text("needs TerminalCode 9.0.0");

    rig.press(KeyCode::Enter);

    assert!(
        rig.notification()
            .unwrap()
            .contains("needs TerminalCode 9.0.0")
    );
    assert!(!rig.folder().exists());
}

#[test]
fn an_index_that_cannot_be_fetched_says_so_and_the_list_goes_on() {
    let mut rig = rig(
        "http://127.0.0.1:1/index.json".to_owned(),
        SavedState::default(),
        nothing,
    );

    rig.open_manager();
    rig.wait_for_text("offline, showing the list known so far");

    assert!(matches!(rig.app.state().popup(), Popup::PluginList(_)));
}

#[test]
fn the_index_that_was_fetched_is_kept_for_the_next_time() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        SavedState::default(),
        nothing,
    );
    rig.open_manager();
    rig.wait_for_text("Echo 1.0.0");

    let cached = fs::read_to_string(rig.config.path().join("plugin-index.json")).unwrap();

    assert!(Index::parse(&cached).is_ok());
    assert!(cached.contains("\"echo\""));
}

// --- install ---

#[test]
fn installing_downloads_then_asks_what_it_may_do_then_where_it_goes() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        SavedState::default(),
        nothing,
    );
    rig.install_echo();

    rig.wait_until("the question about what it may do", |rig| rig.asking());
    assert!(rig.folder().join("installed.json").is_file());
    assert!(rig.folder().join("plugin.wasm").is_file());
    assert!(!rig.running(), "it does not run before the answer");

    rig.press(KeyCode::Char('y'));
    rig.wait_until("the question about where", |rig| rig.menu_open());
    assert!(rig.screen().contains("Put echo in the popup"));
    // The fourth place: the popup.
    rig.press(KeyCode::Down);
    rig.press(KeyCode::Down);
    rig.press(KeyCode::Down);
    rig.press(KeyCode::Enter);

    rig.wait_until("the plugin's popup", |rig| {
        rig.popup_is(|popup| matches!(popup, Popup::PluginView(_)))
    });
    let remembered = rig.remembered();
    let record = remembered.plugin("echo").unwrap();
    assert!(record.enabled);
    assert_eq!(record.place, Some(Place::Popup));
}

#[test]
fn a_module_that_is_not_the_one_the_index_promised_writes_nothing() {
    let wrong = hash(b"another module");
    let mut rig = rig(
        server("1.0.0", "", Some(wrong), ""),
        SavedState::default(),
        nothing,
    );
    rig.install_echo();

    rig.wait_until("the refusal", |rig| {
        rig.notification()
            .is_some_and(|text| text.contains("does not match what the index promised"))
    });

    assert!(!rig.folder().exists());
    assert!(matches!(rig.app.state().popup(), Popup::PluginList(_)));
    assert!(!rig.asking());
}

#[test]
fn a_stop_during_the_download_installs_nothing_and_goes_back_to_the_list() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        SavedState::default(),
        nothing,
    );
    rig.open_manager();
    rig.wait_for_text("not installed");

    rig.app.handle_event(Event::PluginJob(JobEvent::Done {
        id: "echo".into(),
        update: false,
        result: Err("stopped".to_owned()),
        tampered: false,
    }));

    assert!(
        rig.notification()
            .unwrap()
            .contains("stopped, nothing was installed")
    );
    assert!(matches!(rig.app.state().popup(), Popup::PluginList(_)));
    assert!(!rig.folder().exists());
}

#[test]
fn saying_no_to_what_it_may_do_leaves_it_installed_and_off_and_asks_nothing_more() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        SavedState::default(),
        nothing,
    );
    rig.install_echo();
    rig.wait_until("the question", |rig| rig.asking());

    rig.press(KeyCode::Esc);

    assert!(rig.folder().is_dir(), "installed");
    assert!(!rig.running());
    assert!(!rig.menu_open(), "no question about where");
    assert!(!rig.remembered().plugin("echo").unwrap().enabled);
}

#[test]
fn cancelling_the_placement_leaves_it_on_and_not_placed_until_place_asks_again() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        SavedState::default(),
        nothing,
    );
    rig.install_echo();
    rig.wait_until("the question", |rig| rig.asking());
    rig.press(KeyCode::Char('y'));
    rig.wait_until("the question about where", |rig| rig.menu_open());

    rig.press(KeyCode::Esc);

    assert!(!rig.menu_open());
    rig.wait_until("the plugin", |rig| rig.running());
    let remembered = rig.remembered();
    assert_eq!(remembered.plugin("echo").unwrap().place, None);
    assert!(
        rig.app
            .state()
            .layout()
            .bar_views(&ComponentKind::Plugin(PluginViewId::new("echo")))
            .is_none()
    );

    rig.open_manager();
    rig.wait_for_text("on · not placed");
    rig.type_text("p");
    assert!(rig.menu_open(), "Place asks again");
    rig.press(KeyCode::Enter);
    assert_eq!(
        rig.remembered().plugin("echo").unwrap().place,
        Some(Place::Explorer)
    );
    assert!(
        rig.app
            .state()
            .layout()
            .bar_views(&ComponentKind::Plugin(PluginViewId::new("echo")))
            .is_some()
    );
}

#[test]
fn a_folder_of_the_users_own_is_not_installed_over() {
    let own = |config: &std::path::Path| {
        let dir = config.join("plugins/echo");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("manifest.toml"), manifest_text("0.0.1", "")).unwrap();
        fs::write(dir.join("plugin.wasm"), module()).unwrap();
    };
    let mut rig = rig(server("1.0.0", "", None, ""), SavedState::default(), own);
    rig.open_manager();
    rig.wait_for_text("local");

    rig.type_text("i");
    assert!(rig.notification().unwrap().contains("one of your own"));

    rig.type_text("x");
    assert!(rig.notification().unwrap().contains("does not remove it"));
    assert!(!rig.asking());
    assert!(rig.folder().join("manifest.toml").is_file());
}

// --- update ---

#[test]
fn an_update_is_offered_asked_about_and_the_new_version_runs() {
    let mut rig = rig(
        server("2.0.0", "", None, ""),
        saved(record(true, Some(Place::Explorer))),
        installed_by_the_manager("1.0.0"),
    );
    rig.open_manager();
    rig.wait_for_text("update 2.0.0 available");
    assert!(rig.screen().contains("Echo 1.0.0"));

    rig.type_text("i");
    assert!(rig.asking(), "asked first");
    rig.press(KeyCode::Char('y'));

    rig.wait_until("the new version", |rig| {
        fs::read_to_string(rig.folder().join("manifest.toml"))
            .is_ok_and(|text| text.contains("2.0.0"))
    });
    rig.wait_until("the list again", |rig| {
        rig.app
            .state()
            .latest_notification()
            .is_some_and(|text| text.contains("is now 2.0.0"))
    });
    rig.wait_until("the new version to run", |rig| rig.running());
}

#[test]
fn saying_no_to_an_update_changes_nothing() {
    let mut rig = rig(
        server("2.0.0", "", None, ""),
        SavedState::default(),
        installed_by_the_manager("1.0.0"),
    );
    rig.open_manager();
    rig.wait_for_text("update 2.0.0 available");
    rig.type_text("i");

    rig.press(KeyCode::Esc);

    assert!(
        fs::read_to_string(rig.folder().join("manifest.toml"))
            .unwrap()
            .contains("1.0.0")
    );
    assert!(matches!(rig.app.state().popup(), Popup::PluginList(_)));
}

// --- remove ---

#[test]
fn removing_deletes_the_folder_stops_the_plugin_and_keeps_what_was_decided() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        saved(record(true, Some(Place::Explorer))),
        installed_by_the_manager("1.0.0"),
    );
    rig.wait_until("the plugin", |rig| rig.running());
    rig.open_manager();
    rig.wait_for_text("Echo 1.0.0");

    rig.type_text("x");
    assert!(rig.asking());
    assert!(rig.folder().is_dir(), "not before the answer");
    rig.press(KeyCode::Char('y'));

    assert!(!rig.folder().exists());
    assert!(!rig.running());
    assert!(matches!(rig.app.state().popup(), Popup::PluginList(_)));
    assert!(
        rig.app
            .state()
            .layout()
            .bar_views(&ComponentKind::Plugin(PluginViewId::new("echo")))
            .is_none(),
        "no tab is left for a plugin that is gone"
    );
}

#[test]
fn installing_again_after_a_removal_brings_it_back_as_it_was() {
    let mut saved_record = record(true, Some(Place::Bottom));
    saved_record.capabilities = Vec::new();
    let mut rig = rig(server("1.0.0", "", None, ""), saved(saved_record), nothing);
    rig.install_echo();

    rig.wait_until("the plugin", |rig| rig.running());
    assert!(!rig.asking(), "it was allowed before: nothing to ask");
    assert!(!rig.menu_open(), "and it was placed before");
    assert!(
        rig.app
            .state()
            .layout()
            .bar_views(&ComponentKind::Plugin(PluginViewId::new("echo")))
            .is_some()
    );
}

#[test]
fn a_plugin_whose_folder_was_deleted_by_hand_is_stopped_when_the_manager_opens() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        saved(record(true, Some(Place::Explorer))),
        installed_by_the_manager("1.0.0"),
    );
    rig.wait_until("the plugin", |rig| rig.running());
    let bar = |rig: &Rig| {
        rig.app
            .state()
            .layout()
            .bar_views(&ComponentKind::Plugin(PluginViewId::new("echo")))
            .is_some()
    };
    assert!(bar(&rig), "its tab is there while it runs");

    fs::remove_dir_all(rig.folder()).unwrap();
    rig.open_manager();

    assert!(!bar(&rig), "no tab for a plugin that is gone");
    assert!(!rig.running());
    assert!(
        rig.notification()
            .unwrap()
            .contains("is gone from the plugins folder")
    );
}

// --- the palette ---

#[test]
fn a_plugin_in_a_popup_is_opened_from_the_palette() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        saved(record(true, Some(Place::Popup))),
        installed_by_the_manager("1.0.0"),
    );
    rig.wait_until("the plugin", |rig| rig.running());

    rig.press(KeyCode::F(1));
    rig.type_text("plugins: open");
    assert!(rig.screen().contains("plugins: open echo"));
    rig.press(KeyCode::Enter);

    assert!(rig.popup_is(|popup| matches!(popup, Popup::PluginView(_))));
}

#[test]
fn esc_stops_a_download_that_hangs_and_nothing_is_installed() {
    let module = module();
    let address = serve(HashMap::from([
        (
            "/manifest.toml",
            Reply::Body(manifest_text("1.0.0", "").into_bytes()),
        ),
        ("/plugin.wasm", Reply::Hang),
    ]));
    let index = format!(
        r#"{{"format":1,"plugins":[{{"id":"echo","name":"Echo","version":"1.0.0","manifest":"{address}/manifest.toml","module":"{address}/plugin.wasm","sha256":"{}","abi":"1.2"}}]}}"#,
        hash(&module)
    );
    let index_url = serve(HashMap::from([(
        "/index.json",
        Reply::Body(index.into_bytes()),
    )])) + "/index.json";
    let mut rig = rig(index_url, SavedState::default(), nothing);
    rig.install_echo();
    rig.wait_for_text("echo: downloading the module (esc stops)");

    rig.press(KeyCode::Esc);
    rig.press(KeyCode::Char('x'));
    assert!(
        matches!(rig.app.state().popup(), Popup::PluginList(_)),
        "keys do nothing while it works, and esc stops it instead of closing the list"
    );

    rig.wait_until("the stop", |rig| {
        rig.notification()
            .is_some_and(|text| text.contains("stopped, nothing was installed"))
    });
    assert!(!rig.folder().exists());
    assert!(!rig.screen().contains("esc stops"));
}

// --- extra sources ---

#[test]
fn a_plugin_of_a_source_is_listed_with_where_it_comes_from_and_installing_asks_first() {
    let source = server("1.0.0", "", None, "");
    let mut rig = rig(empty_official(), SavedState::default(), nothing);
    rig.app.settings_mut().plugin_sources = vec![source.clone()];

    rig.open_manager();
    rig.wait_for_text("Echo 1.0.0");
    let screen = rig.screen();
    assert!(screen.contains("not installed"), "{screen}");
    assert!(screen.contains("127.0.0.1"), "{screen}");
    assert!(screen.contains("not official"), "{screen}");

    rig.type_text("i");
    assert!(
        rig.asking(),
        "a source's plugin is asked about before it is downloaded"
    );
    assert!(!rig.folder().exists());
    let screen = rig.screen();
    assert!(screen.contains("not an official plugin"), "{screen}");
    assert!(screen.contains("Module sha256"), "{screen}");

    rig.press(KeyCode::Char('y'));
    rig.wait_until("the plugin installed", |rig| {
        rig.folder().join("installed.json").is_file()
    });
    let marker = install::marker(&rig.folder()).unwrap();
    assert_eq!(marker.entry.source.as_deref(), Some(source.as_str()));
}

#[test]
fn saying_no_to_a_source_downloads_nothing() {
    let mut rig = rig(empty_official(), SavedState::default(), nothing);
    rig.app.settings_mut().plugin_sources = vec![server("1.0.0", "", None, "")];
    rig.open_manager();
    rig.wait_for_text("Echo 1.0.0");

    rig.type_text("i");
    rig.press(KeyCode::Char('n'));

    assert!(!rig.asking());
    assert!(!rig.folder().exists());
    assert!(rig.popup_is(|popup| matches!(popup, Popup::PluginList(_))));
}

#[test]
fn a_source_cannot_replace_an_official_plugin_and_the_list_says_so() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        SavedState::default(),
        nothing,
    );
    rig.app.settings_mut().plugin_sources = vec![server("2.0.0", "", None, "")];

    rig.open_manager();
    rig.wait_for_text("left out, the name is taken: echo");

    let screen = rig.screen();
    assert!(screen.contains("Echo 1.0.0"), "{screen}");
    assert!(!screen.contains("Echo 2.0.0"), "{screen}");
}

#[test]
fn a_source_that_cannot_be_fetched_is_named_and_the_rest_is_listed() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        SavedState::default(),
        nothing,
    );
    rig.app.settings_mut().plugin_sources = vec!["http://127.0.0.1:1/index.json".to_owned()];

    rig.open_manager();
    rig.wait_for_text("source 127.0.0.1:1");
    rig.wait_for_text("Echo 1.0.0");
}

#[test]
fn the_official_index_named_as_a_source_is_one_fetch_and_stays_official() {
    let official = server("1.0.0", "", None, "");
    let mut rig = rig(official.clone(), SavedState::default(), nothing);
    rig.app.settings_mut().plugin_sources = vec![official];

    rig.open_manager();
    rig.wait_for_text("Echo 1.0.0");
    rig.pump();

    let screen = rig.screen();
    assert!(!screen.contains("left out"), "{screen}");
    assert!(!screen.contains("not official"), "{screen}");
    rig.type_text("i");
    // The first question is what it may do, after the download: none came before it.
    rig.wait_until("the question about what it may do", |rig| rig.asking());
    assert!(
        !rig.screen().contains("not an official plugin"),
        "an official plugin is not asked about as a source's"
    );
}

#[test]
fn a_row_starts_with_a_symbol_for_what_the_plugin_is() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        SavedState::default(),
        nothing,
    );
    rig.open_manager();
    rig.wait_for_text("+ Echo 1.0.0");

    let mut rig = rig_installed_and_on();
    rig.open_manager();
    rig.wait_for_text("● Echo 1.0.0");
    assert!(rig.screen().contains("on · popup"));
}

fn rig_installed_and_on() -> Rig {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        saved(record(true, Some(Place::Popup))),
        installed_by_the_manager("1.0.0"),
    );
    rig.wait_until("the plugin", |rig| rig.running());
    rig
}

fn list_is_open(rig: &Rig) -> bool {
    rig.popup_is(|popup| matches!(popup, Popup::PluginList(_)))
}

/// A plugin installed by the manager and off, with the list open on it.
fn off_in_the_list() -> Rig {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        SavedState::default(),
        installed_by_the_manager("1.0.0"),
    );
    rig.open_manager();
    rig.wait_for_text("○ Echo 1.0.0");
    rig
}

#[test]
fn the_list_comes_back_after_the_questions_of_turning_a_plugin_on() {
    let mut rig = off_in_the_list();

    rig.press(KeyCode::Enter);
    assert!(rig.asking());
    assert!(!list_is_open(&rig), "a question cannot open over the list");

    rig.press(KeyCode::Char('y'));
    rig.wait_until("the question about where", |rig| rig.menu_open());
    assert!(!list_is_open(&rig));
    rig.press(KeyCode::Enter);

    assert!(list_is_open(&rig), "the list is where the user was");
    rig.wait_for_text("● Echo 1.0.0");
}

#[test]
fn the_list_comes_back_when_the_question_is_refused() {
    let mut rig = off_in_the_list();
    rig.press(KeyCode::Enter);
    rig.press(KeyCode::Char('n'));
    assert!(list_is_open(&rig));
    rig.wait_for_text("○ Echo 1.0.0");
}

#[test]
fn the_list_comes_back_when_the_placement_is_cancelled() {
    let mut rig = off_in_the_list();
    rig.press(KeyCode::Enter);
    rig.press(KeyCode::Char('y'));
    rig.wait_until("the question about where", |rig| rig.menu_open());
    rig.press(KeyCode::Esc);
    assert!(list_is_open(&rig));
}

#[test]
fn opening_a_plugin_from_the_list_does_not_bring_the_list_back() {
    let mut rig = rig_installed_and_on();
    rig.open_manager();
    rig.wait_for_text("● Echo 1.0.0");
    rig.press(KeyCode::Enter);
    assert!(rig.popup_is(|popup| matches!(popup, Popup::PluginView(_))));
    rig.press(KeyCode::Esc);
    assert!(!list_is_open(&rig));
}

// --- about, update all ---

#[test]
fn d_opens_what_the_plugin_says_about_itself_with_its_readme_and_esc_goes_back() {
    let mut rig = rig(
        server_of("1.0.0", "", None, "", true, None),
        SavedState::default(),
        nothing,
    );
    rig.open_manager();
    rig.wait_for_text("+ Echo 1.0.0");

    rig.type_text("d");
    assert!(rig.popup_is(|popup| matches!(popup, Popup::PluginReadme(_))));
    rig.wait_for_text("Says what it is told.");
    let screen = rig.screen();
    assert!(screen.contains("An official plugin."), "{screen}");
    assert!(screen.contains("some code"), "{screen}");
    assert!(!screen.contains("**"), "{screen}");

    rig.press(KeyCode::Esc);
    assert!(list_is_open(&rig));
    rig.wait_for_text("+ Echo 1.0.0");
}

#[test]
fn a_plugin_that_lists_no_readme_says_so() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        SavedState::default(),
        nothing,
    );
    rig.open_manager();
    rig.wait_for_text("+ Echo 1.0.0");
    rig.type_text("d");
    rig.wait_for_text("no README is listed");
}

#[test]
fn a_readme_that_cannot_be_fetched_says_why() {
    let nowhere = r#","readme":"http://127.0.0.1:1/README.md""#;
    let mut rig = rig(
        server("1.0.0", "", None, nowhere),
        SavedState::default(),
        nothing,
    );
    rig.open_manager();
    rig.wait_for_text("+ Echo 1.0.0");
    rig.type_text("d");
    rig.wait_for_text("The description could not be fetched");
}

#[test]
fn shift_i_updates_every_plugin_that_has_a_newer_version_after_asking() {
    let mut rig = rig(
        server("2.0.0", "", None, ""),
        saved(record(true, Some(Place::Explorer))),
        installed_by_the_manager("1.0.0"),
    );
    rig.open_manager();
    rig.wait_for_text("update 2.0.0 available");

    rig.app.handle_input(InputEvent::Key(KeyEvent::new(
        KeyCode::Char('I'),
        KeyModifiers::SHIFT,
    )));
    assert!(rig.asking());
    let question = rig.screen();
    assert!(question.contains("Update 1 plugin?"), "{question}");
    assert!(question.contains("1.0.0 -> 2.0.0"), "{question}");
    rig.press(KeyCode::Char('y'));

    rig.wait_until("the new version", |rig| {
        fs::read_to_string(rig.folder().join("manifest.toml"))
            .is_ok_and(|text| text.contains("2.0.0"))
    });
    rig.wait_until("the plugin to run again", |rig| rig.running());
}

#[test]
fn shift_i_with_everything_up_to_date_says_so_and_asks_nothing() {
    let mut rig = rig_installed_and_on();
    rig.open_manager();
    rig.wait_for_text("● Echo 1.0.0");
    rig.type_text("I");
    assert!(!rig.asking());
    assert_eq!(
        rig.notification().as_deref(),
        Some("every plugin is up to date")
    );
}

const DESCRIPTION: &str = "# Echo, in short\n\nRepeats **everything** it hears.\n";

#[test]
fn d_shows_description_md_of_the_plugin_before_its_readme() {
    let mut rig = rig(
        server_of("1.0.0", "", None, "", true, Some(DESCRIPTION)),
        SavedState::default(),
        nothing,
    );
    rig.open_manager();
    rig.wait_for_text("+ Echo 1.0.0");

    rig.type_text("d");

    rig.wait_for_text("Repeats everything it hears.");
    assert!(!rig.screen().contains("Says what it is told."));
}

#[test]
fn an_installed_plugin_shows_the_description_that_came_with_it_without_the_network() {
    let mut rig = rig(
        server_of("1.0.0", "", None, "", true, Some(DESCRIPTION)),
        SavedState::default(),
        nothing,
    );
    rig.install_echo();
    rig.wait_until("the question about what it may do", |rig| rig.asking());
    assert!(rig.folder().join("description.md").is_file());
    rig.press(KeyCode::Char('n'));
    rig.wait_for_text("○ Echo 1.0.0");

    // Somebody replaced it on disk, so that only the file can be what is shown.
    fs::write(rig.folder().join("description.md"), "From the folder.\n").unwrap();
    rig.type_text("d");

    assert!(rig.screen().contains("From the folder."));
}

#[test]
fn a_plugin_without_a_description_falls_back_to_its_readme() {
    let mut rig = rig(
        server_of("1.0.0", "", None, "", true, None),
        SavedState::default(),
        nothing,
    );
    rig.open_manager();
    rig.wait_for_text("+ Echo 1.0.0");
    rig.type_text("d");
    rig.wait_for_text("Says what it is told.");
}

// --- a key that opens a plugin ---

impl Rig {
    fn press_with(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        self.app
            .handle_input(InputEvent::Key(KeyEvent::new(code, modifiers)));
    }

    fn capturing(&self) -> bool {
        self.popup_is(|popup| matches!(popup, Popup::PluginKey(_)))
    }

    fn keymap_text(&self) -> String {
        fs::read_to_string(self.config.path().join("keymap.toml")).unwrap_or_default()
    }
}

fn running_in_the_list() -> Rig {
    let mut rig = rig_installed_and_on();
    rig.open_manager();
    rig.wait_for_text("● Echo 1.0.0");
    rig
}

#[test]
fn k_asks_for_a_key_and_esc_goes_back_to_the_list() {
    let mut rig = running_in_the_list();
    rig.type_text("k");
    assert!(rig.capturing());
    assert!(rig.screen().contains("Press the key that opens Echo"));

    rig.press(KeyCode::Esc);
    assert!(list_is_open(&rig));
    assert!(rig.keymap_text().is_empty(), "nothing was written");
}

#[test]
fn the_key_pressed_opens_the_plugin_from_then_on_and_is_written_to_the_keymap() {
    let mut rig = running_in_the_list();
    rig.type_text("k");
    rig.press_with(KeyCode::Char('y'), KeyModifiers::ALT);

    assert!(list_is_open(&rig), "back in the list");
    let text = rig.keymap_text();
    assert!(text.contains("[[binding]]"), "{text}");
    assert!(text.contains("keys = \"alt+y\""), "{text}");
    assert!(
        text.contains("action = { open_plugin = \"echo\" }"),
        "{text}"
    );
    assert_eq!(
        rig.notification().as_deref(),
        Some("alt+y opens Echo (written to keymap.toml)")
    );
    rig.wait_for_text("opens with alt+y");

    // The key does it, wherever the editor is.
    rig.press(KeyCode::Esc);
    rig.press_with(KeyCode::Char('y'), KeyModifiers::ALT);
    assert!(rig.popup_is(|popup| matches!(popup, Popup::PluginView(_))));
}

#[test]
fn a_letter_on_its_own_and_a_key_that_is_used_are_refused_and_the_question_goes_on() {
    let mut rig = running_in_the_list();
    rig.type_text("k");

    rig.press(KeyCode::Char('y'));
    assert!(rig.capturing());
    assert!(rig.screen().contains("y on its own is for typing"));

    // `ctrl+s` saves.
    rig.press_with(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(rig.capturing());
    let screen = rig.screen();
    assert!(screen.contains("ctrl+s is used by"), "{screen}");

    // A modifier on its own is not a key, and nothing was written so far.
    assert!(rig.keymap_text().is_empty());
    rig.press_with(KeyCode::F(13), KeyModifiers::NONE);
    assert!(list_is_open(&rig), "a function key will do");
    assert!(rig.keymap_text().contains("keys = \"f13\""));
}

#[test]
fn a_key_that_needs_escaping_is_written_as_valid_toml() {
    for key in ['\\', '"'] {
        let mut rig = running_in_the_list();
        rig.type_text("k");
        rig.press_with(KeyCode::Char(key), KeyModifiers::ALT);

        assert!(list_is_open(&rig), "{key}: back in the list");
        let text = rig.keymap_text();
        let keymap = crate::keymap::Keymap::from_toml(&text);
        assert!(keymap.is_ok(), "{key}: {text}");
    }
}

#[test]
fn a_plugin_that_has_a_key_says_so_instead_of_getting_another() {
    let mut rig = running_in_the_list();
    rig.type_text("k");
    rig.press_with(KeyCode::Char('y'), KeyModifiers::ALT);
    rig.type_text("k");
    assert!(!rig.capturing());
    let note = rig.notification().unwrap();
    assert!(note.contains("is opened by alt+y"), "{note}");
    assert_eq!(rig.keymap_text().matches("[[binding]]").count(), 1);
}

#[test]
fn the_binding_is_added_after_what_the_user_wrote() {
    let mut rig = running_in_the_list();
    fs::write(
        rig.config.path().join("keymap.toml"),
        "# mine\n[[binding]]\nkeys = \"alt+9\"\naction = \"quit\"",
    )
    .unwrap();
    rig.type_text("k");
    rig.press_with(KeyCode::Char('y'), KeyModifiers::ALT);
    let text = rig.keymap_text();
    assert!(
        text.starts_with("# mine\n[[binding]]\nkeys = \"alt+9\"\naction = \"quit\"\n"),
        "{text}"
    );
    assert!(text.contains("keys = \"alt+y\""), "{text}");
}

#[test]
fn a_plugin_that_is_not_installed_cannot_get_a_key() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        SavedState::default(),
        nothing,
    );
    rig.open_manager();
    rig.wait_for_text("+ Echo 1.0.0");
    rig.type_text("k");
    assert!(!rig.capturing());
    assert!(rig.notification().unwrap().contains("not installed"));
}

// --- language bundles ---

/// An official index with a Go bundle of two plugins (one of them needs a newer plugin API than
/// this editor has), a plugin of no bundle, and a plugin that is in no bundle but named like one.
fn bundle_index() -> String {
    let entry = |id: &str, name: &str, description: &str, abi: &str, tags: &str| {
        format!(
            r#"{{"id":"{id}","name":"{name}","description":"{description}","version":"1.0.0","manifest":"http://127.0.0.1:9/m","module":"http://127.0.0.1:9/w","sha256":"{}","abi":"{abi}","tags":[{tags}]}}"#,
            "0".repeat(64)
        )
    };
    let plugins = [
        entry(
            "go-syntax",
            "Go Syntax",
            "Colors Go",
            "1.12",
            r#""syntax","go""#,
        ),
        entry(
            "go-debug",
            "Go Debug",
            "Debugs Go",
            "1.99",
            r#""debugger","go""#,
        ),
        entry(
            "zig-syntax",
            "Zig Syntax",
            "Colors Zig",
            "1.12",
            r#""syntax","zig""#,
        ),
    ];
    let text = format!(
        r#"{{"format":1,"bundles":[{{"id":"go","name":"Go bundle","description":"Everything for Go","members":["go-syntax","go-debug"]}}],"plugins":[{}]}}"#,
        plugins.join(",")
    );
    serve(HashMap::from([(
        "/index.json",
        Reply::Body(text.into_bytes()),
    )])) + "/index.json"
}

#[test]
fn a_bundle_is_one_closed_row_that_counts_its_members_and_its_plugins_are_not_listed_loose() {
    let mut rig = rig(bundle_index(), SavedState::default(), nothing);

    rig.open_manager();
    rig.wait_for_text("Go bundle");

    let screen = rig.screen();
    assert!(screen.contains("▸ Go bundle"), "{screen}");
    assert!(
        screen.contains("0 of 2 installed, 1 not available here"),
        "{screen}"
    );
    assert!(
        screen.contains("#go"),
        "the bundle is found by the language: {screen}"
    );
    // The plugins of a bundle are under it; one of no bundle is listed as it was.
    assert!(!screen.contains("Go Syntax"), "{screen}");
    assert!(!screen.contains("Go Debug"), "{screen}");
    assert!(screen.contains("Zig Syntax"), "{screen}");
}

#[test]
fn enter_on_a_bundle_opens_it_with_its_members_indented_and_enter_again_closes_it() {
    let mut rig = rig(bundle_index(), SavedState::default(), nothing);
    rig.open_manager();
    rig.wait_for_text("Go bundle");

    rig.press(KeyCode::Enter);
    let open = rig.screen();
    assert!(open.contains("▾ Go bundle"), "{open}");
    assert!(
        open.contains("Go Syntax") && open.contains("Go Debug"),
        "{open}"
    );
    // The member the editor cannot run is counted and says why.
    assert!(
        open.contains("needs plugin API 1.99") || open.contains("API"),
        "{open}"
    );
    let column = |screen: &str, text: &str| {
        let line = screen.lines().find(|line| line.contains(text)).unwrap();
        line.split(text).next().unwrap().chars().count()
    };
    assert!(
        column(&open, "Go Syntax") > column(&open, "Go bundle"),
        "members are indented: {open}"
    );
    assert!(rig.popup_is(|popup| matches!(popup, Popup::PluginList(_))));

    rig.press(KeyCode::Enter);
    let closed = rig.screen();
    assert!(closed.contains("▸ Go bundle"), "{closed}");
    assert!(!closed.contains("Go Syntax"), "{closed}");
}

#[test]
fn a_search_lists_the_plugins_of_a_bundle_again_and_enter_on_the_bundle_it_found_opens_it() {
    let mut rig = rig(bundle_index(), SavedState::default(), nothing);
    rig.open_manager();
    rig.wait_for_text("Go bundle");

    rig.type_text("/go");
    let found = rig.screen();
    assert!(
        found.contains("Go Syntax") && found.contains("Go Debug"),
        "{found}"
    );
    assert!(found.contains("Go bundle"), "{found}");
    assert!(!found.contains("Zig Syntax"), "{found}");

    // Enter keeps the search and gives the list the keyboard; Enter on the bundle clears the
    // search and opens it in the whole list.
    rig.press(KeyCode::Enter);
    rig.press(KeyCode::Enter);
    let opened = rig.screen();
    assert!(opened.contains("▾ Go bundle"), "{opened}");
    assert!(
        opened.contains("Zig Syntax"),
        "the search is gone: {opened}"
    );
}

#[test]
fn what_cannot_be_done_with_a_bundle_is_said_and_nothing_is_installed() {
    let mut rig = rig(bundle_index(), SavedState::default(), nothing);
    rig.open_manager();
    rig.wait_for_text("Go bundle");

    rig.type_text("i");

    assert!(
        rig.notification()
            .is_some_and(|text| text.contains("bundle"))
    );
    assert!(!rig.asking());
    assert!(!rig.config.path().join("plugins").exists());
}

#[test]
fn a_bundle_that_was_opened_stays_open_when_the_list_is_made_again() {
    let mut rig = rig(bundle_index(), SavedState::default(), nothing);
    rig.open_manager();
    rig.wait_for_text("Go bundle");
    rig.press(KeyCode::Enter);

    rig.type_text("r");
    rig.pump();

    assert!(rig.screen().contains("▾ Go bundle"));
}

// --- installing a bundle ---

#[derive(Clone, Copy, PartialEq)]
enum Flaw {
    None,
    /// The index promises another hash than the module has.
    WrongHash,
    /// The server has no module (a download that fails).
    NoModule,
    /// It needs a newer plugin API than this editor has.
    TooNew,
}

fn title(id: &str) -> String {
    let mut name = id.to_owned();
    name[..1].make_ascii_uppercase();
    name
}

/// An official index with a bundle `lang` of these plugins, in this order, that can be downloaded.
fn bundle_server(members: &[(&'static str, Flaw)]) -> String {
    let module = module();
    let mut routes: HashMap<&'static str, Reply> = HashMap::new();
    let mut entries = Vec::new();
    let address = {
        // The routes are made once the address is known, which the entries name: a first server
        // for the files, whose address goes into the index.
        let mut files: HashMap<&'static str, Reply> = HashMap::new();
        for (id, flaw) in members {
            let manifest: &'static str = Box::leak(format!("/{id}/manifest.toml").into_boxed_str());
            let wasm: &'static str = Box::leak(format!("/{id}/plugin.wasm").into_boxed_str());
            let text = format!(
                "id = \"{id}\"\nname = \"{}\"\nversion = \"1.0.0\"\nabi = \"1.2\"\nwasm = \"plugin.wasm\"\nview = false\n",
                title(id)
            );
            files.insert(manifest, Reply::Body(text.into_bytes()));
            if *flaw != Flaw::NoModule {
                files.insert(wasm, Reply::Body(module.clone()));
            }
        }
        serve(files)
    };
    for (id, flaw) in members {
        let promised = match flaw {
            Flaw::WrongHash => hash(b"another module"),
            _ => hash(&module),
        };
        let abi = match flaw {
            Flaw::TooNew => "1.99",
            _ => "1.2",
        };
        entries.push(format!(
            r#"{{"id":"{id}","name":"{}","description":"{id} does things","version":"1.0.0","manifest":"{address}/{id}/manifest.toml","module":"{address}/{id}/plugin.wasm","sha256":"{promised}","abi":"{abi}","tags":["go"]}}"#,
            title(id)
        ));
    }
    let ids: Vec<String> = members.iter().map(|(id, _)| format!("\"{id}\"")).collect();
    let text = format!(
        r#"{{"format":1,"bundles":[{{"id":"lang","name":"Lang bundle","description":"All of Lang","members":[{}]}}],"plugins":[{}]}}"#,
        ids.join(","),
        entries.join(",")
    );
    routes.insert("/index.json", Reply::Body(text.into_bytes()));
    serve(routes) + "/index.json"
}

/// Puts the plugin `id` of the index at `index_url` in the plugins folder as the manager would.
fn member_installed(index_url: String, id: &'static str) -> impl FnOnce(&std::path::Path) {
    move |config| {
        let policy = Policy::local(&["127.0.0.1"]);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let index = install::fetch_index(&index_url, policy, None, &cancel).unwrap();
        let dir = config.join("plugins");
        fs::create_dir_all(&dir).unwrap();
        let entry = index.entries.iter().find(|entry| entry.id == id).unwrap();
        install::install(entry, &dir, Host::THIS, policy, &cancel, |_| {}).unwrap();
    }
}

impl Rig {
    fn member_folder(&self, id: &str) -> std::path::PathBuf {
        self.config.path().join("plugins").join(id)
    }

    /// Opens the manager and chooses the bundle (the first row), with its button showing.
    fn at_the_bundle(&mut self) {
        self.open_manager();
        self.wait_for_text("Lang bundle");
    }

    fn says(&self, what: &str) -> bool {
        self.notification().is_some_and(|text| text.contains(what))
    }
}

#[test]
fn a_installs_the_members_one_after_the_other_and_asks_about_each_as_it_comes() {
    let mut rig = rig(
        bundle_server(&[
            ("alpha", Flaw::None),
            ("beta", Flaw::None),
            ("gamma", Flaw::TooNew),
        ]),
        SavedState::default(),
        nothing,
    );
    rig.at_the_bundle();
    assert!(rig.screen().contains("[a] install all"));

    rig.type_text("a");
    rig.wait_until("the question about the first", |rig| rig.asking());
    let first = rig.screen();
    assert!(first.contains("Alpha"), "{first}");
    assert!(rig.member_folder("alpha").join("plugin.wasm").is_file());
    assert!(
        !rig.member_folder("beta").exists(),
        "the next one is not downloaded before the answer"
    );

    rig.press(KeyCode::Char('y'));
    rig.wait_until("the question about the second", |rig| {
        rig.asking() && rig.screen().contains("Beta")
    });
    rig.press(KeyCode::Char('y'));

    rig.wait_until("the line at the end", |rig| {
        rig.says("Lang bundle: installed")
    });
    let said = rig.notification().unwrap();
    assert!(said.contains("alpha, beta"), "{said}");
    assert!(said.contains("not available here: Gamma"), "{said}");
    assert!(!rig.member_folder("gamma").exists());
    assert!(
        rig.remembered()
            .plugin("alpha")
            .is_some_and(|record| record.enabled)
    );
    assert!(
        rig.remembered()
            .plugin("beta")
            .is_some_and(|record| record.enabled)
    );
    assert!(rig.popup_is(|popup| matches!(popup, Popup::PluginList(_))));
    assert!(
        rig.screen()
            .contains("2 of 3 installed, 1 not available here")
    );
}

#[test]
fn saying_no_to_one_member_leaves_that_one_off_and_the_others_are_still_installed() {
    let mut rig = rig(
        bundle_server(&[("alpha", Flaw::None), ("beta", Flaw::None)]),
        SavedState::default(),
        nothing,
    );
    rig.at_the_bundle();

    rig.type_text("a");
    rig.wait_until("the first question", |rig| rig.asking());
    rig.press(KeyCode::Char('n'));
    rig.wait_until("the second question", |rig| {
        rig.asking() && rig.screen().contains("Beta")
    });
    rig.press(KeyCode::Char('y'));

    rig.wait_until("the line at the end", |rig| rig.says("Lang bundle:"));
    let said = rig.notification().unwrap();
    assert!(said.contains("installed alpha, beta"), "{said}");
    assert!(said.contains("left off: alpha"), "{said}");
    assert!(
        rig.remembered()
            .plugin("beta")
            .is_some_and(|record| record.enabled)
    );
    assert!(
        !rig.remembered()
            .plugin("alpha")
            .is_some_and(|record| record.enabled)
    );
}

#[test]
fn a_download_that_fails_is_told_at_the_end_and_the_rest_goes_on() {
    let mut rig = rig(
        bundle_server(&[("alpha", Flaw::NoModule), ("beta", Flaw::None)]),
        SavedState::default(),
        nothing,
    );
    rig.at_the_bundle();

    rig.type_text("a");
    rig.wait_until("the question about the one that came", |rig| {
        rig.asking() && rig.screen().contains("Beta")
    });
    rig.press(KeyCode::Char('y'));

    rig.wait_until("the line at the end", |rig| rig.says("Lang bundle:"));
    let said = rig.notification().unwrap();
    assert!(said.contains("installed beta"), "{said}");
    assert!(said.contains("failed: alpha"), "{said}");
    assert!(!rig.member_folder("alpha").exists());
}

#[test]
fn a_hash_that_does_not_match_stops_the_whole_run() {
    let mut rig = rig(
        bundle_server(&[
            ("alpha", Flaw::None),
            ("beta", Flaw::WrongHash),
            ("delta", Flaw::None),
        ]),
        SavedState::default(),
        nothing,
    );
    rig.at_the_bundle();

    rig.type_text("a");
    rig.wait_until("the question about the first", |rig| rig.asking());
    rig.press(KeyCode::Char('y'));

    rig.wait_until("the stop", |rig| rig.says("stopped at beta"));
    assert!(
        rig.member_folder("alpha").is_dir(),
        "what came before stays"
    );
    assert!(!rig.member_folder("beta").exists());
    assert!(
        !rig.member_folder("delta").exists(),
        "the rest is not tried"
    );
    assert!(!rig.asking());
}

#[test]
fn a_member_that_is_installed_and_off_is_turned_on() {
    let index = bundle_server(&[("alpha", Flaw::None), ("beta", Flaw::None)]);
    let mut rig = rig(
        index.clone(),
        SavedState::default(),
        member_installed(index, "alpha"),
    );
    rig.at_the_bundle();
    assert!(rig.screen().contains("1 of 2 installed, 1 off"));

    rig.type_text("a");
    // Alpha is turned on first (asked what it may do, as the first time), then beta comes.
    rig.wait_until("the question about alpha", |rig| {
        rig.asking() && rig.screen().contains("Alpha")
    });
    rig.press(KeyCode::Char('y'));
    rig.wait_until("the question about beta", |rig| {
        rig.asking() && rig.screen().contains("Beta")
    });
    rig.press(KeyCode::Char('y'));

    rig.wait_until("the line at the end", |rig| rig.says("Lang bundle:"));
    let said = rig.notification().unwrap();
    assert!(said.contains("installed beta"), "{said}");
    assert!(said.contains("turned on alpha"), "{said}");
    assert!(
        rig.remembered()
            .plugin("alpha")
            .is_some_and(|record| record.enabled)
    );
}

#[test]
fn a_bundle_with_nothing_left_to_install_says_so_and_has_no_button() {
    let index = bundle_server(&[("alpha", Flaw::None), ("beta", Flaw::TooNew)]);
    let mut rig = rig(
        index.clone(),
        saved(record(true, None)),
        member_installed(index, "alpha"),
    );
    rig.at_the_bundle();
    // Alpha is installed but nobody allowed it: it is off, so the button is there.
    assert!(rig.screen().contains("[a] install all"));
    rig.type_text("a");
    rig.wait_until("the question", |rig| rig.asking());
    rig.press(KeyCode::Char('y'));
    rig.wait_until("the line at the end", |rig| rig.says("Lang bundle:"));

    let screen = rig.screen();
    assert!(!screen.contains("[a] install all"), "{screen}");
    rig.type_text("a");
    assert!(rig.says("everything that can be installed here is installed and on"));
}

#[test]
fn a_click_on_the_button_does_what_a_does() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let mut rig = rig(
        bundle_server(&[("alpha", Flaw::None), ("beta", Flaw::None)]),
        SavedState::default(),
        nothing,
    );
    rig.at_the_bundle();
    let screen = rig.screen();
    let (row, line) = screen
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("[a] install all"))
        .unwrap();
    let column = line
        .split("[a] install all")
        .next()
        .unwrap()
        .chars()
        .count()
        + 3;

    rig.app.handle_input(InputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: column as u16,
        row: row as u16,
        modifiers: KeyModifiers::NONE,
    }));

    rig.wait_until("the question about the first", |rig| rig.asking());
    assert!(rig.member_folder("alpha").join("plugin.wasm").is_file());
}

#[test]
fn a_on_a_plugin_that_is_no_bundle_says_what_a_is_for() {
    let mut rig = rig(
        server("1.0.0", "", None, ""),
        SavedState::default(),
        nothing,
    );
    rig.open_manager();
    rig.wait_for_text("Echo 1.0.0");

    rig.type_text("a");

    assert!(rig.says("a installs all the plugins of a bundle"));
    assert!(!rig.folder().exists());
}
