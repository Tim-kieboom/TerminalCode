//! A diff of the file in front against `HEAD`: asked for from the palette, shown in a tab,
//! and followed when `HEAD` moves.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use tokio::sync::mpsc;

use crate::app::App;
use crate::app::state::AppState;
use crate::components::prepare_and_render;
use crate::event::Event;
use crate::event::action::Action;

struct Rig {
    app: App,
    events: mpsc::Receiver<Event>,
    terminal: Terminal<TestBackend>,
    dir: tempfile::TempDir,
}

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
}

/// A repository with `a.txt` committed as `committed`, and `a.txt` open in the editor as it
/// is on disk now, `working`.
fn rig(committed: &str, working: &str) -> Rig {
    rig_of("a.txt", committed, working)
}

/// [`rig`] for a file with another name, so that its language is another.
fn rig_of(name: &str, committed: &str, working: &str) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join(name), committed).unwrap();
    git(root, &["add", name]);
    git(root, &["commit", "-q", "-m", "first"]);
    std::fs::write(root.join(name), working).unwrap();

    let mut state = AppState::default();
    state.open_project(root).unwrap();
    state.workspace_mut().open_path(&root.join(name)).unwrap();
    let (tx, events) = mpsc::channel(1024);
    let mut rig = Rig {
        app: App::new(state).with_events(tx),
        events,
        terminal: Terminal::new(TestBackend::new(120, 20)).unwrap(),
        dir,
    };
    rig.app.git_changed();
    rig.refresh_git();
    rig
}

