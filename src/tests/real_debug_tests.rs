//! The editor debugging a real project with the real `lldb-dap`: ignored unless asked for. Once
//! the way it was built first (the editor builds with cargo and starts the adapter), once through
//! the Rust debugger that ships with the editor (a plugin: it asks for the build, the editor runs it
//! in the tab, and the plugin gives the settings of the adapter); both go through the same walk.
//!
//! ```text
//! TRCODE_DEBUG_ADAPTER=/path/to/lldb-dap cargo test -p terminal_code real_debug -- --ignored
//! cargo test -p terminal_code the_rust_debugger_that_ships -- --ignored
//! ```
//!
//! They need `cargo` too, and `lldb-dap` (LLVM) on the `PATH` (or, for the first, named by the
//! variable).

#![cfg(unix)]

use std::fs;

use crossterm::event::{KeyCode, KeyModifiers};
use tokio::sync::mpsc;

use super::run_tests::Rig;
use crate::app::App;
use crate::app::state::AppState;
use crate::components::debug::model::Status;
use crate::event::action::Action;
use crate::persist::saved_state::SavedState;

const MAIN: &str = "fn main() {\n    let mut total = 0;\n    for i in 1..=3 {\n        total += i;\n    }\n    println!(\"total = {total}\");\n}\n";
/// The line of `total += i`, from 0.
const BREAKPOINT: usize = 3;

fn project(bundled: bool) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"debug-demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(root.join("src/main.rs"), MAIN).unwrap();
    let config = tempfile::tempdir().unwrap();
    let mut state = AppState::default();
    state.open_project(&root).unwrap();
    let (tx, events) = mpsc::channel(1024);
    let mut app = App::new(state);
    let mut saved = SavedState::default();
    if bundled {
        app = app.with_bundled_plugins();
        // Debugging runs the code of the project, which the user trusts first (the folder is asked
        // about, and the question is tested on its own).
        saved.trust(&root.to_string_lossy());
    }
    let app = app
        .with_config_dir(Some(config.path().to_path_buf()))
        .with_saved_state(saved)
        .with_events(tx);
    let mut rig = Rig {
        app,
        events,
        terminal: ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, 30)).unwrap(),
        _dir: dir,
        config,
        root,
    };
    rig.draw();
    rig
}

#[test]
#[ignore = "needs cargo and lldb-dap: TRCODE_DEBUG_ADAPTER=/path/to/lldb-dap"]
fn the_editor_debugs_a_real_cargo_project_with_the_real_lldb_dap() {
    walk_through(&mut project(false));
}

#[test]
#[ignore = "needs cargo and lldb-dap on the PATH"]
fn the_rust_debugger_that_ships_with_the_editor_debugs_a_real_cargo_project() {
    let mut rig = project(true);
    rig.wait_for("the Rust debugger", |rig| {
        rig.app.plugin_is_running("rust-debug")
    });
    rig.app.load_run_list_for_test();
    rig.wait_for("the run list", |rig| rig.app.run_list_len() == Some(1));

    walk_through(&mut rig);

    // The pane said which plugin and which adapter debugged.
    assert_eq!(rig.app.state().debug().debugger, "rust-debug: lldb-dap");
}

