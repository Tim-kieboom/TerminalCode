//! The Go debugger plugin (<https://github.com/Tim-kieboom/trcode-plugin-go-debug>) as the
//! editor runs it, with the real delve (`dlv`). Ignored unless asked for, since it needs a checkout of the
//! plugin with the module built (the module alone is tried in `plugins/tests/real_go_debug.rs`):
//!
//! ```text
//! (in the plugin's repository) cargo build --target wasm32-unknown-unknown --release
//! TRCODE_PLUGIN_GO_DEBUG_DIR=/path/to/trcode-plugin-go-debug \
//!   cargo test -p terminal_code real_go_debug -- --ignored
//! ```
//!
//! It also needs `go` and delve (`go install github.com/go-delve/delve/cmd/dlv@latest`) on the `PATH`.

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

const PROGRAM: &str = "package main\n\nimport \"fmt\"\n\nfunc main() {\n\ttotal := 0\n\tfor i := 1; i <= 3; i++ {\n\t\ttotal += i\n\t}\n\tfmt.Println(\"total =\", total)\n}\n";
/// The line of `total += i`, from 0.
const BREAKPOINT: usize = 7;

fn plugin_dir() -> PathBuf {
    std::env::var_os("TRCODE_PLUGIN_GO_DEBUG_DIR")
        .map(PathBuf::from)
        .expect("set TRCODE_PLUGIN_GO_DEBUG_DIR to a checkout of trcode-plugin-go-debug with the module built")
}

/// A project with `main.go`, the plugin installed from its checkout and turned on, and the folder
/// trusted.
fn project() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::write(root.join("go.mod"), "module example.com/demo\n\ngo 1.21\n").unwrap();
    fs::write(root.join("main.go"), PROGRAM).unwrap();
    let config = tempfile::tempdir().unwrap();
    let folder = config.path().join("plugins/go-debug");
    fs::create_dir_all(&folder).unwrap();
    let source = plugin_dir();
    fs::copy(source.join("manifest.toml"), folder.join("manifest.toml")).unwrap();
    let module = source.join("target/wasm32-unknown-unknown/release/trcode_plugin_go_debug.wasm");
    fs::copy(&module, folder.join("go_debug.wasm"))
        .unwrap_or_else(|error| panic!("{}: {error}", module.display()));
    let mut saved = SavedState::default();
    saved.trust(&root.to_string_lossy());
    // What the user was shown and said yes to: what the manifest asks and nothing else.
    saved.set_plugin(
        "go-debug",
        PluginRecord {
            enabled: true,
            capabilities: vec!["debug.adapter".to_owned()],
            adapter: "dlv dap --client-addr ${client_addr}".to_owned(),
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
    rig.wait_for("the plugin", |rig| rig.app.plugin_is_running("go-debug"));
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&rig.root.join("main.go"))
        .unwrap();
    rig.draw();
    rig
}

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_GO_DEBUG_DIR), go and dlv"]
fn the_editor_debugs_a_real_go_program_with_the_real_delve() {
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
    assert!(top.path.as_ref().unwrap().ends_with("main.go"), "{top:?}");
    assert_eq!(rig.app.state().debug().debugger, "go-debug: dlv");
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

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_GO_DEBUG_DIR), go and dlv"]
fn a_real_build_error_of_go_is_in_the_tab_and_the_session_ends() {
    let mut rig = project();
    fs::write(
        rig.root.join("main.go"),
        "package main\n\nfunc main() {\n\tvar x int = \"no\"\n}\n",
    )
    .unwrap();
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&rig.root.join("main.go"))
        .unwrap();

    rig.app.run_action(Action::Debug);

    // Delve builds, and says why it could not in the output the editor shows in the tab.
    rig.wait_for("the compiler's words", |rig| {
        rig.tab_text().contains("cannot use \"no\"")
    });
    rig.wait_for_status("the end", |status| !status.is_active());
}

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_GO_DEBUG_DIR), go and dlv"]
fn a_test_file_debugs_the_tests_of_its_package_in_test_mode() {
    let mut rig = project();
    fs::write(
        rig.root.join("sum_test.go"),
        "package main\n\nimport \"testing\"\n\nfunc TestSum(t *testing.T) {\n\ttotal := 0\n\tfor i := 1; i <= 3; i++ {\n\t\ttotal += i\n\t}\n\tif total != 6 {\n\t\tt.Fatal(total)\n\t}\n}\n",
    )
    .unwrap();
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&rig.root.join("sum_test.go"))
        .unwrap();
    // The line of `total += i` in the test, from 0.
    rig.breakpoint_on(7);

    rig.app.run_action(Action::Debug);
    rig.wait_for_status("the first stop", |status| {
        matches!(status, Status::Stopped { .. })
    });

    rig.wait_for("the stack", |rig| {
        !rig.app.state().debug().frames.is_empty()
    });
    let top = &rig.app.state().debug().frames[0];
    assert!(top.name.contains("TestSum"), "{top:?}");
    assert_eq!(top.line, 7, "{top:?}");
}

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_GO_DEBUG_DIR), go and dlv"]
fn a_debug_entry_of_the_launch_file_gives_the_program_its_arguments_and_variables() {
    let mut rig = project();
    fs::write(
        rig.root.join("main.go"),
        "package main\n\nimport (\n\t\"fmt\"\n\t\"os\"\n)\n\nfunc main() {\n\tfmt.Println(\"args =\", os.Args[1:], \"mode =\", os.Getenv(\"MODE\"))\n}\n",
    )
    .unwrap();
    fs::create_dir_all(rig.root.join(".trcode")).unwrap();
    fs::write(
        rig.root.join(".trcode/launch.toml"),
        "[[debug]]\nfile = \"*.go\"\nargs = [\"--hello\", \"two words\"]\nenv = { MODE = \"from-launch-toml\" }\n",
    )
    .unwrap();
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&rig.root.join("main.go"))
        .unwrap();

    rig.app.run_action(Action::Debug);

    // Nothing stops: the program runs to its end and says what it was given.
    rig.wait_for("the program's output", |rig| {
        let tab = rig.tab_text();
        tab.contains("args = [--hello two words]") && tab.contains("mode = from-launch-toml")
    });
}
