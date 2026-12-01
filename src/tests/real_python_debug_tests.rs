//! The Python debugger plugin (<https://github.com/Tim-kieboom/trcode-plugin-python-debug>) as the
//! editor runs it, with the real `debugpy`. Ignored unless asked for, since it needs a checkout of the
//! plugin with the module built (the module alone is tried in `plugins/tests/real_python_debug.rs`):
//!
//! ```text
//! (in the plugin's repository) cargo build --target wasm32-unknown-unknown --release
//! TRCODE_PLUGIN_PYTHON_DEBUG_DIR=/path/to/trcode-plugin-python-debug \
//!   cargo test -p terminal_code real_python_debug -- --ignored
//! ```
//!
//! It also needs `python3` (3.8 or later) with `pip install debugpy`.

#![cfg(unix)]

use std::fs;
use std::path::PathBuf;

use tokio::sync::mpsc;

use super::run_tests::Rig;
use crate::app::App;
use crate::app::state::AppState;
use crate::components::debug::model::Status;
use crate::event::action::Action;
use crate::persist::saved_state::{PluginRecord, SavedState};

const PROGRAM: &str =
    "total = 0\nfor i in range(1, 4):\n    total += i\nprint(f\"total = {total}\")\n";
/// The line of `total += i`, from 0.
const BREAKPOINT: usize = 2;

fn plugin_dir() -> PathBuf {
    std::env::var_os("TRCODE_PLUGIN_PYTHON_DEBUG_DIR")
        .map(PathBuf::from)
        .expect("set TRCODE_PLUGIN_PYTHON_DEBUG_DIR to a checkout of trcode-plugin-python-debug with the module built")
}

/// A project with `hello.py`, the plugin installed from its checkout and turned on, and the folder
/// trusted.
fn project() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::write(root.join("hello.py"), PROGRAM).unwrap();
    let config = tempfile::tempdir().unwrap();
    let folder = config.path().join("plugins/python-debug");
    fs::create_dir_all(&folder).unwrap();
    let source = plugin_dir();
    fs::copy(source.join("manifest.toml"), folder.join("manifest.toml")).unwrap();
    let module =
        source.join("target/wasm32-unknown-unknown/release/trcode_plugin_python_debug.wasm");
    fs::copy(&module, folder.join("python_debug.wasm"))
        .unwrap_or_else(|error| panic!("{}: {error}", module.display()));
    let mut saved = SavedState::default();
    saved.trust(&root.to_string_lossy());
    // What the user was shown and said yes to: what the manifest asks and nothing else.
    saved.set_plugin(
        "python-debug",
        PluginRecord {
            enabled: true,
            capabilities: vec!["debug.adapter".to_owned()],
            adapter: "python3 -m debugpy.adapter".to_owned(),
            ..PluginRecord::default()
        },
    );
    let mut state = AppState::default();
    state.open_project(&root).unwrap();
    let (tx, events) = mpsc::channel(1024);
    let app = App::new(state)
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
    rig.wait_for("the plugin", |rig| {
        rig.app.plugin_is_running("python-debug")
    });
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&rig.root.join("hello.py"))
        .unwrap();
    rig.draw();
    rig
}

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_PYTHON_DEBUG_DIR) and python3 with debugpy"]
fn the_editor_debugs_a_real_python_file_with_the_real_debugpy() {
    let mut rig = project();
    rig.breakpoint_on(BREAKPOINT);

    rig.app.run_action(Action::Debug);
    rig.wait_for_status("the first stop", |status| {
        matches!(status, Status::Stopped { .. })
    });

    rig.wait_for("the stack and the variables", |rig| {
        let data = rig.app.state().debug();
        !data.frames.is_empty()
            && data
                .tree
                .rows()
                .iter()
                .any(|row| row.name == "total" || row.name == "Locals")
    });
    let data = rig.app.state().debug();
    let top = &data.frames[0];
    assert_eq!(top.line, BREAKPOINT, "{top:?}");
    assert!(top.path.as_ref().unwrap().ends_with("hello.py"), "{top:?}");
    assert_eq!(rig.app.state().debug().debugger, "python-debug: python3");
    // The program runs in the tab to its end when it is let go.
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
    rig.wait_for("the program's output", |rig| {
        rig.tab_text().contains("total = 6")
    });
}