impl Rig {
    fn root(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    fn screen(&mut self) -> String {
        let app = &mut self.app;
        self.terminal
            .draw(|frame| prepare_and_render(frame, app.state_mut()))
            .unwrap();
        self.terminal.backend().to_string()
    }

    fn said(&self) -> Vec<String> {
        self.app
            .state()
            .notifications()
            .texts()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    /// Waits for the refresh that is wanted and handles its answer (and what that asks for).
    fn refresh_git(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self
            .app
            .git_deadline()
            .is_some_and(|at| Instant::now() < at)
        {
            assert!(Instant::now() < deadline, "the refresh never became due");
            std::thread::sleep(Duration::from_millis(10));
        }
        self.app.git_due();
        self.pump_until("the answer of git", |event| {
            matches!(event, Event::GitStatus { .. })
        });
    }

    /// Handles events until one that `last` says is the last has been handled.
    fn pump_until(&mut self, what: &str, last: impl Fn(&Event) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match self.events.try_recv() {
                Ok(event) => {
                    let done = last(&event);
                    self.app.handle_event(event);
                    if done {
                        return;
                    }
                }
                Err(_) => {
                    assert!(Instant::now() < deadline, "timed out waiting for {what}");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }

    fn open_diff(&mut self) {
        self.app.run_action(Action::GitOpenDiff);
        self.pump_until("the text of HEAD", |event| {
            matches!(event, Event::GitHead { .. })
        });
    }
}

#[test]
fn open_diff_shows_the_committed_text_next_to_the_one_being_edited() {
    let mut rig = rig("alpha\nbeta\n", "alpha\nBETA\n");

    rig.open_diff();

    let screen = rig.screen();
    assert!(screen.contains("(diff)"), "{screen}");
    assert!(
        screen.contains("beta") && screen.contains("BETA"),
        "{screen}"
    );
    assert!(
        screen.contains("HEAD ") && screen.contains("Working copy"),
        "{screen}"
    );
}

#[test]
fn a_file_that_is_not_in_the_repository_yet_has_nothing_on_the_left() {
    let mut rig = rig("alpha\n", "alpha\n");
    let fresh = rig.root().join("fresh.txt");
    std::fs::write(&fresh, "only here\n").unwrap();
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&fresh)
        .unwrap();

    rig.open_diff();

    let screen = rig.screen();
    assert!(
        screen.contains("(diff)") && screen.contains("only here"),
        "{screen}"
    );
}

#[test]
fn a_buffer_without_a_file_says_to_save_it_first() {
    let mut rig = rig("alpha\n", "alpha\n");
    rig.app.state_mut().workspace_mut().new_file();

    rig.app.run_action(Action::GitOpenDiff);

    assert!(
        rig.said()
            .iter()
            .any(|text| text.contains("save this one first")),
        "{:?}",
        rig.said()
    );
}

#[test]
fn a_binary_file_is_not_compared() {
    let mut rig = rig("alpha\n", "alpha\n");
    let root = rig.root();
    // HEAD gets a binary a.txt; the editor still has the text.
    std::fs::write(root.join("a.txt"), [0u8, 1, 2, 0, 255]).unwrap();
    git(&root, &["commit", "-q", "-a", "-m", "binary"]);
    std::fs::write(root.join("a.txt"), "alpha\n").unwrap();

    rig.open_diff();

    assert!(
        rig.said().iter().any(|text| text.contains("not text")),
        "{:?}",
        rig.said()
    );
    assert!(!rig.app.state().workspace().active_is_diff());
}

#[test]
fn a_commit_makes_the_left_side_the_new_head_and_leaves_no_changes() {
    let mut rig = rig("alpha\nbeta\n", "alpha\nBETA\n");
    rig.open_diff();
    assert!(!rig.screen().contains("no changes"));

    let root = rig.root();
    git(&root, &["commit", "-q", "-a", "-m", "second"]);
    rig.app.git_changed();
    rig.refresh_git();
    rig.pump_until("the new text of HEAD", |event| {
        matches!(event, Event::GitHead { open: false, .. })
    });

    let screen = rig.screen();
    assert!(screen.contains("no changes"), "{screen}");
    assert!(screen.contains("(diff)"), "the tab stays: {screen}");
}

impl Rig {
    fn cursor_line(&self) -> usize {
        self.app.state().editor().selections().primary().head().line
    }

    /// Takes the index text git was asked for, which the bars of the gutter are against.
    fn take_base(&mut self) {
        self.pump_until("the index text", |event| {
            matches!(event, Event::GitBase { .. })
        });
    }
}

#[test]
fn in_the_editor_the_jump_goes_by_the_bars_of_the_gutter_and_goes_round() {
    let mut rig = rig("a\nb\nc\nd\ne\n", "a\nB\nc\nd\nE\n");
    rig.take_base();
    rig.screen();

    rig.app.run_action(Action::NextChange);
    assert_eq!(rig.cursor_line(), 1);
    rig.app.run_action(Action::NextChange);
    assert_eq!(rig.cursor_line(), 4);
    rig.app.run_action(Action::NextChange);
    assert_eq!(rig.cursor_line(), 1);
    assert!(
        rig.said()
            .iter()
            .any(|text| text.contains("back at the first")),
        "{:?}",
        rig.said()
    );
    rig.app.run_action(Action::PreviousChange);
    assert_eq!(rig.cursor_line(), 4);
    assert!(
        rig.said()
            .iter()
            .any(|text| text.contains("back at the last")),
        "{:?}",
        rig.said()
    );
}

#[test]
fn in_the_editor_a_staged_change_is_not_a_stop() {
    let mut rig = rig("a\nb\nc\n", "a\nB\nc\n");
    let root = rig.root();
    git(&root, &["add", "a.txt"]);
    rig.app.git_changed();
    rig.refresh_git();
    rig.take_base();
    rig.screen();

    rig.app.run_action(Action::NextChange);

    assert!(
        rig.said().iter().any(|text| text.contains("no changes")),
        "{:?}",
        rig.said()
    );
}

#[test]
fn next_change_with_no_change_says_so() {
    let mut rig = rig("alpha\n", "alpha\n");

    rig.app.run_action(Action::NextChange);

    assert!(
        rig.said().iter().any(|text| text.contains("no changes")),
        "{:?}",
        rig.said()
    );
}

#[test]
fn ctrl_click_on_the_marker_of_the_gutter_opens_the_diff_and_a_plain_click_does_not() {
    use crossterm::event::{
        Event as InputEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    let mut rig = rig("alpha\nbeta\n", "alpha\nBETA\n");
    let screen = rig.screen();
    let (row, line) = screen
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("BETA"))
        .unwrap();
    // The marker is the column just before the text (the screen's lines are quoted).
    let line = line.trim_start_matches('"');
    let column = line[..line.find("BETA").unwrap()].chars().count() - 1;
    let mouse = |modifiers| {
        InputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: column as u16,
            row: row as u16,
            modifiers,
        })
    };

    rig.app.handle_input(mouse(KeyModifiers::NONE));
    assert!(!rig.app.state().workspace().active_is_diff());

    rig.app.handle_input(mouse(KeyModifiers::CONTROL));
    rig.pump_until("the text of HEAD", |event| {
        matches!(event, Event::GitHead { .. })
    });

    assert!(rig.app.state().workspace().active_is_diff());
}

#[test]
fn a_diff_a_plugin_asks_for_is_the_changes_view_and_keeps_the_keyboard_where_it_is() {
    use crate::app::state::Focus;
    let mut rig = rig("alpha\nbeta\n", "alpha\nBETA\n");
    rig.app.state_mut().set_focus(Focus::Explorer);

    rig.app
        .handle_event(Event::Plugin(crate::plugins::Notice::OpenDiff {
            plugin: "git".into(),
            request: 1,
            path: "a.txt".to_owned(),
        }));
    rig.pump_until("the changes", |event| {
        matches!(event, Event::GitChanges { .. })
    });

    assert!(rig.app.state().workspace().active_is_excerpt());
    assert_eq!(
        rig.app.state().focus(),
        Focus::Explorer,
        "a plugin's list goes on to the next file"
    );
}

// --- the changes view ---

impl Rig {
    /// Draws and takes the worker's answers until it owes none.
    fn draw_colored(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let app = &mut self.app;
            self.terminal
                .draw(|frame| prepare_and_render(frame, app.state_mut()))
                .unwrap();
            if !self.app.state().workspace().highlights_pending() {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the syntax worker never answered"
            );
            match self.events.try_recv() {
                Ok(event) => self.app.handle_event(event),
                Err(_) => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    }

    fn open_changes(&mut self) {
        self.app.run_action(Action::GitOpenChanges);
        self.pump_until("the comparison", |event| {
            matches!(event, Event::GitChanges { .. })
        });
    }
}

#[test]
fn open_changes_shows_the_old_line_on_the_left_in_the_row_of_the_new_one() {
    let mut rig = rig("one\ntwo\nthree\n", "one\nTWO\nthree\n");

    rig.open_changes();

    let screen = rig.screen();
    assert!(screen.contains("Changes (2)"), "{screen}");
    let row = screen
        .lines()
        .find(|row| row.contains("two") && row.contains("TWO"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(row.find("two") < row.find("TWO"), "{screen}");
}

#[test]
fn the_split_can_be_turned_off_for_the_old_lines_in_red_above_the_new_ones() {
    let mut rig = rig("one\ntwo\nthree\n", "one\nTWO\nthree\n");
    rig.open_changes();

    rig.app.run_action(Action::ExcerptToggleSplit);

    let screen = rig.screen();
    let old = screen
        .lines()
        .position(|row| row.contains(" - two"))
        .unwrap();
    let new = screen.lines().position(|row| row.contains("TWO")).unwrap();
    assert_eq!(new, old + 1, "{screen}");
}

#[test]
fn open_changes_compares_the_text_in_the_editor_not_the_one_on_the_disk() {
    let mut rig = rig("one\ntwo\n", "one\ntwo\n");
    rig.app
        .state_mut()
        .edit(|editor| editor.insert_text("typed ").unwrap());

    rig.open_changes();

    let screen = rig.screen();
    let row = screen
        .lines()
        .find(|row| row.contains("typed one"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(row.contains("1 one"), "{screen}");
}

#[test]
fn reverting_a_hunk_puts_the_old_line_back_and_the_list_is_made_again() {
    let mut rig = rig("one\ntwo\nthree\n", "one\nTWO\nthree\n");
    rig.open_changes();
    rig.app
        .state_mut()
        .workspace_mut()
        .cross_snippet(crate::components::editor::Motion::Down);

    rig.app.run_action(Action::ExcerptRevertHunk);
    rig.pump_until("the list again", |event| {
        matches!(event, Event::GitChanges { .. })
    });

    let workspace = rig.app.state().workspace();
    let document = workspace.active_document_id().unwrap();
    let text = workspace.document_info(document).unwrap().2.text();
    assert_eq!(text, "one\ntwo\nthree\n");
    assert!(
        rig.said()
            .iter()
            .any(|text| text.contains("no changes against HEAD")),
        "{:?}",
        rig.said()
    );
}

#[test]
fn open_changes_without_changes_says_so_and_opens_nothing() {
    let mut rig = rig("one\n", "one\n");

    rig.open_changes();

    assert!(
        rig.said()
            .iter()
            .any(|text| text.contains("no changes against HEAD")),
        "{:?}",
        rig.said()
    );
    assert!(!rig.screen().contains("Changes ("));
}

#[test]
fn a_second_open_changes_makes_the_list_of_the_tab_there_is_again() {
    let mut rig = rig("one\ntwo\n", "one\nTWO\n");
    rig.open_changes();
    std::fs::write(rig.root().join("b.txt"), "new\n").unwrap();
    rig.app.git_changed();
    rig.refresh_git();

    rig.open_changes();

    let screen = rig.screen();
    assert!(screen.contains("Changes (3)"), "{screen}");
    assert_eq!(screen.matches("Changes (").count(), 1, "{screen}");
}

#[test]
fn both_sides_of_the_changes_view_are_colored() {
    use super::highlight_tests::{KEYWORD, color_of};
    let mut rig = rig_of(
        "a.rs",
        "fn old() {}\nfn keep() {}\n",
        "fn new() {}\nfn keep() {}\n",
    );
    rig.open_changes();

    rig.draw_colored();

    // The old text is on the left, the document on the right.
    assert_eq!(color_of(&rig.terminal, "fn old"), Some(KEYWORD));
    assert_eq!(color_of(&rig.terminal, "fn new"), Some(KEYWORD));
}

#[test]
fn the_old_side_of_a_diff_is_colored_where_the_view_is_scrolled_to() {
    use super::highlight_tests::{KEYWORD, color_of};
    let lines = |last: &str| -> String {
        (0..99)
            .map(|line| format!("fn f{line}() {{}}\n"))
            .chain([format!("fn {last}() {{}}\n")])
            .collect()
    };
    let mut rig = rig_of("a.rs", &lines("f99"), &lines("g99"));
    // The cursor is on the last line, so that the view is scrolled down to it.
    rig.app
        .state_mut()
        .edit(|editor| editor.go_to(crate::buffer::Position::new(99, 0)));
    rig.open_diff();

    rig.draw_colored();

    assert_eq!(color_of(&rig.terminal, "fn f99"), Some(KEYWORD));
}

// --- the commit view ---

impl Rig {
    /// Commits what is on the disk now, as `message`.
    fn commit_working(&self, message: &str) {
        git(&self.root(), &["add", "-A"]);
        git(&self.root(), &["commit", "-q", "-m", message]);
    }

    /// Asks for the commit `rev` and handles events until the answer is in.
    fn open_commit(&mut self, rev: &str) {
        self.app.open_commit(rev, true);
        self.pump_until("the commit", |event| {
            matches!(event, Event::GitCommit { .. })
        });
    }
}

#[test]
fn a_commit_is_shown_with_what_it_changed_and_cannot_be_edited() {
    let mut rig = rig("alpha\nbeta\n", "alpha\nBETA\n");
    rig.commit_working("second");

    rig.open_commit("HEAD");

    assert!(rig.app.state().workspace().active_is_excerpt());
    let screen = rig.screen();
    assert!(screen.contains("BETA"), "{screen}");
    assert!(
        screen.contains("beta"),
        "the old line is on the left: {screen}"
    );
    assert!(
        screen.contains("second"),
        "the subject is in the tab: {screen}"
    );
    assert!(rig.app.state().editor().buffer().is_read_only());
    // The file on the disk is not the commit's document.
    assert_eq!(
        std::fs::read_to_string(rig.root().join("a.txt")).unwrap(),
        "alpha\nBETA\n"
    );
}

#[test]
fn another_commit_is_shown_in_the_same_tab() {
    let mut rig = rig("alpha\nbeta\n", "alpha\nBETA\n");
    rig.commit_working("second");
    rig.open_commit("HEAD");
    let tabs = rig.app.state().workspace().tab_count_for_test();

    rig.open_commit("HEAD~1");

    assert_eq!(rig.app.state().workspace().tab_count_for_test(), tabs);
    let screen = rig.screen();
    assert!(screen.contains("first"), "{screen}");
    assert!(!screen.contains("BETA"), "{screen}");
    assert!(screen.contains("beta"), "{screen}");
}

#[test]
fn the_documents_of_the_commit_before_are_closed_when_another_is_shown() {
    let mut rig = rig("alpha\nbeta\n", "alpha\nBETA\n");
    rig.commit_working("second");
    rig.open_commit("HEAD");
    rig.screen();
    let documents = rig.app.state().workspace().document_count();

    rig.open_commit("HEAD~1");
    rig.screen();
    rig.open_commit("HEAD");
    rig.screen();

    assert_eq!(rig.app.state().workspace().document_count(), documents);
}

#[test]
fn something_that_is_not_a_commit_is_said_and_opens_nothing() {
    let mut rig = rig("alpha\n", "alpha\n");
    let tabs = rig.app.state().workspace().tab_count_for_test();

    rig.open_commit("nothing-like-it");

    assert_eq!(rig.app.state().workspace().tab_count_for_test(), tabs);
    assert!(
        rig.said()
            .iter()
            .any(|text| text.contains("is not a commit")),
        "{:?}",
        rig.said()
    );
}

#[test]
fn both_sides_of_a_commit_are_colored_by_the_language_of_the_file() {
    use super::highlight_tests::{KEYWORD, color_of};
    let mut rig = rig_of(
        "a.rs",
        "fn old() {}\nfn keep() {}\n",
        "fn new() {}\nfn keep() {}\n",
    );
    rig.commit_working("second");
    rig.open_commit("HEAD");

    rig.draw_colored();

    assert_eq!(color_of(&rig.terminal, "fn old"), Some(KEYWORD));
    assert_eq!(color_of(&rig.terminal, "fn new"), Some(KEYWORD));
}

// --- many hunks in one file, and a refresh as the real loop runs ---

impl Rig {
    fn refresh_changes(&mut self) {
        self.app.run_action(Action::ExcerptRefresh);
        self.pump_until("the comparison", |event| {
            matches!(event, Event::GitChanges { .. })
        });
    }

    /// Runs as the real loop does: draws only when the app asked for a frame, and takes what
    /// the workers send, until nothing more comes for a while.
    fn settle(&mut self) {
        let mut quiet_since = Instant::now();
        loop {
            if self.app.needs_redraw() {
                let app = &mut self.app;
                self.terminal
                    .draw(|frame| prepare_and_render(frame, app.state_mut()))
                    .unwrap();
                self.app.mark_drawn();
                quiet_since = Instant::now();
            }
            match self.events.try_recv() {
                Ok(event) => {
                    self.app.handle_event(event);
                    quiet_since = Instant::now();
                }
                Err(_) => std::thread::sleep(Duration::from_millis(2)),
            }
            if quiet_since.elapsed() > Duration::from_millis(400) {
                return;
            }
        }
    }
}

/// A file of `count` functions, 30 lines apart, with `name` in each.
fn spread(name: &str, count: usize) -> String {
    (0..count)
        .map(|n| {
            let filler: String = (0..28).map(|line| format!("// {n} {line}\n")).collect();
            format!("fn {name}{n}() {{}}\n{filler}")
        })
        .collect()
}

#[test]
fn every_hunk_of_a_file_with_many_of_them_is_colored_on_both_sides() {
    use super::highlight_tests::{KEYWORD, color_of};
    // Twelve hunks in one file: more than the eight places the worker used to be asked about.
    let mut rig = rig_of("a.rs", &spread("old", 12), &spread("new", 12));
    rig.terminal = Terminal::new(TestBackend::new(120, 400)).unwrap();
    rig.open_changes();

    rig.settle();

    for n in 0..12 {
        for (side, name) in [("old", "old"), ("new", "new")] {
            let text = format!("fn {name}{n}(");
            assert_eq!(
                color_of(&rig.terminal, &text),
                Some(KEYWORD),
                "{side} side of hunk {n}"
            );
        }
    }
}

#[test]
fn a_refresh_colors_the_old_side_again_without_a_key_press() {
    use super::highlight_tests::{KEYWORD, color_of};
    let mut rig = rig_of(
        "a.rs",
        "fn old() {}\nfn keep() {}\n",
        "fn new() {}\nfn keep() {}\n",
    );
    rig.open_changes();
    rig.settle();
    assert_eq!(
        color_of(&rig.terminal, "fn old"),
        Some(KEYWORD),
        "after open"
    );

    rig.refresh_changes();
    rig.settle();

    assert_eq!(
        color_of(&rig.terminal, "fn new"),
        Some(KEYWORD),
        "after refresh: new"
    );
    assert_eq!(
        color_of(&rig.terminal, "fn old"),
        Some(KEYWORD),
        "after refresh: old"
    );
}

// --- a deleted file in the Changes tab ---

impl Rig {
    /// The wheel turned `notches` times down over the middle of the pane.
    fn wheel_down(&mut self, notches: usize) {
        for _ in 0..notches {
            self.app.handle_input(crossterm::event::Event::Mouse(
                crossterm::event::MouseEvent {
                    kind: crossterm::event::MouseEventKind::ScrollDown,
                    column: 50,
                    row: 10,
                    modifiers: crossterm::event::KeyModifiers::NONE,
                },
            ));
        }
        self.settle();
    }
}

/// A repository with `a.txt` and `c.txt` changed and `b_big.rs`, of 60 lines, deleted.
fn rig_with_a_big_deleted_file() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"]);
    let big: String = (0..60)
        .map(|n| format!("line {n} of the big file\n"))
        .collect();
    std::fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(root.join("b_big.rs"), &big).unwrap();
    std::fs::write(root.join("c.txt"), "three\nfour\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "first"]);
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::remove_file(root.join("b_big.rs")).unwrap();
    std::fs::write(root.join("c.txt"), "three\nFOUR\n").unwrap();
    let mut state = AppState::default();
    state.open_project(root).unwrap();
    state
        .workspace_mut()
        .open_path(&root.join("a.txt"))
        .unwrap();
    let (tx, events) = mpsc::channel(1024);
    let mut rig = Rig {
        app: App::new(state).with_events(tx),
        events,
        terminal: Terminal::new(TestBackend::new(100, 24)).unwrap(),
        dir,
    };
    rig.app.git_changed();
    rig.refresh_git();
    rig.open_changes();
    rig.settle();
    rig
}

/// The numbers of the deleted file's lines on the screen, top to bottom.
fn deleted_lines_shown(screen: &str) -> Vec<usize> {
    screen
        .lines()
        .filter_map(|row| {
            let rest = row.split(" - line ").nth(1)?;
            rest.split_whitespace().next()?.parse().ok()
        })
        .collect()
}

#[test]
fn the_wheel_scrolls_the_lines_of_a_deleted_file_it_does_not_cut_them_off_below() {
    let mut rig = rig_with_a_big_deleted_file();
    rig.wheel_down(2);
    rig.wheel_down(2);

    let shown = deleted_lines_shown(&rig.screen());

    // The wheel moves three rows a notch, so four notches have taken twelve rows off the top,
    // the file's first line among them, and the rest follows without a gap.
    let first = shown[0];
    assert!(
        first > 3,
        "the file did not move: it starts at line {first}"
    );
    let wanted: Vec<usize> = (first..first + shown.len()).collect();
    assert_eq!(shown, wanted, "the lines are one run");
}

#[test]
fn the_end_of_a_deleted_file_is_reached_and_the_next_file_follows_it() {
    let mut rig = rig_with_a_big_deleted_file();

    rig.wheel_down(16);

    let screen = rig.screen();
    let shown = deleted_lines_shown(&screen);
    assert_eq!(shown.last(), Some(&59), "its last line is shown: {screen}");
    assert!(
        screen.contains("c.txt (1-1)"),
        "the next file follows: {screen}"
    );
}

// --- renamed files in the Changes tab ---

/// A repository where `moved.txt` was renamed to `tests/moved.txt` (nothing else changed) and
/// `edited.txt` to `tests/edited.txt` with one line changed, both staged.
fn rig_with_staged_renames() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"]);
    let text: String = (0..30).map(|n| format!("line {n}\n")).collect();
    std::fs::write(root.join("moved.txt"), &text).unwrap();
    std::fs::write(root.join("edited.txt"), &text).unwrap();
    std::fs::write(root.join("keep.txt"), "keep\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "first"]);
    std::fs::create_dir(root.join("tests")).unwrap();
    git(root, &["mv", "moved.txt", "tests/moved.txt"]);
    git(root, &["mv", "edited.txt", "tests/edited.txt"]);
    std::fs::write(
        root.join("tests/edited.txt"),
        text.replace("line 15\n", "CHANGED\n"),
    )
    .unwrap();
    let mut state = AppState::default();
    state.open_project(root).unwrap();
    state
        .workspace_mut()
        .open_path(&root.join("keep.txt"))
        .unwrap();
    let (tx, events) = mpsc::channel(1024);
    let mut rig = Rig {
        app: App::new(state).with_events(tx),
        events,
        terminal: Terminal::new(TestBackend::new(120, 30)).unwrap(),
        dir,
    };
    rig.app.git_changed();
    rig.refresh_git();
    rig.open_changes();
    rig.settle();
    rig
}

#[test]
fn a_rename_alone_is_one_title_line_saying_where_it_came_from() {
    let mut rig = rig_with_staged_renames();

    let screen = rig.screen();

    assert!(
        screen.contains("moved.txt  renamed from moved.txt to tests/moved.txt"),
        "{screen}"
    );
    assert!(!screen.contains("deleted file"), "{screen}");
    assert!(!screen.contains("new file"), "{screen}");
}

#[test]
fn a_renamed_and_edited_file_shows_its_one_changed_line_not_every_line_as_new() {
    let mut rig = rig_with_staged_renames();

    let screen = rig.screen();

    assert!(
        screen.contains("renamed from edited.txt to tests/edited.txt"),
        "{screen}"
    );
    assert!(screen.contains("+1 -1"), "{screen}");
    assert!(screen.contains("CHANGED"), "{screen}");
    assert!(
        screen.contains("line 15"),
        "the old line is shown: {screen}"
    );
    assert!(
        !screen.contains("line 0\n") && !screen.contains("line 29"),
        "the lines far from the edit are not: {screen}"
    );
}