/// What the editor does from the key to the end of the program, with breakpoints, the pane, the
/// hover box, a watch, a step, a restart and the output of the program in its tab.
fn walk_through(rig: &mut Rig) {
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&rig.root.join("src/main.rs"))
        .unwrap();
    rig.app.handle_event(crate::event::Event::TerminalChanged);
    rig.breakpoint_on(BREAKPOINT);

    rig.app.run_action(Action::Debug);
    rig.wait_for_status("the first stop", |status| {
        matches!(status, Status::Stopped { .. })
    });

    // Where it stopped, the stack and the variables of the chosen frame.
    rig.wait_for("the stack and the variables", |rig| {
        let data = rig.app.state().debug();
        !data.frames.is_empty() && data.tree.rows().iter().any(|row| row.name == "total")
    });
    let data = rig.app.state().debug();
    let top = &data.frames[0];
    assert!(top.name.contains("main"), "{top:?}");
    assert_eq!(top.line, BREAKPOINT, "{top:?}");
    assert!(
        top.path.as_ref().unwrap().ends_with("src/main.rs"),
        "{top:?}"
    );
    let names: Vec<&str> = data
        .tree
        .rows()
        .iter()
        .map(|row| row.name.as_str())
        .collect();
    assert!(names.contains(&"total"), "{names:?}");
    // The editor shows the line, and the arrow is in the gutter.
    assert_eq!(
        rig.app.state().editor().selections().primary().head().line,
        BREAKPOINT
    );
    rig.draw();
    assert!(
        rig.gutter_of("        total += i;").contains('▶'),
        "{}",
        rig.screen()
    );

    // The pointer on a variable shows its value, and the box shows the next one after a step.
    rig.rest_on("total += i", 2);
    rig.wait_for("the box of the debugger", |rig| rig.has_box());
    assert_eq!(rig.box_rows(), ["total = 0"]);
    // Pinned from the box, the watch follows the program too.
    rig.key_with(KeyCode::F(6), KeyModifiers::NONE);
    rig.press(KeyCode::Char('w'));
    rig.wait_for("the watch", |rig| rig.watch_rows() == ["total = 0"]);
    rig.app.run_action(Action::DebugStepOver);
    rig.wait_for("the box and the watch after the step", |rig| {
        rig.box_rows() == ["total = 1"] && rig.watch_rows() == ["total = 1"]
    });

    // A restart ends the session and stops at the same breakpoint again.
    rig.app.run_action(Action::DebugRestart);
    rig.wait_for_status("the first session to end", |status| {
        !matches!(status, Status::Stopped { .. })
    });
    rig.wait_for("the session to be started again", |rig| {
        let data = rig.app.state().debug();
        matches!(data.status, Status::Stopped { .. })
            && data.tree.rows().iter().any(|row| row.name == "total")
            && data
                .frames
                .first()
                .is_some_and(|frame| frame.line == BREAKPOINT)
    });

    // The breakpoint is in a loop of three: step, then go on until the program ends.
    rig.app.run_action(Action::DebugStepOver);
    rig.wait_for_status(
        "a step",
        |status| matches!(status, Status::Stopped { reason, .. } if reason == "step"),
    );
    for _ in 0..10 {
        if matches!(rig.status(), Status::Ended(_)) {
            break;
        }
        if matches!(rig.status(), Status::Stopped { .. }) {
            rig.app.run_action(Action::DebugContinue);
        }
        rig.wait_for("the next stop or the end", |rig| {
            matches!(
                rig.app.state().debug().status,
                Status::Stopped { .. } | Status::Ended(_)
            )
        });
    }
    rig.wait_for_status("the end", |status| matches!(status, Status::Ended(_)));
    rig.wait_for("the program's output", |rig| {
        rig.tab_text().contains("total = 6")
    });
}

#[test]
#[ignore = "needs cargo and lldb-dap on the PATH"]
fn a_real_build_error_is_in_the_tab_and_no_session_starts() {
    let mut rig = project(true);
    fs::write(
        rig.root.join("src/main.rs"),
        "fn main() {\n    let x: u32 = \"no\";\n}\n",
    )
    .unwrap();
    rig.wait_for("the Rust debugger", |rig| {
        rig.app.plugin_is_running("rust-debug")
    });
    rig.app.load_run_list_for_test();
    rig.wait_for("the run list", |rig| rig.app.run_list_len() == Some(1));
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&rig.root.join("src/main.rs"))
        .unwrap();

    rig.app.run_action(Action::Debug);

    // Cargo's own words are in the tab, and the session ends there.
    rig.wait_for("the build to fail", |rig| {
        let tab = rig.tab_text();
        tab.contains("found `&str`") && tab.contains("[the build failed: it ended with code 101]")
    });
    assert!(!rig.app.state().debug().status.is_active());
}
