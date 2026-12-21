//! What a plugin sees of git, and what it may do to the repository, through the
//! app: the state is handed to the plugin thread when it changes, pages are asked
//! for and answered there, and changes to the repository are carried out by the
//! app and told back. The plugins show the last message they heard as their view.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use crate::app::App;
use crate::app::state::AppState;
use crate::buffer::Buffer;
use crate::components::editor::Editor;
use crate::event::Event;
use crate::event::action::Action;
use crate::git::GitError;
use crate::plugin_api::{ActionDecl, Capability};
use crate::plugins::fixtures::{Echo, First};
use crate::ui::PluginViewId;
use crate::ui::layout::LayoutTree;
use crate::ui::view::ViewNode;

const READ: &[Capability] = &[Capability::GitRead];
const WRITE: &[Capability] = &[Capability::GitWrite];
const BOTH: &[Capability] = &[Capability::GitRead, Capability::GitWrite];

struct Rig {
    app: App,
    events: mpsc::Receiver<Event>,
    dir: tempfile::TempDir,
    /// Every different thing the plugin showed, in order.
    seen: Vec<String>,
    /// What else has to outlive the test: the folder of a remote.
    extra: Vec<tempfile::TempDir>,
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

fn project(repository: bool) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::write(root.join("a.txt"), "alpha\n").unwrap();
    if repository {
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["add", "a.txt"]);
        git(&root, &["commit", "-q", "-m", "first"]);
    }
    std::fs::write(root.join("b.txt"), "beta\n").unwrap();
    (dir, root)
}

fn rig_in(repository: bool) -> Rig {
    let (dir, root) = project(repository);
    let mut state = AppState::new(Editor::new(Buffer::from_text("")));
    state.open_project(&root).unwrap();
    state.set_layout(
        LayoutTree::from_ron(
            r#"Row([Pane(view: Editor), Fixed(40, Pane(view: Plugin("hello")))])"#,
        )
        .unwrap(),
    );
    let (tx, events) = mpsc::channel(1024);
    let mut rig = Rig {
        app: App::new(state).with_events(tx),
        events,
        dir,
        seen: Vec::new(),
        extra: Vec::new(),
    };
    rig.app.git_changed();
    rig.wait_until("git to be read", |rig| {
        rig.app.state().git_status().is_some()
            || !rig.app.state().notifications().texts().is_empty()
    });
    rig
}

fn rig() -> Rig {
    rig_in(true)
}

impl Rig {
    fn root(&self) -> PathBuf {
        std::fs::canonicalize(self.dir.path()).unwrap()
    }

