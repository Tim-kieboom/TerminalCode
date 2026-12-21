//! The real Git pane: the module built from the plugin's own repository
//! (<https://github.com/Tim-kieboom/trcode-plugin-git>), run by the editor against a
//! real repository. These tests need a checkout of it with the module built, so
//! they are ignored unless asked for:
//!
//! ```text
//! (in the plugin's repository) cargo build --target wasm32-unknown-unknown --release
//! TRCODE_PLUGIN_GIT_DIR=/path/to/trcode-plugin-git cargo test -p terminal_code real_plugin -- --ignored
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crossterm::event::{
    Event as InputEvent, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use tokio::sync::mpsc;

use crate::app::App;
use crate::app::state::{AppState, Focus, Popup};
use crate::buffer::Buffer;
use crate::components::editor::Editor;
use crate::components::prepare_and_render;
use crate::event::Event;
use crate::event::action::Action;
use crate::persist::saved_state::{PluginRecord, SavedState};
use crate::plugin_api::ToPlugin;
use crate::ui::PluginViewId;
use crate::ui::layout::LayoutTree;
use crate::ui::view::ViewNode;

/// The checkout of the plugin's repository named by `TRCODE_PLUGIN_GIT_DIR`.
fn plugin_dir() -> PathBuf {
    std::env::var_os("TRCODE_PLUGIN_GIT_DIR")
        .map(PathBuf::from)
        .expect(
            "set TRCODE_PLUGIN_GIT_DIR to a checkout of trcode-plugin-git with the module built",
        )
}

fn manifest() -> String {
    let path = plugin_dir().join("manifest.toml");
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn module() -> Vec<u8> {
    let path = plugin_dir().join("target/wasm32-unknown-unknown/release/trcode_plugin_git.wasm");
    fs::read(&path).unwrap_or_else(|error| {
        panic!(
            "{}: {error}\nbuild it there with: cargo build --target wasm32-unknown-unknown --release",
            path.display()
        )
    })
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

struct Rig {
    app: App,
    events: mpsc::Receiver<Event>,
    terminal: Terminal<TestBackend>,
    root: PathBuf,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

/// A repository with `a.txt` changed and `b.txt` new, and the Git pane turned on.
fn rig() -> Rig {
    let project = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(project.path()).unwrap();
    fs::write(root.join("a.txt"), "alpha\n").unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    // The pane's commits are made by the editor's own git, which reads this: a
    // machine with no identity of its own (CI) could not commit otherwise.
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.com"),
        ("commit.gpgsign", "false"),
    ] {
        git(&root, &["config", key, value]);
    }
    git(&root, &["add", "a.txt"]);
    git(&root, &["commit", "-q", "-m", "first"]);
    fs::write(root.join("a.txt"), "alpha changed\n").unwrap();
    fs::write(root.join("b.txt"), "beta\n").unwrap();

    let config = tempfile::tempdir().unwrap();
    let folder = config.path().join("plugins/git");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("manifest.toml"), manifest()).unwrap();
    fs::write(folder.join("git.wasm"), module()).unwrap();
    let mut saved = SavedState::default();
    saved.set_plugin(
        "git",
        PluginRecord {
            run: Vec::new(),
            adapter: String::new(),
            enabled: true,
            capabilities: ["git.read", "git.write", "git.remote", "editor.open"]
                .map(str::to_owned)
                .to_vec(),
            place: None,
            file_types: Vec::new(),
            own_thread: false,
        },
    );

    let mut state = AppState::new(Editor::new(Buffer::from_text("")));
    state.open_project(&root).unwrap();
    state.set_layout(
        LayoutTree::from_ron(r#"Row([Pane(view: Editor), Fixed(50, Pane(view: Plugin("git")))])"#)
            .unwrap(),
    );
    let (tx, events) = mpsc::channel(1024);
    let mut app = App::new(state)
        .with_config_dir(Some(config.path().to_path_buf()))
        .with_saved_state(saved)
        .with_events(tx);
    app.git_changed();
    Rig {
        app,
        events,
        terminal: Terminal::new(TestBackend::new(120, 24)).unwrap(),
        root,
        _dirs: (project, config),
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

    fn rows(&self) -> Vec<String> {
        let Some(view) = self.app.state().plugin_view(&PluginViewId::new("git")) else {
            return Vec::new();
        };
        // The files are the middle part of a column of buttons, files and the message.
        let ViewNode::Column(parts) = view.content() else {
            return Vec::new();
        };
        let Some(ViewNode::Rows { rows, .. }) = parts
            .iter()
            .find(|part| matches!(part, ViewNode::Rows { .. }))
        else {
            return Vec::new();
        };
        rows.iter()
            .map(|row| row.spans.iter().map(|span| span.text.as_ref()).collect())
            .collect()
    }

    /// Whether the screen shows `text` now.
    fn screen_has(&self, text: &str) -> bool {
        let Some(view) = self.app.state().plugin_view(&PluginViewId::new("git")) else {
            return false;
        };
        let ViewNode::Column(parts) = view.content() else {
            return false;
        };
        // The row of buttons, and the list More opens when it is open.
        parts.iter().any(|part| match part {
            ViewNode::Buttons(buttons) => {
                buttons.iter().any(|button| button.label.as_ref() == text)
            }
            _ => false,
        })
    }

    /// The text of the commit message line.
    fn message(&self) -> String {
        let Some(view) = self.app.state().plugin_view(&PluginViewId::new("git")) else {
            return String::new();
        };
        let ViewNode::Column(parts) = view.content() else {
            return String::new();
        };
        match parts.last() {
            Some(ViewNode::Input { value, .. }) => value.to_string(),
            _ => String::new(),
        }
    }

    fn pump(&mut self) {
        if self
            .app
            .git_deadline()
            .is_some_and(|at| Instant::now() >= at)
        {
            self.app.git_due();
        }
        while let Ok(event) = self.events.try_recv() {
            self.app.handle_event(event);
        }
    }

    fn wait_until(&mut self, what: &str, done: impl Fn(&Rig) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            self.pump();
            if done(self) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}\n{}",
                self.describe()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// What there is to see when a wait ran out: the pane, and what git says.
    fn describe(&self) -> String {
        format!(
            "the pane:\n{}\ngit status:\n{}\ngit log:\n{}",
            self.rows().join("\n"),
            git(&self.root, &["status", "--short", "--branch"]),
            git(&self.root, &["log", "--oneline", "-3"]),
        )
    }

    fn has_row(&self, text: &str) -> bool {
        self.rows().iter().any(|row| row == text)
    }

    fn press(&mut self, code: KeyCode) {
        self.app
            .handle_input(InputEvent::Key(KeyEvent::new(code, KeyModifiers::NONE)));
    }

    /// Right-clicks the first row of the screen that is `text`: the cell of its first letter.
    fn right_click_on(&mut self, text: &str) {
        let screen = self.screen();
        let (column, row) = screen
            .lines()
            .enumerate()
            .find_map(|(row, line)| {
                let at = line.find(text)?;
                Some((line[..at].chars().count() as u16, row as u16))
            })
            .unwrap_or_else(|| panic!("the screen does not show {text:?}:\n{screen}"));
        self.app.handle_input(InputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: column + 1,
            row,
            modifiers: KeyModifiers::NONE,
        }));
    }

    /// The items of the menu that is open.
    fn menu(&self) -> Vec<String> {
        self.app
            .state()
            .menu()
            .map(|menu| {
                menu.labels_for_test()
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn cached(&self) -> String {
        git(&self.root, &["diff", "--cached", "--name-only"])
            .trim()
            .to_owned()
    }
}

fn started() -> Rig {
    let mut rig = rig();
    rig.wait_until("the changes", |rig| rig.has_row("Changes (1)"));
    rig.app.run_action(Action::FocusPluginView("git".into()));
    rig
}

#[test]
#[ignore = "needs the module built for wasm32"]
fn the_pane_shows_the_branch_and_the_changed_files_in_groups() {
    let mut rig = rig();

    rig.wait_until("the files", |rig| {
        rig.has_row("M a.txt") && rig.has_row("U b.txt")
    });

    assert_eq!(
        rig.rows(),
        vec!["main", "Changes (1)", "M a.txt", "Untracked (1)", "U b.txt"]
    );
    let screen = rig.screen();
    assert!(
        screen.contains("Changes (1)") && screen.contains("U b.txt"),
        "{screen}"
    );
}

#[test]
#[ignore = "needs the module built for wasm32"]
fn s_stages_the_selected_file_and_u_unstages_it() {
    let mut rig = started();
    rig.wait_until("the file", |rig| rig.has_row("M a.txt"));

    rig.press(KeyCode::Char('s'));
    rig.wait_until("it to be staged", |rig| rig.has_row("Staged Changes (1)"));
    assert_eq!(rig.cached(), "a.txt");

    rig.press(KeyCode::Char('u'));
    rig.wait_until("it to be unstaged", |rig| {
        !rig.has_row("Staged Changes (1)")
    });
    assert_eq!(rig.cached(), "");
}

#[test]
#[ignore = "needs the module built for wasm32"]
fn down_and_enter_open_the_changes_at_the_next_file_and_the_keyboard_stays_in_the_pane() {
    let mut rig = started();
    rig.wait_until("the files", |rig| rig.has_row("U b.txt"));

    rig.press(KeyCode::Down);
    rig.press(KeyCode::Down);
    rig.press(KeyCode::Enter);

    rig.wait_until("the file to open", |rig| {
        rig.app
            .state()
            .editor()
            .buffer()
            .path()
            .is_some_and(|path| path.ends_with("b.txt"))
    });
    rig.wait_until("the changes view", |rig| {
        rig.app.state().workspace().active_is_excerpt()
    });
    assert_eq!(rig.app.state().focus(), Focus::Plugin);
}

#[test]
#[ignore = "needs the module built for wasm32"]
fn h_lists_the_commits_and_enter_opens_one_while_the_keyboard_stays_in_the_pane() {
    let mut rig = started();
    rig.wait_until("the files", |rig| rig.has_row("U b.txt"));

    rig.press(KeyCode::Char('h'));
    rig.wait_until("the commits", |rig| {
        rig.rows().iter().any(|row| row.contains(" first "))
    });
    rig.press(KeyCode::Enter);

    rig.wait_until("the commit view", |rig| {
        rig.app.state().workspace().active_is_excerpt()
    });
    assert_eq!(rig.app.state().focus(), Focus::Plugin);
    assert!(
        rig.rows().iter().any(|row| row.contains(" first ")),
        "the list is still there"
    );
}

#[test]
#[ignore = "needs the module built for wasm32"]
fn esc_gives_the_keyboard_back_to_the_editor() {
    let mut rig = started();

    rig.press(KeyCode::Esc);

    assert_eq!(rig.app.state().focus(), Focus::Editor);
}

#[test]
#[ignore = "needs the module built for wasm32"]
fn a_change_made_outside_shows_in_the_pane() {
    let mut rig = started();
    rig.wait_until("the files", |rig| rig.has_row("U b.txt"));

    fs::write(rig.root.join("c.txt"), "gamma\n").unwrap();
    rig.app
        .handle_event(Event::FilesChanged(vec![rig.root.clone()]));

    rig.wait_until("the new file", |rig| rig.has_row("Untracked (2)"));
}

#[test]
#[ignore = "needs the module built for wasm32"]
fn the_buttons_are_on_the_screen_and_more_opens_the_rest() {
    let mut rig = started();

    let screen = rig.screen();

    for label in ["Commit", "Push", "More v"] {
        assert!(screen.contains(label), "{label}\n{screen}");
    }
    assert!(!screen.contains("Unstage All"), "closed: {screen}");
    assert!(screen.contains("Message:"), "{screen}");
    // `m` opens the list, as the button does.
    rig.press(KeyCode::Char('m'));
    rig.wait_until("the list to open", |rig| rig.screen_has("Unstage All"));
    let screen = rig.screen();
    for label in ["More ^", "Fetch", "Pull", "Stage All", "Unstage All"] {
        assert!(screen.contains(label), "{label}\n{screen}");
    }
}

#[test]
#[ignore = "needs the module built for wasm32"]
fn a_stages_everything_and_c_then_a_message_and_enter_commit_it() {
    let mut rig = started();
    rig.wait_until("the files", |rig| rig.has_row("U b.txt"));

    rig.press(KeyCode::Char('a'));
    rig.wait_until("everything to be staged", |rig| {
        rig.cached() == "a.txt\nb.txt"
    });

    rig.press(KeyCode::Char('c'));
    rig.wait_until("the message to take the keys", |rig| {
        rig.app.state().plugin_input()
    });
    for letter in "Add both".chars() {
        rig.press(KeyCode::Char(letter));
    }
    rig.wait_until("the text to show", |rig| rig.message() == "Add both");
    rig.press(KeyCode::Enter);

    rig.wait_until("the commit", |rig| {
        git(&rig.root, &["log", "--format=%s", "-1"]).trim() == "Add both"
    });
    assert_eq!(rig.cached(), "");
    rig.wait_until("the message to be cleared", |rig| rig.message().is_empty());
}

#[test]
#[ignore = "needs the module built for wasm32"]
fn shift_p_pushes_and_the_count_on_the_button_goes_away() {
    let mut rig = started();
    let server = tempfile::tempdir().unwrap();
    let bare = server.path().to_path_buf();
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    git(
        &rig.root,
        &["remote", "add", "origin", bare.to_str().unwrap()],
    );
    git(&rig.root, &["push", "-q", "-u", "origin", "main"]);
    git(&rig.root, &["commit", "-q", "-am", "local change"]);
    rig.app
        .handle_event(Event::FilesChanged(vec![rig.root.clone()]));
    rig.wait_until("a commit to push", |rig| rig.screen_has("Push (1)"));

    rig.app.handle_input(InputEvent::Key(KeyEvent::new(
        KeyCode::Char('P'),
        KeyModifiers::SHIFT,
    )));

    rig.wait_until("the push", |_| {
        git(&bare, &["log", "--format=%s", "-1"]).trim() == "local change"
    });
    rig.wait_until("the count to go", |rig| !rig.screen_has("Push (1)"));
}

#[test]
#[ignore = "needs the module built for wasm32, with the Git plugin that has Discard and the menus (not released yet; CI skips it)"]
fn a_right_click_on_a_file_opens_its_menu_and_stage_file_stages_that_file() {
    let mut rig = started();
    rig.wait_until("the files", |rig| rig.has_row("U b.txt"));

    rig.right_click_on("U b.txt");
    rig.wait_until("the menu", |rig| {
        matches!(rig.app.state().popup(), Popup::Menu(_))
    });

    // The editor's menu, with the titles and the keys of the plugin's actions.
    assert_eq!(
        rig.menu(),
        ["Open Diff", "Open File", "Stage File", "Discard Changes"]
    );
    let screen = rig.screen();
    assert!(
        screen.contains("Open File") && screen.contains("Stage File"),
        "{screen}"
    );
    rig.press(KeyCode::Down);
    rig.press(KeyCode::Down);
    rig.press(KeyCode::Enter);
    rig.wait_until("b.txt to be staged", |rig| rig.cached() == "b.txt");
}

#[test]
#[ignore = "needs the module built for wasm32, with the Git plugin that has Discard and the menus (not released yet; CI skips it)"]
fn a_right_click_on_a_staged_file_offers_to_unstage_it_and_on_a_heading_the_whole_group() {
    let mut rig = started();
    rig.wait_until("the files", |rig| rig.has_row("U b.txt"));
    rig.press(KeyCode::Char('a'));
    rig.wait_until("everything staged", |rig| rig.cached() == "a.txt\nb.txt");
    rig.wait_until("the staged files", |rig| rig.has_row("A b.txt"));

    rig.right_click_on("A b.txt");
    rig.wait_until("the menu", |rig| {
        matches!(rig.app.state().popup(), Popup::Menu(_))
    });
    assert_eq!(
        rig.menu(),
        ["Open Diff", "Open File", "Unstage File", "Discard Changes"]
    );
    rig.press(KeyCode::Down);
    rig.press(KeyCode::Down);
    rig.press(KeyCode::Enter);
    rig.wait_until("b.txt to be unstaged", |rig| rig.cached() == "a.txt");

    rig.right_click_on("Staged Changes");
    rig.wait_until("the menu of the heading", |rig| {
        matches!(rig.app.state().popup(), Popup::Menu(_))
    });
    assert_eq!(rig.menu(), ["Unstage All"]);
    rig.press(KeyCode::Enter);
    rig.wait_until("everything unstaged", |rig| rig.cached().is_empty());
}

#[test]
#[ignore = "needs the module built for wasm32, with the Git plugin that has Discard and the menus (not released yet; CI skips it)"]
fn d_asks_and_only_a_yes_throws_the_changes_of_the_file_away() {
    let mut rig = started();
    rig.wait_until("the file", |rig| rig.has_row("M a.txt"));

    rig.press(KeyCode::Char('d'));
    rig.wait_until("the question", |rig| rig.app.state().confirm().is_some());
    assert_eq!(
        fs::read_to_string(rig.root.join("a.txt")).unwrap(),
        "alpha changed\n",
        "asked, not done"
    );
    rig.press(KeyCode::Char('n'));
    rig.wait_until("the pane to say so", |rig| rig.has_row("not discarded"));
    assert_eq!(
        fs::read_to_string(rig.root.join("a.txt")).unwrap(),
        "alpha changed\n"
    );

    rig.press(KeyCode::Char('d'));
    rig.wait_until("the question again", |rig| {
        rig.app.state().confirm().is_some()
    });
    rig.press(KeyCode::Char('y'));
    rig.wait_until("the file to be as committed", |rig| {
        fs::read_to_string(rig.root.join("a.txt")).unwrap() == "alpha\n"
    });
    rig.wait_until("the pane to follow", |rig| !rig.has_row("M a.txt"));
}

#[test]
#[ignore = "needs the module built for wasm32, with the Git plugin that has Discard and the menus (not released yet; CI skips it)"]
fn d_on_an_untracked_file_deletes_it_after_a_yes() {
    let mut rig = started();
    rig.wait_until("the files", |rig| rig.has_row("U b.txt"));
    rig.press(KeyCode::Down);
    rig.press(KeyCode::Down);

    rig.press(KeyCode::Char('d'));
    rig.wait_until("the question", |rig| rig.app.state().confirm().is_some());
    rig.press(KeyCode::Char('y'));

    rig.wait_until("the file to go", |rig| !rig.root.join("b.txt").exists());
    rig.wait_until("the pane to follow", |rig| !rig.has_row("U b.txt"));
}

/// What the plugin spends on the messages of the history, against the budget of one message
/// on the shared thread (`CALLBACK_FUEL`).
#[test]
#[ignore = "needs the module built for wasm32"]
fn the_history_fits_in_the_budget_of_a_message() {
    use crate::plugin_api::{GitCommit, GitSummary};
    use crate::plugins::{CALLBACK_FUEL, measure_fuel};

    let commits = |count: usize| -> Vec<GitCommit> {
        (0..count)
            .map(|number| {
                GitCommit::new(
                    format!("{number:040x}"),
                    format!("A commit subject that is on the long side of what people write, number {number}"),
                    "Some Author",
                    "2026-12-21",
                )
            })
            .collect()
    };
    let mut summary = GitSummary::empty(1);
    summary.branch = Some("main".into());
    summary.commit = Some("abc1234def".into());
    let used = measure_fuel(
        &module(),
        u64::MAX / 2,
        vec![
            ToPlugin::Start,
            ToPlugin::GitChanged { summary },
            ToPlugin::action("history"),
            ToPlugin::GitLog {
                request: 1,
                commits: commits(40),
                more: true,
            },
            ToPlugin::action("down"),
        ],
    );
    println!("fuel: {used:?} of {CALLBACK_FUEL}");
    for (what, fuel) in ["start", "summary", "history", "page", "down"]
        .iter()
        .zip(&used)
    {
        let fuel = fuel.as_ref().unwrap();
        assert!(
            *fuel < CALLBACK_FUEL,
            "{what} used {fuel} of {CALLBACK_FUEL}"
        );
    }
}