    fn view(&self) -> Option<String> {
        let view = self.app.state().plugin_view(&PluginViewId::new("hello"))?;
        match view.content() {
            ViewNode::Lines(lines) => lines.first().map(|line| line.text.to_string()),
            _ => None,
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
            if let Some(text) = self.view()
                && self.seen.last() != Some(&text)
            {
                self.seen.push(text);
            }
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

    fn load(&mut self, plugin: Echo, grants: &[Capability]) {
        self.app.load_plugin(
            "hello",
            plugin.build(),
            vec![ActionDecl::new("go", "Go")],
            grants,
        );
        self.wait_until("the plugin to start", |rig| rig.view().is_some());
    }

    /// Runs the action that makes the plugin ask, and waits for a message that is
    /// not the action's own echo and satisfies `wanted`.
    fn ask(&mut self, wanted: &str) -> String {
        self.app.run_action(Action::Plugin("hello:go".into()));
        let before = self.seen.len();
        let marker = wanted.to_owned();
        self.wait_until(wanted, |rig| {
            rig.seen[before.min(rig.seen.len())..]
                .iter()
                .any(|text| text.contains(&marker))
        });
        self.seen
            .iter()
            .rev()
            .find(|text| text.contains(wanted))
            .cloned()
            .unwrap()
    }

    fn change_and_read_again(&mut self, change: impl FnOnce(&Path)) {
        let before = self.app.git_generation();
        change(&self.root());
        self.app
            .handle_event(Event::FilesChanged(vec![self.root()]));
        self.wait_until("a new state of the repository", |rig| {
            rig.app.git_generation() > before
        });
    }
}

const ASK_UNTRACKED: &str =
    r#"{"type":"git_entries","request":5,"section":"untracked","offset":0,"limit":10}"#;

fn asking(request: &str) -> Echo {
    Echo::new(First::Echo).asks_on_action(request)
}

// --- being told ---

#[test]
fn a_plugin_that_may_read_git_is_told_how_the_repository_is() {
    let mut rig = rig();
    let oid = rig
        .app
        .state()
        .git_status()
        .unwrap()
        .branch
        .oid
        .clone()
        .unwrap();

    rig.app
        .load_plugin("hello", Echo::new(First::Echo).build(), vec![], READ);
    rig.wait_until("the summary", |rig| {
        rig.view().is_some_and(|text| text.contains("git_changed"))
    });

    assert_eq!(
        rig.view().unwrap(),
        format!(
            r#"{{"type":"git_changed","summary":{{"generation":1,"branch":"main","commit":"{oid}","upstream":null,"ahead":0,"behind":0,"staged":0,"changes":0,"untracked":1,"conflicts":0}}}}"#
        )
    );
}

#[test]
fn a_plugin_that_may_not_read_git_is_told_nothing() {
    let mut rig = rig();

    rig.load(Echo::new(First::Echo), &[]);
    let waited_until = Instant::now() + Duration::from_millis(400);
    while Instant::now() < waited_until {
        rig.pump();
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(rig.view().as_deref(), Some(r#"{"type":"start"}"#));
}

#[test]
fn a_plugin_is_told_again_when_the_repository_changes() {
    let mut rig = rig();
    rig.load(Echo::new(First::Echo), READ);
    rig.wait_until("the first summary", |rig| {
        rig.view()
            .is_some_and(|text| text.contains(r#""generation":1"#))
    });

    rig.change_and_read_again(|root| std::fs::write(root.join("c.txt"), "gamma\n").unwrap());

    rig.wait_until("the second summary", |rig| {
        rig.view()
            .is_some_and(|text| text.contains(r#""generation":2"#))
    });
    assert!(rig.view().unwrap().contains(r#""untracked":2"#));
}

#[test]
fn a_plugin_is_told_when_git_goes_away() {
    let mut rig = rig();
    rig.load(Echo::new(First::Echo), READ);
    rig.wait_until("the summary", |rig| {
        rig.view().is_some_and(|text| text.contains("git_changed"))
    });

    rig.app.handle_event(Event::GitStatus {
        took: Duration::from_millis(1),
        result: Err(GitError::NotInstalled),
    });

    rig.wait_until("the news", |rig| {
        rig.view().as_deref() == Some(r#"{"type":"git_unavailable"}"#)
    });
}

// --- asking ---

#[test]
fn a_page_of_the_files_git_lists_is_answered() {
    let mut rig = rig();
    rig.load(asking(ASK_UNTRACKED), READ);

    let answer = rig.ask(r#""type":"git_entries""#);

    assert_eq!(
        answer,
        r#"{"type":"git_entries","request":5,"generation":1,"section":"untracked","offset":0,"total":1,"entries":[{"path":"b.txt","original":null,"kind":"untracked"}]}"#
    );
}

#[test]
fn a_page_asked_for_after_a_change_has_the_new_generation() {
    let mut rig = rig();
    rig.load(asking(ASK_UNTRACKED), READ);
    rig.change_and_read_again(|root| std::fs::write(root.join("c.txt"), "gamma\n").unwrap());

    let answer = rig.ask(r#""type":"git_entries""#);

    assert!(answer.contains(r#""generation":2"#), "{answer}");
    assert!(answer.contains(r#""total":2"#), "{answer}");
}

#[test]
fn asking_without_the_capability_is_refused_and_says_which() {
    let mut rig = rig();
    rig.load(asking(ASK_UNTRACKED), &[]);

    let answer = rig.ask(r#""type":"refused""#);

    assert_eq!(
        answer,
        r#"{"type":"refused","request":5,"reason":{"type":"denied","capability":"git.read"}}"#
    );
}

#[test]
fn asking_in_a_folder_that_is_no_repository_is_refused() {
    let mut rig = rig_in(false);
    rig.load(asking(ASK_UNTRACKED), READ);

    let answer = rig.ask(r#""type":"refused""#);

    assert_eq!(
        answer,
        r#"{"type":"refused","request":5,"reason":{"type":"no_repository"}}"#
    );
}

// --- changing the repository ---

const STAGE_B: &str = r#"{"type":"git_stage","request":6,"path":"b.txt"}"#;

fn staged(rig: &Rig) -> String {
    git(&rig.root(), &["diff", "--cached", "--name-only"])
        .trim()
        .to_owned()
}

#[test]
fn a_plugin_that_may_write_stages_a_file_and_is_told_it_is_done() {
    let mut rig = rig();
    rig.load(asking(STAGE_B), BOTH);

    let answer = rig.ask(r#"{"type":"done","request":6}"#);

    assert_eq!(answer, r#"{"type":"done","request":6}"#);
    assert_eq!(staged(&rig), "b.txt");
}

#[test]
fn the_plugin_is_told_the_new_state_soon_after_a_change_it_made() {
    let mut rig = rig();
    rig.load(asking(STAGE_B), BOTH);
    let started = Instant::now();

    rig.ask(r#"{"type":"done","request":6}"#);
    rig.wait_until("the summary with the staged file", |rig| {
        rig.view()
            .is_some_and(|text| text.contains(r#""staged":1"#))
    });

    assert!(
        started.elapsed() < Duration::from_secs(5),
        "no wait for a burst of changes to end"
    );
    assert!(rig.view().unwrap().contains(r#""untracked":0"#));
}

#[test]
fn a_file_is_unstaged_again() {
    let mut rig = rig();
    git(&rig.root(), &["add", "b.txt"]);
    rig.load(
        asking(r#"{"type":"git_unstage","request":7,"path":"b.txt"}"#),
        WRITE,
    );
    assert_eq!(staged(&rig), "b.txt");

    let answer = rig.ask(r#"{"type":"done","request":7}"#);

    assert_eq!(answer, r#"{"type":"done","request":7}"#);
    assert_eq!(staged(&rig), "");
}

#[test]
fn a_change_without_the_capability_is_refused_and_nothing_changes() {
    let mut rig = rig();
    rig.load(asking(STAGE_B), READ);

    let answer = rig.ask(r#""type":"refused""#);

    assert_eq!(
        answer,
        r#"{"type":"refused","request":6,"reason":{"type":"denied","capability":"git.write"}}"#
    );
    assert_eq!(staged(&rig), "");
}

#[test]
fn a_path_outside_the_repository_is_refused_by_the_action() {
    let mut rig = rig();
    rig.load(
        asking(r#"{"type":"git_stage","request":6,"path":"../outside.txt"}"#),
        WRITE,
    );

    let answer = rig.ask(r#""type":"refused""#);

    assert_eq!(
        answer,
        r#"{"type":"refused","request":6,"reason":{"type":"bad_argument","detail":"`../outside.txt` goes out of the repository"}}"#
    );
}

#[test]
fn an_absolute_path_outside_the_repository_is_refused_even_when_the_file_exists() {
    let mut rig = rig();
    let outside = tempfile::tempdir().unwrap();
    let file = outside.path().join("secret.txt");
    std::fs::write(&file, "x\n").unwrap();
    // Built as JSON: a Windows path has backslashes, which text pasted in would leave unescaped.
    let request = serde_json::json!({
        "type": "git_stage", "request": 6, "path": file.display().to_string(),
    })
    .to_string();
    rig.load(asking(&request), WRITE);

    let answer = rig.ask(r#""type":"refused""#);

    assert!(answer.contains(r#""type":"bad_argument""#), "{answer}");
    assert_eq!(staged(&rig), "", "nothing was staged");
}

#[test]
fn what_git_says_when_it_cannot_is_told_to_the_plugin() {
    let mut rig = rig();
    rig.load(
        asking(r#"{"type":"git_stage","request":6,"path":"nothing-here.txt"}"#),
        WRITE,
    );

    let answer = rig.ask(r#""type":"refused""#);

    assert!(answer.contains(r#""type":"failed""#), "{answer}");
    assert!(answer.contains("nothing-here.txt"), "{answer}");
}

#[test]
fn staging_in_a_folder_that_is_no_repository_is_refused() {
    let mut rig = rig_in(false);
    rig.load(asking(STAGE_B), WRITE);

    let answer = rig.ask(r#""type":"refused""#);

    assert!(answer.contains(r#""type":"no_repository""#), "{answer}");
}

// --- opening files ---

const OPEN_A: &str = r#"{"type":"open_file","request":8,"path":"a.txt"}"#;
const OPEN: &[Capability] = &[Capability::EditorOpen];

fn open_file_name(rig: &Rig) -> Option<String> {
    let editor = rig.app.state().editor();
    let path = editor.buffer().path()?;
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

#[test]
fn a_plugin_that_may_opens_a_file_of_the_repository_in_the_editor() {
    let mut rig = rig();
    rig.load(asking(OPEN_A), OPEN);

    let answer = rig.ask(r#"{"type":"done","request":8}"#);

    assert_eq!(answer, r#"{"type":"done","request":8}"#);
    assert_eq!(open_file_name(&rig).as_deref(), Some("a.txt"));
}

#[test]
fn opening_a_file_leaves_the_keyboard_in_the_plugin_pane() {
    let mut rig = rig();
    rig.load(asking(OPEN_A), OPEN);
    rig.app.run_action(Action::FocusPluginView("hello".into()));

    rig.ask(r#"{"type":"done","request":8}"#);

    assert_eq!(rig.app.state().focus(), crate::app::state::Focus::Plugin);
}

#[test]
fn a_file_opened_at_a_place_puts_the_cursor_there_and_takes_the_keyboard() {
    let mut rig = rig();
    std::fs::write(rig.root().join("a.txt"), "one\ntwo\nthree line\nfour\n").unwrap();
    rig.load(
        asking(r#"{"type":"open_file","request":8,"path":"a.txt","line":3,"column":4}"#),
        OPEN,
    );
    rig.app.run_action(Action::FocusPluginView("hello".into()));

    let answer = rig.ask(r#"{"type":"done","request":8}"#);

    assert_eq!(answer, r#"{"type":"done","request":8}"#);
    let head = rig.app.state().editor().selections().primary().head();
    assert_eq!((head.line, head.column), (2, 3));
    assert_eq!(rig.app.state().focus(), crate::app::state::Focus::Editor);
}

#[test]
fn a_place_past_the_end_of_the_file_is_held_to_the_file() {
    let mut rig = rig();
    std::fs::write(rig.root().join("a.txt"), "one\ntwo\n").unwrap();
    rig.load(
        asking(r#"{"type":"open_file","request":8,"path":"a.txt","line":99,"column":99}"#),
        OPEN,
    );

    rig.ask(r#"{"type":"done","request":8}"#);

    let head = rig.app.state().editor().selections().primary().head();
    assert!(head.line <= 2, "{head:?}");
}

#[test]
fn opening_a_file_without_the_capability_is_refused_and_nothing_opens() {
    let mut rig = rig();
    rig.load(asking(OPEN_A), READ);

    let answer = rig.ask(r#""type":"refused""#);

    assert_eq!(
        answer,
        r#"{"type":"refused","request":8,"reason":{"type":"denied","capability":"editor.open"}}"#
    );
    assert_eq!(open_file_name(&rig), None);
}

#[test]
fn a_path_outside_the_repository_is_not_opened() {
    let mut rig = rig();
    rig.load(
        asking(r#"{"type":"open_file","request":8,"path":"../outside.txt"}"#),
        OPEN,
    );

    let answer = rig.ask(r#""type":"refused""#);

    assert!(answer.contains(r#""type":"bad_argument""#), "{answer}");
}

#[test]
fn something_that_is_not_a_file_is_not_opened() {
    let mut rig = rig();
    rig.load(
        asking(r#"{"type":"open_file","request":8,"path":"nothing-here.txt"}"#),
        OPEN,
    );

    let answer = rig.ask(r#""type":"refused""#);

    assert!(answer.contains(r#""type":"failed""#), "{answer}");
    assert!(answer.contains("is not a file"), "{answer}");
}

#[test]
fn a_file_is_opened_from_the_project_when_there_is_no_repository() {
    let mut rig = rig_in(false);
    rig.load(asking(OPEN_A), OPEN);

    let answer = rig.ask(r#"{"type":"done","request":8}"#);

    assert_eq!(answer, r#"{"type":"done","request":8}"#);
    assert_eq!(open_file_name(&rig).as_deref(), Some("a.txt"));
}

// --- the log and a commit ---

#[test]
fn a_plugin_that_may_read_gets_a_page_of_the_log_and_whether_there_is_more() {
    let mut rig = rig();
    let root = rig.root();
    std::fs::write(root.join("a.txt"), "alpha\nsecond\n").unwrap();
    git(&root, &["commit", "-q", "-a", "-m", "the second one"]);
    rig.load(
        asking(r#"{"type":"git_log","request":7,"offset":0,"limit":1}"#),
        READ,
    );

    let answer = rig.ask(r#""type":"git_log""#);

    assert!(answer.contains(r#""subject":"the second one""#), "{answer}");
    assert!(!answer.contains(r#""subject":"first""#), "{answer}");
    assert!(answer.contains(r#""more":true"#), "{answer}");
    assert!(answer.contains(r#""author":"Test""#), "{answer}");
}

#[test]
fn the_next_page_of_the_log_starts_where_the_last_one_ended() {
    let mut rig = rig();
    let root = rig.root();
    std::fs::write(root.join("a.txt"), "alpha\nsecond\n").unwrap();
    git(&root, &["commit", "-q", "-a", "-m", "the second one"]);
    rig.load(
        asking(r#"{"type":"git_log","request":7,"offset":1,"limit":5}"#),
        READ,
    );

    let answer = rig.ask(r#""type":"git_log""#);

    assert!(answer.contains(r#""subject":"first""#), "{answer}");
    assert!(!answer.contains("the second one"), "{answer}");
    assert!(answer.contains(r#""more":false"#), "{answer}");
}

#[test]
fn the_log_is_not_given_to_a_plugin_that_may_not_read() {
    let mut rig = rig();
    rig.load(
        asking(r#"{"type":"git_log","request":7,"limit":5}"#),
        &[Capability::GitWrite],
    );

    let answer = rig.ask(r#""type":"refused""#);

    assert!(answer.contains(r#""capability":"git.read""#), "{answer}");
}

#[test]
fn a_plugin_that_may_open_files_shows_a_commit_and_is_told_it_started() {
    let mut rig = rig();
    rig.load(
        asking(r#"{"type":"open_commit","request":12,"hash":"HEAD"}"#),
        OPEN,
    );

    let answer = rig.ask(r#"{"type":"done","request":12}"#);

    assert_eq!(answer, r#"{"type":"done","request":12}"#);
    rig.wait_until("the commit view", in_changes);
    assert!(rig.app.state().editor().buffer().is_read_only());
}

// --- the changes view ---

const CHANGES: &str = r#"{"type":"open_changes","request":11}"#;

#[test]
fn a_plugin_that_may_opens_the_changes_view_and_is_told_it_started() {
    let mut rig = rig();
    std::fs::write(rig.root().join("a.txt"), "alpha\nchanged\n").unwrap();
    rig.load(asking(CHANGES), OPEN);

    let answer = rig.ask(r#"{"type":"done","request":11}"#);

    assert_eq!(answer, r#"{"type":"done","request":11}"#);
}

#[test]
fn the_changes_view_is_not_opened_for_a_plugin_that_may_not_open_files() {
    let mut rig = rig();
    rig.load(asking(CHANGES), &[Capability::GitRead]);

    let answer = rig.ask(r#"{"type":"refused","request":11"#);

    assert_eq!(
        answer,
        r#"{"type":"refused","request":11,"reason":{"type":"denied","capability":"editor.open"}}"#
    );
}

// --- showing a file next to its text in HEAD ---

const DIFF_A: &str = r#"{"type":"open_diff","request":9,"path":"a.txt"}"#;

fn in_diff(rig: &Rig) -> bool {
    rig.app.state().workspace().active_is_diff()
}

fn in_changes(rig: &Rig) -> bool {
    rig.app.state().workspace().active_is_excerpt()
}

/// The diff of a file is the changes view only when the editor's status lists the file.
fn known(rig: &mut Rig, name: &str) {
    rig.app.git_changed();
    rig.wait_until("the status to list the file", |rig| {
        rig.app.state().git_status().is_some_and(|status| {
            status
                .entries
                .iter()
                .any(|entry| entry.path.ends_with(name))
        })
    });
}

#[test]
fn a_plugin_that_may_shows_a_file_against_head_and_is_told_when_it_is_there() {
    let mut rig = rig();
    std::fs::write(rig.root().join("a.txt"), "alpha\nchanged\n").unwrap();
    known(&mut rig, "a.txt");
    rig.load(asking(DIFF_A), OPEN);

    let answer = rig.ask(r#"{"type":"done","request":9}"#);

    assert_eq!(answer, r#"{"type":"done","request":9}"#);
    assert!(
        in_changes(&rig),
        "the changes view, not a diff tab of one file"
    );
    assert!(!in_diff(&rig));
    assert_eq!(open_file_name(&rig).as_deref(), Some("a.txt"));
}

#[test]
fn a_file_that_is_gone_from_the_disk_is_shown_against_head_with_an_empty_right_side() {
    let mut rig = rig();
    std::fs::remove_file(rig.root().join("a.txt")).unwrap();
    known(&mut rig, "a.txt");
    rig.load(asking(DIFF_A), OPEN);

    let answer = rig.ask(r#"{"type":"done","request":9}"#);

    assert_eq!(answer, r#"{"type":"done","request":9}"#);
    assert!(in_diff(&rig));
    // The right side has no file, and cannot be typed in.
    assert_eq!(open_file_name(&rig), None);
    assert!(rig.app.state().editor().buffer().is_read_only());
}

#[test]
fn a_file_that_is_neither_there_nor_in_head_has_nothing_to_show() {
    let mut rig = rig();
    rig.load(
        asking(r#"{"type":"open_diff","request":9,"path":"nothing-here.txt"}"#),
        OPEN,
    );

    let answer = rig.ask(r#""type":"refused""#);

    assert!(answer.contains(r#""type":"failed""#), "{answer}");
    assert!(
        answer.contains("neither on the disk nor in HEAD"),
        "{answer}"
    );
    assert!(!in_diff(&rig));
}

#[test]
fn a_diff_without_the_capability_is_refused_and_nothing_opens() {
    let mut rig = rig();
    rig.load(asking(DIFF_A), READ);

    let answer = rig.ask(r#""type":"refused""#);

    assert_eq!(
        answer,
        r#"{"type":"refused","request":9,"reason":{"type":"denied","capability":"editor.open"}}"#
    );
    assert!(!in_diff(&rig));
}

#[test]
fn a_diff_of_a_path_outside_the_repository_is_refused() {
    let mut rig = rig();
    rig.load(
        asking(r#"{"type":"open_diff","request":9,"path":"../outside.txt"}"#),
        OPEN,
    );

    let answer = rig.ask(r#""type":"refused""#);

    assert!(answer.contains(r#""type":"bad_argument""#), "{answer}");
}

#[test]
fn a_diff_in_a_folder_that_is_no_repository_is_refused() {
    let mut rig = rig_in(false);
    rig.load(asking(DIFF_A), OPEN);

    let answer = rig.ask(r#""type":"refused""#);

    assert!(answer.contains(r#""type":"no_repository""#), "{answer}");
}

#[test]
fn an_untracked_file_is_shown_with_nothing_on_the_left() {
    let mut rig = rig();
    known(&mut rig, "b.txt");
    rig.load(
        asking(r#"{"type":"open_diff","request":9,"path":"b.txt"}"#),
        OPEN,
    );

    let answer = rig.ask(r#"{"type":"done","request":9}"#);

    assert_eq!(answer, r#"{"type":"done","request":9}"#);
    assert!(in_changes(&rig));
    assert_eq!(open_file_name(&rig).as_deref(), Some("b.txt"));
}

#[test]
fn a_second_file_asked_for_goes_to_its_snippet_in_the_view_that_is_there() {
    let mut rig = rig();
    std::fs::write(rig.root().join("a.txt"), "alpha\nchanged\n").unwrap();
    known(&mut rig, "a.txt");
    rig.load(asking(DIFF_A), OPEN);
    rig.ask(r#"{"type":"done","request":9}"#);
    assert_eq!(open_file_name(&rig).as_deref(), Some("a.txt"));

    rig.app.handle_event(crate::event::Event::Plugin(
        crate::plugins::Notice::OpenDiff {
            plugin: "hello".into(),
            request: 10,
            path: "b.txt".to_owned(),
        },
    ));

    assert!(in_changes(&rig));
    assert_eq!(open_file_name(&rig).as_deref(), Some("b.txt"));
}

#[test]
fn a_file_the_changes_view_does_not_have_gets_the_diff_tab_of_one_file() {
    let mut rig = rig();
    // `a.txt` is as it is in HEAD, so it is not in the list; `b.txt` makes the list not empty.
    known(&mut rig, "b.txt");
    rig.load(asking(DIFF_A), OPEN);

    let answer = rig.ask(r#"{"type":"done","request":9}"#);

    assert_eq!(answer, r#"{"type":"done","request":9}"#);
    assert!(in_diff(&rig));
}

// --- stage all, unstage all, commit ---

const STAGE_ALL: &str = r#"{"type":"git_stage_all","request":11}"#;
const UNSTAGE_ALL: &str = r#"{"type":"git_unstage_all","request":12}"#;

fn commit_request(message: &str) -> String {
    format!(r#"{{"type":"git_commit","request":13,"message":"{message}"}}"#)
}

/// A rig whose repository may commit whatever the machine's own git config says.
fn committing_rig() -> Rig {
    let rig = rig();
    let root = rig.root();
    git(&root, &["config", "user.name", "Test"]);
    git(&root, &["config", "user.email", "test@example.com"]);
    git(&root, &["config", "commit.gpgsign", "false"]);
    rig
}

fn subjects(rig: &Rig) -> String {
    git(&rig.root(), &["log", "--format=%s"]).trim().to_owned()
}

#[test]
fn a_plugin_that_may_write_stages_everything_and_is_told_it_is_done() {
    let mut rig = rig();
    rig.load(asking(STAGE_ALL), WRITE);

    let answer = rig.ask(r#"{"type":"done","request":11}"#);

    assert_eq!(answer, r#"{"type":"done","request":11}"#);
    assert_eq!(staged(&rig), "b.txt");
}

#[test]
fn everything_is_unstaged_again() {
    let mut rig = rig();
    git(&rig.root(), &["add", "b.txt"]);
    rig.load(asking(UNSTAGE_ALL), WRITE);
    assert_eq!(staged(&rig), "b.txt");

    let answer = rig.ask(r#"{"type":"done","request":12}"#);

    assert_eq!(answer, r#"{"type":"done","request":12}"#);
    assert_eq!(staged(&rig), "");
}

#[test]
fn a_plugin_that_may_write_commits_what_is_staged() {
    let mut rig = committing_rig();
    git(&rig.root(), &["add", "b.txt"]);
    rig.load(asking(&commit_request("Add b")), WRITE);

    let answer = rig.ask(r#"{"type":"done","request":13}"#);

    assert_eq!(answer, r#"{"type":"done","request":13}"#);
    assert_eq!(subjects(&rig), "Add b\nfirst");
    assert_eq!(staged(&rig), "");
}

#[test]
fn what_git_says_after_a_commit_is_read_at_once() {
    let mut rig = committing_rig();
    git(&rig.root(), &["add", "b.txt"]);
    rig.load(asking(&commit_request("Add b")), WRITE);
    let started = Instant::now();

    rig.ask(r#"{"type":"done","request":13}"#);

    // The file that was untracked is committed, so nothing is left to tell about.
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "no wait for a burst of changes to end"
    );
}

#[test]
fn an_empty_commit_message_is_refused_as_a_bad_argument() {
    let mut rig = committing_rig();
    git(&rig.root(), &["add", "b.txt"]);
    rig.load(asking(&commit_request("  ")), WRITE);

    let answer = rig.ask(r#""type":"refused""#);

    assert_eq!(
        answer,
        r#"{"type":"refused","request":13,"reason":{"type":"bad_argument","detail":"the commit message is empty"}}"#
    );
    assert_eq!(subjects(&rig), "first");
}

#[test]
fn a_commit_with_nothing_staged_is_refused_with_its_own_reason() {
    let mut rig = committing_rig();
    rig.load(asking(&commit_request("Nothing")), WRITE);

    let answer = rig.ask(r#""type":"refused""#);

    assert_eq!(
        answer,
        r#"{"type":"refused","request":13,"reason":{"type":"nothing_staged"}}"#
    );
}

#[test]
fn the_three_new_requests_need_the_capability_to_write() {
    // Each starts from what its request would change: stage-all needs something that is not
    // staged yet, the other two something that is.
    for (request, id, staged_before) in [
        (STAGE_ALL.to_owned(), 11, ""),
        (UNSTAGE_ALL.to_owned(), 12, "b.txt"),
        (commit_request("x"), 13, "b.txt"),
    ] {
        let mut rig = rig();
        if !staged_before.is_empty() {
            git(&rig.root(), &["add", staged_before]);
        }
        rig.load(asking(&request), READ);

        let answer = rig.ask(r#""type":"refused""#);

        assert_eq!(
            answer,
            format!(
                r#"{{"type":"refused","request":{id},"reason":{{"type":"denied","capability":"git.write"}}}}"#
            )
        );
        assert_eq!(staged(&rig), staged_before, "nothing changed");
        assert_eq!(subjects(&rig), "first");
    }
}

#[test]
fn the_new_requests_in_a_folder_that_is_no_repository_are_refused() {
    let mut rig = rig_in(false);
    rig.load(asking(STAGE_ALL), WRITE);

    let answer = rig.ask(r#""type":"refused""#);

    assert_eq!(
        answer,
        r#"{"type":"refused","request":11,"reason":{"type":"no_repository"}}"#
    );
}

// --- fetch, pull, push ---

const REMOTE: &[Capability] = &[Capability::GitRemote];
const FETCH: &str = r#"{"type":"git_fetch","request":21}"#;
const PULL: &str = r#"{"type":"git_pull","request":22}"#;
const PUSH: &str = r#"{"type":"git_push","request":23}"#;

/// A rig whose repository has a server (a bare repository in a folder of its own)
/// that `main` follows, and a second clone of it to make changes there.
fn remote_rig() -> (Rig, PathBuf, PathBuf) {
    let mut rig = rig();
    let root = rig.root();
    let server = tempfile::tempdir().unwrap();
    // Not canonical: on Windows that is `\\?\C:\...`, which git reads as a host name.
    let bare = server.path().to_path_buf();
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    git(&root, &["config", "user.name", "Test"]);
    git(&root, &["config", "user.email", "test@example.com"]);
    git(&root, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&root, &["push", "-q", "-u", "origin", "main"]);
    let other_dir = tempfile::tempdir().unwrap();
    let other = other_dir.path().join("other");
    git(
        &bare,
        &[
            "clone",
            "-q",
            bare.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    git(&other, &["config", "user.name", "Test"]);
    git(&other, &["config", "user.email", "test@example.com"]);
    rig.extra.push(server);
    rig.extra.push(other_dir);
    (rig, bare, other)
}

fn behind_and_ahead(rig: &Rig) -> (u32, u32) {
    let status = rig.app.state().git_status().unwrap();
    (status.branch.behind, status.branch.ahead)
}

#[test]
fn a_plugin_that_may_use_the_remote_pushes_and_is_told_it_is_done() {
    let (mut rig, bare, _) = remote_rig();
    std::fs::write(rig.root().join("c.txt"), "c\n").unwrap();
    git(&rig.root(), &["add", "c.txt"]);
    git(&rig.root(), &["commit", "-q", "-m", "local"]);
    rig.load(asking(PUSH), REMOTE);

    let answer = rig.ask(r#"{"type":"done","request":23}"#);

    assert_eq!(answer, r#"{"type":"done","request":23}"#);
    let on_server = git(&bare, &["log", "--format=%s", "-1"]);
    assert_eq!(on_server.trim(), "local");
}

#[test]
fn fetch_then_pull_bring_the_changes_of_the_server() {
    let (mut rig, _, other) = remote_rig();
    std::fs::write(other.join("d.txt"), "d\n").unwrap();
    git(&other, &["add", "d.txt"]);
    git(&other, &["commit", "-q", "-m", "elsewhere"]);
    git(&other, &["push", "-q"]);
    rig.load(asking(FETCH), REMOTE);
    rig.ask(r#"{"type":"done","request":21}"#);
    rig.wait_until("to be behind", |rig| behind_and_ahead(rig) == (1, 0));
    assert!(!rig.root().join("d.txt").exists(), "a fetch only fetches");

    rig.load(asking(PULL), REMOTE);
    let answer = rig.ask(r#"{"type":"done","request":22}"#);

    assert_eq!(answer, r#"{"type":"done","request":22}"#);
    assert!(rig.root().join("d.txt").exists());
    rig.wait_until("to be level", |rig| behind_and_ahead(rig) == (0, 0));
}

#[test]
fn a_pull_that_cannot_move_forward_is_refused_with_gits_text_and_shown_to_the_user() {
    let (mut rig, _, other) = remote_rig();
    std::fs::write(other.join("d.txt"), "d\n").unwrap();
    git(&other, &["add", "d.txt"]);
    git(&other, &["commit", "-q", "-m", "elsewhere"]);
    git(&other, &["push", "-q"]);
    std::fs::write(rig.root().join("c.txt"), "c\n").unwrap();
    git(&rig.root(), &["add", "c.txt"]);
    git(&rig.root(), &["commit", "-q", "-m", "local"]);
    rig.load(asking(PULL), REMOTE);

    let answer = rig.ask(r#""type":"refused""#);

    assert!(answer.contains(r#""type":"failed""#), "{answer}");
    assert!(answer.to_lowercase().contains("fast-forward") || answer.contains("diverging"));
    assert!(!rig.root().join(".git/MERGE_HEAD").exists());
    let shown = rig.app.state().latest_notification().unwrap_or_default();
    assert!(shown.contains("pull"), "the user is told: {shown}");
}

#[test]
fn the_three_remote_requests_and_the_stop_need_the_capability_for_the_remote() {
    // Each starts from what its request would change: a fetch or a pull has a commit on the
    // server to bring, a push has a commit of its own to send.
    for (request, id, server_ahead) in [
        (FETCH, 21, true),
        (PULL, 22, true),
        (PUSH, 23, false),
        (r#"{"type":"git_cancel","request":24}"#, 24, false),
    ] {
        // Writing to the repository is not the same as reaching the network.
        let (mut rig, bare, other) = remote_rig();
        if server_ahead {
            std::fs::write(other.join("d.txt"), "d\n").unwrap();
            git(&other, &["add", "d.txt"]);
            git(&other, &["commit", "-q", "-m", "elsewhere"]);
            git(&other, &["push", "-q"]);
        } else {
            std::fs::write(rig.root().join("c.txt"), "c\n").unwrap();
            git(&rig.root(), &["add", "c.txt"]);
            git(&rig.root(), &["commit", "-q", "-m", "local"]);
        }
        let on_server = git(&bare, &["rev-parse", "main"]);
        let tracking = git(&rig.root(), &["rev-parse", "origin/main"]);
        rig.load(asking(request), BOTH);

        let answer = rig.ask(r#""type":"refused""#);

        assert_eq!(
            answer,
            format!(
                r#"{{"type":"refused","request":{id},"reason":{{"type":"denied","capability":"git.remote"}}}}"#
            )
        );
        assert_eq!(
            git(&bare, &["rev-parse", "main"]),
            on_server,
            "nothing was pushed"
        );
        assert_eq!(
            git(&rig.root(), &["rev-parse", "origin/main"]),
            tracking,
            "nothing was fetched"
        );
        assert!(!rig.root().join("d.txt").exists(), "nothing was pulled");
    }
}

#[test]
fn a_stop_with_nothing_running_is_done() {
    let (mut rig, _, _) = remote_rig();
    rig.load(asking(r#"{"type":"git_cancel","request":24}"#), REMOTE);

    let answer = rig.ask(r#"{"type":"done","request":24}"#);

    assert_eq!(answer, r#"{"type":"done","request":24}"#);
}

/// A `git` that waits for ever when asked to fetch, pull or push and is the real one
/// otherwise.
#[cfg(unix)]
fn slow_remote_git(dir: &Path) -> crate::git::Git {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("slow-git");
    std::fs::write(
        &script,
        "#!/bin/sh\ncase \"$*\" in\n  *fetch*|*pull*|*push*) sleep 30 ;;\n  *) exec git \"$@\" ;;\nesac\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    crate::git::Git::with_program(script, Duration::from_secs(5))
}

#[cfg(unix)]
fn slow_rig() -> (Rig, tempfile::TempDir) {
    let (mut rig, _, _) = remote_rig();
    let tool_dir = tempfile::tempdir().unwrap();
    let tool = slow_remote_git(tool_dir.path());
    rig.app = std::mem::replace(
        &mut rig.app,
        App::new(AppState::new(Editor::new(Buffer::from_text("")))),
    )
    .with_git_tool(tool);
    (rig, tool_dir)
}

#[cfg(unix)]
#[test]
fn a_second_remote_command_is_refused_while_one_runs_and_esc_stops_the_first() {
    let (mut rig, _tools) = slow_rig();
    rig.load(asking(FETCH), REMOTE);
    rig.app.run_action(Action::Plugin("hello:go".into()));
    rig.app.run_action(Action::FocusPluginView("hello".into()));

    // The same action again: the first has not ended.
    let busy = rig.ask(r#""type":"refused""#);
    assert_eq!(
        busy,
        r#"{"type":"refused","request":21,"reason":{"type":"busy"}}"#
    );

    let started = Instant::now();
    rig.app.handle_input(crossterm::event::Event::Key(
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyModifiers::NONE,
        ),
    ));
    rig.wait_until("the stop", |rig| {
        rig.seen
            .iter()
            .any(|text| text.contains(r#""reason":{"type":"cancelled"}"#))
    });

    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(
        rig.app.state().focus(),
        crate::app::state::Focus::Plugin,
        "esc stopped the command and went no further"
    );
    // A stop is not a failure to tell the user about.
    let shown = rig.app.state().latest_notification().unwrap_or_default();
    assert!(!shown.contains("failed"), "{shown}");
}

#[cfg(unix)]
#[test]
fn the_plugin_can_stop_the_command_itself() {
    let (mut rig, _tools) = slow_rig();
    rig.load(asking(FETCH), REMOTE);
    rig.app.run_action(Action::Plugin("hello:go".into()));
    // The second ask is refused as busy: by then the first is running.
    let busy = rig.ask(r#""type":"refused""#);
    assert!(busy.contains(r#""type":"busy""#), "{busy}");
    // The stop, as a plugin would ask for it.
    rig.app.handle_event(crate::event::Event::Plugin(
        crate::plugins::Notice::GitWrite {
            plugin: "hello".into(),
            request: 24,
            op: crate::plugins::WriteOp::Cancel,
        },
    ));

    rig.wait_until("the stop", |rig| {
        rig.seen
            .iter()
            .any(|text| text.contains(r#""reason":{"type":"cancelled"}"#))
    });
    rig.wait_until("it is told the stop was done", |rig| {
        rig.seen
            .iter()
            .any(|text| text.contains(r#"{"type":"done","request":24}"#))
    });
}

// --- throwing changes away ---

const DISCARD_B: &str =
    r#"{"type":"git_discard","request":8,"path":"b.txt","section":"untracked"}"#;

impl Rig {
    /// Makes the plugin ask and waits until the question to the user is on the screen.
    fn ask_the_user(&mut self) {
        self.app.run_action(Action::Plugin("hello:go".into()));
        self.wait_until("the question", |rig| rig.app.state().confirm().is_some());
    }

    fn say(&mut self, key: char) {
        self.app.handle_input(crossterm::event::Event::Key(
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char(key),
                crossterm::event::KeyModifiers::NONE,
            ),
        ));
    }
}

#[test]
fn nothing_is_thrown_away_until_the_user_says_yes() {
    let mut rig = rig();
    rig.load(asking(DISCARD_B), WRITE);

    rig.ask_the_user();

    assert!(rig.root().join("b.txt").exists(), "asked, not done");
    rig.say('y');
    rig.wait_until("the file to go", |rig| !rig.root().join("b.txt").exists());
}

#[test]
fn a_yes_throws_the_changes_away_and_the_plugin_is_told_it_is_done() {
    let mut rig = rig();
    rig.load(asking(DISCARD_B), WRITE);
    rig.ask_the_user();
    let before = rig.seen.len();

    rig.say('y');
    rig.wait_until("done", |rig| {
        rig.seen[before.min(rig.seen.len())..]
            .iter()
            .any(|text| text == r#"{"type":"done","request":8}"#)
    });

    assert!(!rig.root().join("b.txt").exists());
}

#[test]
fn a_no_keeps_the_file_and_tells_the_plugin_it_was_cancelled() {
    let mut rig = rig();
    rig.load(asking(DISCARD_B), WRITE);
    rig.ask_the_user();
    let before = rig.seen.len();

    rig.say('n');
    rig.wait_until("the cancel", |rig| {
        rig.seen[before.min(rig.seen.len())..]
            .iter()
            .any(|text| text == r#"{"type":"refused","request":8,"reason":{"type":"cancelled"}}"#)
    });

    assert!(rig.root().join("b.txt").exists());
}

#[test]
fn discarding_without_the_capability_is_refused_and_the_user_is_not_asked() {
    let mut rig = rig();
    rig.load(asking(DISCARD_B), READ);

    let answer = rig.ask(r#""type":"refused""#);

    assert_eq!(
        answer,
        r#"{"type":"refused","request":8,"reason":{"type":"denied","capability":"git.write"}}"#
    );
    assert!(rig.app.state().confirm().is_none());
    assert!(rig.root().join("b.txt").exists());
}

#[test]
fn a_section_that_cannot_be_discarded_is_refused_without_asking() {
    let mut rig = rig();
    rig.load(
        asking(r#"{"type":"git_discard","request":9,"path":"b.txt","section":"conflicts"}"#),
        WRITE,
    );

    let answer = rig.ask(r#""type":"refused""#);

    assert!(answer.contains(r#""type":"bad_argument""#), "{answer}");
    assert!(rig.app.state().confirm().is_none());
}
